// SPDX-License-Identifier: AGPL-3.0-only

use anyhow::Context;
use clap::{Parser, Subcommand};
use sqlx::postgres::PgPoolOptions;
use std::net::SocketAddr;
use std::time::Duration;
use tandem_engine::Policy;
use tandem_server::journal::Journal;
use tandem_server::limits::ClientAddress;
use tandem_server::{
    AppState, Config, MIGRATOR, accounts, app, hackclub, reconcile, retention, webhooks,
};

#[derive(Parser)]
#[command(
    name = "tandem-server",
    version,
    about = "Tandem's API server and worker"
)]
struct Cli {
    #[arg(long, env = "DATABASE_URL", hide_env_values = true)]
    database_url: Option<String>,
    /// Database connections this process may hold. Keep every process's total under the database's own limit.
    #[arg(long, env = "TANDEM_DB_CONNECTIONS", default_value_t = 20, value_parser = clap::value_parser!(u32).range(2..))]
    db_connections: u32,
    /// Store every link of the evidence graph, not only its counts and digest. For study; it multiplies storage.
    #[arg(long, env = "TANDEM_KEEP_GRAPH_EDGES")]
    keep_graph_edges: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Serve the API. Runs a worker too unless --no-worker.
    Serve {
        #[arg(long, env = "TANDEM_ORIGIN", default_value = "http://127.0.0.1:8080")]
        origin: String,
        #[arg(long, env = "TANDEM_LISTEN", default_value = "127.0.0.1:8080")]
        listen: String,
        #[arg(long)]
        no_worker: bool,
        /// `forwarded` takes the client address from the last X-Forwarded-For entry. Only behind Caddy, Cloud
        /// Run or another proxy that appends it.
        #[arg(long, env = "TANDEM_CLIENT_ADDRESS", default_value = "peer", value_parser = ["peer", "forwarded"])]
        client_address: String,
        /// Where the account deletion journal lives, on separate storage from the database and its backups: a folder,
        /// or gs://BUCKET/FOLDER on Cloud Storage. Restoring an older backup then deletes those accounts again.
        #[arg(long, env = "TANDEM_DELETION_JOURNAL")]
        deletion_journal: Option<String>,
        /// Folder holding the built dashboard (apps/dashboard/build).
        #[arg(long, env = "TANDEM_DASHBOARD")]
        dashboard: Option<std::path::PathBuf>,
        /// Client ID of a Hack Club Auth app. Sign in with Hack Club is on only when this and the secret are both set.
        #[arg(long, env = "TANDEM_HACKCLUB_CLIENT_ID")]
        hackclub_client_id: Option<String>,
        /// Client secret of that app. Never printed, logged or sent to a browser.
        #[arg(long, env = "TANDEM_HACKCLUB_CLIENT_SECRET", hide_env_values = true)]
        hackclub_client_secret: Option<String>,
        /// The Hack Club Auth issuer. Must be https.
        #[arg(
            long,
            env = "TANDEM_HACKCLUB_ISSUER",
            default_value = "https://auth.hackclub.com"
        )]
        hackclub_issuer: String,
        /// Where a new member's Slack display name is looked up, for their handle. Empty turns the lookup off.
        #[arg(
            long,
            env = "TANDEM_SLACK_PROFILES",
            default_value = "https://cachet.dunkirk.sh"
        )]
        slack_profiles: String,
        /// Handles allowed to read `/api/v1/ops/`, comma separated. Empty by default, which means nobody: an
        /// operator is added on purpose, and removing the name takes the access back at the next start.
        #[arg(long, env = "TANDEM_OPERATORS", default_value = "")]
        operators: String,
    },
    /// Recompute ledgers and send webhooks in a separate process.
    Worker {
        #[arg(long, env = "TANDEM_ORIGIN", default_value = "http://127.0.0.1:8080")]
        origin: String,
        /// Stop after this many seconds. A Cloud Run job uses it, so it doesn't stay up between runs.
        #[arg(long = "for")]
        for_seconds: Option<u64>,
    },
    /// Delete expired data once. The worker also does this hourly; use this on hosts that sleep between visits.
    Retention {
        #[arg(long, env = "TANDEM_ORIGIN", default_value = "http://127.0.0.1:8080")]
        origin: String,
    },
    /// Print the OpenAPI document. Needs no database.
    Openapi,
    /// Create or update the database tables.
    Migrate,
    /// Print a one-time sign-in code that creates a new member.
    Invite {
        handle: String,
        /// Sign in a member who already has this handle. Members choose their own handles, so check who it is first.
        #[arg(long)]
        existing: bool,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,sqlx=warn".into()),
        )
        .init();
    let cli = Cli::parse();
    if matches!(cli.command, Command::Openapi) {
        println!("{}", tandem_server::api().1.to_pretty_json()?);
        return Ok(());
    }
    let url = cli
        .database_url
        .context("set DATABASE_URL or pass --database-url")?;
    let db = PgPoolOptions::new()
        .max_connections(cli.db_connections)
        .acquire_timeout(Duration::from_secs(10))
        .connect(&url)
        .await
        .context("could not connect to the database")?;
    match cli.command {
        Command::Openapi => unreachable!("handled before connecting"),
        Command::Migrate => MIGRATOR.run(&db).await.context("migration failed")?,
        Command::Invite { handle, existing } => {
            let taken = accounts::exists(&db, &handle).await?;
            anyhow::ensure!(
                existing || !taken,
                "{handle} is already a member. Members choose their own handles, so check this is the person you mean, \
                 then run: invite --existing {handle}"
            );
            anyhow::ensure!(!existing || taken, "there's no member called {handle}");
            println!("{}", accounts::invite(&db, &handle).await?)
        }
        Command::Retention { origin } => {
            let mut config = Config::new(&origin, Policy::strict())?;
            config.keep_graph_edges = cli.keep_graph_edges;
            let state = AppState::new(db, config);
            let summary = retention::expire(&state, chrono::Utc::now().timestamp_millis()).await?;
            println!(
                "Deleted {} old events for {} members.",
                summary.events_deleted, summary.members
            );
        }
        Command::Worker {
            origin,
            for_seconds,
        } => {
            let mut config = Config::new(&origin, Policy::strict())?;
            config.keep_graph_edges = cli.keep_graph_edges;
            let state = AppState::new(db, config);
            let run = async {
                tokio::select! {
                    _ = reconcile::work(state.clone()) => {}
                    _ = webhooks::work(state) => {}
                    _ = tokio::signal::ctrl_c() => {}
                }
            };
            match for_seconds {
                // Cancelling drops the unfinished step, and its transaction rolls back, so it runs again next time.
                Some(seconds) => {
                    let _ = tokio::time::timeout(Duration::from_secs(seconds), run).await;
                }
                None => run.await,
            }
        }
        Command::Serve {
            origin,
            listen,
            no_worker,
            client_address,
            dashboard,
            deletion_journal,
            hackclub_client_id,
            hackclub_client_secret,
            hackclub_issuer,
            slack_profiles,
            operators,
        } => {
            MIGRATOR.run(&db).await.context("migration failed")?;
            let mut config = Config::new(&origin, Policy::strict())?;
            config.keep_graph_edges = cli.keep_graph_edges;
            config.hackclub = hackclub::Settings::from_options(
                &hackclub_issuer,
                hackclub_client_id,
                hackclub_client_secret,
            )?
            .map(|settings| settings.with_profiles(&slack_profiles))
            .transpose()?;
            if let Some(dir) = &dashboard {
                anyhow::ensure!(
                    dir.join("200.html").is_file(),
                    "{} has no 200.html; build the dashboard first",
                    dir.display()
                );
            }
            config.dashboard = dashboard;
            // A handle is a slug, and a name that cannot be one is a typo rather than an operator. Better to
            // refuse to start than to run with an ops page nobody can reach.
            let mut handles = Vec::new();
            for handle in operators.split(',') {
                let handle = handle.trim().to_lowercase();
                if handle.is_empty() {
                    continue;
                }
                anyhow::ensure!(
                    handle
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
                        && handle.len() >= 3
                        && handle.len() <= 32
                        && handle
                            .starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
                        && handle.ends_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit()),
                    "TANDEM_OPERATORS holds {handle}, which is not a handle shape Tandem accepts"
                );
                if !handles.contains(&handle) {
                    handles.push(handle);
                }
            }
            config.operators = handles;
            for handle in &config.operators {
                if !accounts::exists(&db, handle).await? {
                    tracing::warn!(
                        handle,
                        "TANDEM_OPERATORS names a handle with no account here, so it grants nothing"
                    );
                }
            }
            config.recompute_on_read = no_worker;
            if client_address == "forwarded" {
                config.client_address = ClientAddress::Forwarded;
            }
            if config.origin.starts_with("http://") && !listen.starts_with("127.0.0.1:") {
                anyhow::bail!("plain HTTP may only listen on 127.0.0.1");
            }
            let mut state = AppState::new(db.clone(), config);
            match &deletion_journal {
                Some(location) => {
                    let (journal, applied) = Journal::open_location(&db, location).await?;
                    if applied > 0 {
                        tracing::warn!(applied, "deleted accounts again from the deletion journal");
                    }
                    state.journal = Some(journal);
                }
                None => tracing::warn!(
                    "no deletion journal: restoring a backup would bring deleted accounts back"
                ),
            }
            if !no_worker {
                tokio::spawn(reconcile::work(state.clone()));
                tokio::spawn(webhooks::work(state.clone()));
            }
            tokio::spawn(state.revisions.clone().listen(db));
            let listener = tokio::net::TcpListener::bind(&listen).await?;
            tracing::info!(%listen, "Tandem API listening");
            axum::serve(
                listener,
                app(state).into_make_service_with_connect_info::<SocketAddr>(),
            )
            .with_graceful_shutdown(async {
                let _ = tokio::signal::ctrl_c().await;
            })
            .await?;
        }
    }
    Ok(())
}
