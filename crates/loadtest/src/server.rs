// SPDX-License-Identifier: AGPL-3.0-only
//! A throwaway server: its own database, a free port, the real `tandem-server` binary as a child process, and a
//! clean shutdown. Nothing here writes to the database directly except `CREATE DATABASE` and `DROP DATABASE`.

use anyhow::{Context, bail};
use sqlx::postgres::PgPoolOptions;
use sqlx::{PgPool, Row};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use url::Url;

/// The server plus the database it was started on. Dropping it stops the process and drops the database.
pub struct Server {
    child: Child,
    pub origin: String,
    pub host: String,
    /// Where the run's database went, kept so the report can name it.
    pub database: String,
    /// The URL an operator can point `psql` at while the server is still up.
    pub url: String,
    /// Where the server's own log went, when `--server-log` asked for one.
    pub log: Option<PathBuf>,
    maintenance: String,
}

/// A free port on loopback, taken from the OS and released again immediately.
fn free_port() -> anyhow::Result<u16> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    drop(listener);
    Ok(port)
}

/// Finds the server binary: an explicit path, then `$CARGO_BIN_EXE_tandem-server` (set under `cargo test`),
/// then the usual target directories.
pub fn server_binary(explicit: Option<&Path>) -> anyhow::Result<PathBuf> {
    if let Some(path) = explicit {
        if path.is_file() {
            return Ok(path.to_path_buf());
        }
        bail!("no tandem-server binary at {}", path.display());
    }
    if let Ok(from_env) = std::env::var("TANDEM_SERVER_BIN") {
        let path = PathBuf::from(from_env);
        if path.is_file() {
            return Ok(path);
        }
    }
    let root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    for profile in ["release", "debug"] {
        for dir in [
            root.join("target").join(profile),
            // `cargo run -p tandem-loadtest` from inside crates/loadtest.
            root.join("..").join("..").join("target").join(profile),
        ] {
            let path = dir.join(format!("tandem-server{}", std::env::consts::EXE_SUFFIX));
            if path.is_file() {
                return Ok(path);
            }
        }
    }
    bail!("cannot find the tandem-server binary; build it and pass --server-bin")
}

/// The `postgres://` URL the harness should connect to: `TANDEM_TEST_DATABASE_URL` or `DATABASE_URL`, which is
/// what the integration tests use.
pub fn admin_url() -> anyhow::Result<String> {
    for key in [
        "TANDEM_LOADTEST_DATABASE_URL",
        "TANDEM_TEST_DATABASE_URL",
        "DATABASE_URL",
    ] {
        if let Ok(url) = std::env::var(key) {
            if !url.trim().is_empty() {
                return Ok(url);
            }
        }
    }
    bail!(
        "set DATABASE_URL to the PostgreSQL 17 instance to load (the PREAMBLE's docker run, port 55443)"
    )
}

impl Server {
    /// Creates a fresh database, migrates it with the server's own `migrate`, and starts `serve` with the worker
    /// in the same process, which is how a single-instance deployment runs.
    pub async fn start(
        binary: &Path,
        admin: &str,
        name: &str,
        keep: bool,
        log: Option<&Path>,
    ) -> anyhow::Result<Server> {
        // The name is interpolated into DDL below, so it can only be a plain identifier we generated.
        anyhow::ensure!(
            !name.is_empty()
                && name.len() <= 63
                && name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'),
            "database names here are lowercase letters, digits and underscores"
        );
        let mut parsed = Url::parse(admin).context("DATABASE_URL does not parse")?;
        if parsed.path() == "/" || parsed.path().is_empty() {
            parsed.set_path("postgres");
        }
        let maintenance = {
            let mut u = parsed.clone();
            u.set_path("postgres");
            u.to_string()
        };
        let pool = PgPoolOptions::new()
            .max_connections(2)
            .acquire_timeout(Duration::from_secs(10))
            .connect(&maintenance)
            .await
            .context("cannot reach PostgreSQL: start the container the PREAMBLE describes")?;
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pg_database WHERE datname = $1)")
                .bind(name)
                .fetch_one(&pool)
                .await?;
        if exists {
            // Only ever our own leftover, matched by the exact name we ask for.
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "DROP DATABASE {name} WITH (FORCE)"
            )))
            .execute(&pool)
            .await
            .with_context(|| format!("cannot drop the leftover database {name}"))?;
        }
        sqlx::query(sqlx::AssertSqlSafe(format!("CREATE DATABASE {name}")))
            .execute(&pool)
            .await
            .with_context(|| format!("cannot create the database {name}"))?;
        drop(pool);
        parsed.set_path(name);
        let url = parsed.to_string();

        // Migrations run through the server binary, the same route a deployment uses.
        let out = Command::new(binary)
            .args(["--database-url", &url, "migrate"])
            .env("RUST_LOG", "warn,sqlx=warn")
            .output()
            .with_context(|| format!("cannot run {}", binary.display()))?;
        if !out.status.success() {
            bail!(
                "migrate failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }

        let port = free_port()?;
        let host = format!("127.0.0.1:{port}");
        let origin = format!("http://{host}");
        // A run that keeps the server's log is a run that can say why a request failed: the server answers a
        // database error with 503 and writes the sqlx error itself at error level, and this is where to read it.
        // `O_APPEND` because both handles write to one file, and a buffered line has to land whole.
        let (stdout, stderr) = match log {
            Some(path) => {
                let file = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path)
                    .with_context(|| format!("cannot write {}", path.display()))?;
                (
                    Stdio::from(
                        file.try_clone()
                            .context("cannot duplicate the log handle")?,
                    ),
                    Stdio::from(file),
                )
            }
            None => (Stdio::null(), Stdio::null()),
        };
        // `forwarded` because the run gives each simulated member their own X-Forwarded-For address, which is
        // the shape behind a proxy and the only way rate limits mean anything on one loopback port.
        let child = Command::new(binary)
            .args([
                "--database-url",
                &url,
                "serve",
                "--origin",
                &origin,
                "--listen",
                &host,
                "--client-address",
                "forwarded",
                // Empty turns the lookup off, so a run cannot reach outside this machine.
                "--slack-profiles",
                "",
            ])
            .env(
                "RUST_LOG",
                std::env::var("RUST_LOG").unwrap_or_else(|_| "warn,sqlx=warn".into()),
            )
            .stdout(stdout)
            .stderr(stderr)
            .spawn()
            .with_context(|| format!("cannot start {}", binary.display()))?;
        let server = Server {
            child,
            origin,
            host,
            database: name.to_owned(),
            url,
            log: log.map(PathBuf::from),
            maintenance,
        };
        if let Err(e) = server.wait_ready(Duration::from_secs(60)).await {
            bail!("{e}");
        }
        if keep {
            eprintln!("database {name} stays up: {}", server.url);
        }
        Ok(server)
    }

    async fn wait_ready(&self, within: Duration) -> anyhow::Result<()> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(2))
            .build()?;
        let deadline = Instant::now() + within;
        let mut last = String::from("no answer yet");
        while Instant::now() < deadline {
            match client.get(format!("{}/health", self.origin)).send().await {
                Ok(reply) if reply.status().is_success() => return Ok(()),
                Ok(reply) => last = format!("status {}", reply.status()),
                Err(e) => last = e.to_string(),
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        bail!(
            "the server did not become healthy in {}s: {last}",
            within.as_secs()
        )
    }

    /// The server's own process id, for the CPU and memory sampler.
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// A pool against the run's database, for measurement queries only.
    pub async fn observe(&self) -> anyhow::Result<PgPool> {
        Ok(PgPoolOptions::new()
            .max_connections(4)
            .acquire_timeout(Duration::from_secs(10))
            .connect(&self.url)
            .await?)
    }

    fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// Drops the run's database. Safe to call twice.
    pub async fn teardown(&mut self) {
        self.stop();
        let Ok(pool) = PgPoolOptions::new()
            .max_connections(1)
            .acquire_timeout(Duration::from_secs(10))
            .connect(&self.maintenance)
            .await
        else {
            return;
        };
        let name = self.database.clone();
        let _ = sqlx::query(sqlx::AssertSqlSafe(format!(
            "DROP DATABASE {name} WITH (FORCE)"
        )))
        .execute(&pool)
        .await;
        drop(pool);
    }

    /// How much the run left behind, for the report: total size and per-table rows.
    pub async fn stats(&self) -> anyhow::Result<DbStats> {
        let pool = self.observe().await?;
        let size: i64 = sqlx::query_scalar("SELECT pg_database_size(current_database())")
            .fetch_one(&pool)
            .await?;
        let tables = sqlx::query(
            "SELECT relname AS name, n_live_tup AS rows FROM pg_stat_user_tables ORDER BY rows DESC",
        )
        .fetch_all(&pool)
        .await?
        .iter()
        .map(|r| (r.get::<String, _>("name"), r.get::<i64, _>("rows") as u64))
        .collect();
        let relations = sqlx::query(
            "SELECT relname AS name, pg_total_relation_size(oid) AS bytes FROM pg_class
             WHERE relkind = 'r' AND relnamespace = (SELECT oid FROM pg_namespace WHERE nspname = 'public')
             ORDER BY bytes DESC",
        )
        .fetch_all(&pool)
        .await?
        .iter()
        .map(|r| (r.get::<String, _>("name"), r.get::<i64, _>("bytes") as u64))
        .collect();
        // `sum(bigint)` comes back as numeric, which does not decode into an integer: the cast is what makes this
        // read a number instead of silently falling back to zero.
        let indexes: i64 = sqlx::query_scalar(
            "SELECT COALESCE(sum(pg_indexes_size(oid)), 0)::bigint FROM pg_class
             WHERE relkind = 'r' AND relnamespace = (SELECT oid FROM pg_namespace WHERE nspname = 'public')",
        )
        .fetch_one(&pool)
        .await
        .unwrap_or(0);
        Ok(DbStats {
            total_bytes: size as u64,
            index_bytes: indexes as u64,
            tables,
            relations,
        })
    }
}

/// Database size and row counts, read from the catalog.
#[derive(Clone, Debug, serde::Serialize)]
pub struct DbStats {
    pub total_bytes: u64,
    pub index_bytes: u64,
    /// Rows per table, biggest first.
    pub tables: Vec<(String, u64)>,
    /// Bytes per table, its indexes and its toast table included, biggest first.
    pub relations: Vec<(String, u64)>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}
