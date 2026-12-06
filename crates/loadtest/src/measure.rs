// SPDX-License-Identifier: AGPL-3.0-only
//! Measurement: latencies, the server's own CPU and memory, what PostgreSQL reports, and a backup's size. Each
//! function says what it could not do instead of returning a plausible zero.

use serde::Serialize;
use sqlx::PgPool;
use std::collections::BTreeMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Nearest-rank percentiles over the samples collected, so p99 is an observed value and not an interpolation.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Latency {
    pub samples: usize,
    pub p50_ms: Option<f64>,
    pub p95_ms: Option<f64>,
    pub p99_ms: Option<f64>,
    pub max_ms: Option<f64>,
    pub mean_ms: Option<f64>,
}

impl Latency {
    pub fn of(mut ms: Vec<f64>) -> Latency {
        if ms.is_empty() {
            return Latency::default();
        }
        ms.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        // Nearest rank: the sample at ceil(p/100 * n), which is an actual measurement.
        let rank =
            |p: f64| ms[((p / 100.0 * ms.len() as f64).ceil() as usize).clamp(1, ms.len()) - 1];
        let mean = ms.iter().sum::<f64>() / ms.len() as f64;
        Latency {
            samples: ms.len(),
            p50_ms: Some(rank(50.0)),
            p95_ms: Some(rank(95.0)),
            p99_ms: Some(rank(99.0)),
            max_ms: ms.last().copied(),
            mean_ms: Some(mean),
        }
    }

    pub fn merge(&mut self, other: &Latency) {
        let Some(samples) = (other.samples > 0).then_some(other) else {
            return;
        };
        // Merging keeps the worse of each percentile and adds the counts: a summary of summaries, marked as one.
        let pick = |a: Option<f64>, b: Option<f64>| match (a, b) {
            (Some(x), Some(y)) => Some(x.max(y)),
            (x, None) => x,
            (None, y) => y,
        };
        self.samples += samples.samples;
        self.p50_ms = pick(self.p50_ms, samples.p50_ms);
        self.p95_ms = pick(self.p95_ms, samples.p95_ms);
        self.p99_ms = pick(self.p99_ms, samples.p99_ms);
        self.max_ms = pick(self.max_ms, samples.max_ms);
        self.mean_ms = pick(self.mean_ms, samples.mean_ms);
    }
}

/// A sample of the server's own resource use.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Sample {
    /// Seconds since the run started.
    pub at_seconds: f64,
    /// CPU used by the server process, as a percentage of one core (so 250 means two and a half cores busy).
    pub cpu_percent: Option<f64>,
    /// Resident set size, in MiB.
    pub rss_mib: Option<f64>,
    /// Backends PostgreSQL counts for this database, which shows the queue forming.
    pub active_connections: Option<i64>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Resources {
    pub samples: Vec<Sample>,
    /// `linux`, or the reason no per-process numbers were readable.
    pub platform: String,
    pub peak_rss_mib: Option<f64>,
    pub mean_cpu_percent: Option<f64>,
    pub peak_cpu_percent: Option<f64>,
    /// CPU seconds the process used, from `/proc`, which is what a per-vCPU-month price multiplies.
    pub cpu_seconds: Option<f64>,
    /// Wall-clock seconds the sampler ran for.
    pub wall_seconds: f64,
}

/// Reads a process's CPU time and RSS. On Linux this comes from `/proc`; anywhere else the answer is that the
/// number was not measured, because a plausible guess would be worse than a gap.
pub fn process_usage(pid: u32) -> (Option<f64>, Option<f64>) {
    #[cfg(target_os = "linux")]
    {
        let cpu = read_cpu_jiffies(pid);
        let rss = read_rss_kib(pid);
        (cpu, rss.map(|kib| kib / 1024.0))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        (None, None)
    }
}

#[cfg(target_os = "linux")]
fn clock_ticks() -> f64 {
    // `_SC_CLK_TCK` is 100 on every Linux build PostgreSQL and Axum are packaged for, and /proc reports jiffies.
    std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|_| std::env::var("TANDEM_LOADTEST_HZ").ok())
        .and_then(|v| v.parse().ok())
        .unwrap_or(100.0)
}

/// CPU seconds the process has used, summed over its threads. `/proc/<pid>/stat` counts the main thread only,
/// and the server does its work on the tokio pool.
#[cfg(target_os = "linux")]
fn read_cpu_jiffies(pid: u32) -> Option<f64> {
    let hz = clock_ticks();
    let mut total = 0f64;
    let tasks = format!("/proc/{pid}/task");
    let Ok(entries) = std::fs::read_dir(&tasks) else {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let (utime, stime) = stat_cpu(&stat)?;
        return Some((utime + stime) / hz);
    };
    for entry in entries.flatten() {
        let path = entry.path().join("stat");
        let Ok(stat) = std::fs::read_to_string(&path) else {
            continue;
        };
        if let Some((utime, stime)) = stat_cpu(&stat) {
            total += utime + stime;
        }
    }
    Some(total / hz)
}

/// `/proc/<pid>/status` has `VmRSS: 1234 kB`.
#[cfg(target_os = "linux")]
fn read_rss_kib(pid: u32) -> Option<f64> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            return rest.trim().trim_end_matches(" kB").trim().parse().ok();
        }
    }
    None
}

/// utime and stime from a `/proc/<pid>/stat` line, in jiffies. The comm is in parentheses and may hold spaces and
/// brackets, so the count starts at the closing bracket: after it, field 2 is the state, and utime and stime,
/// fields 14 and 15, land at index 11 and 12 of what remains.
fn stat_cpu(stat: &str) -> Option<(f64, f64)> {
    let after = stat.rsplit(')').next()?.trim_start();
    let fields: Vec<&str> = after.split_whitespace().collect();
    let number = |index: usize| fields.get(index).and_then(|v| v.parse::<f64>().ok());
    Some((number(11)?, number(12)?))
}

/// Samples the server until the run ends. Each tick records CPU percent since the previous tick, plus RSS and
/// how many backends PostgreSQL says are active.
pub struct Sampler {
    pid: u32,
    started: Instant,
    first_cpu: Option<f64>,
    last_cpu: Option<f64>,
    last_at: Duration,
    elapsed_at_last: Duration,
    samples: Vec<Sample>,
}

impl Sampler {
    pub fn new(pid: u32) -> Sampler {
        let cpu = process_usage(pid).0;
        Sampler {
            pid,
            started: Instant::now(),
            first_cpu: cpu,
            last_cpu: cpu,
            last_at: Duration::ZERO,
            elapsed_at_last: Duration::ZERO,
            samples: Vec::new(),
        }
    }

    pub fn tick(&mut self, active_connections: Option<i64>) {
        let elapsed = self.started.elapsed();
        let (cpu_seconds, rss) = process_usage(self.pid);
        let cpu_percent = match (cpu_seconds, self.last_cpu) {
            (Some(now), Some(before)) => {
                let wall = (elapsed - self.last_at).as_secs_f64();
                (wall > 0.0).then(|| (now - before) / wall * 100.0)
            }
            _ => None,
        };
        if cpu_seconds.is_some() {
            self.last_cpu = cpu_seconds;
            self.last_at = elapsed;
        }
        self.elapsed_at_last = elapsed;
        self.samples.push(Sample {
            at_seconds: elapsed.as_secs_f64(),
            cpu_percent,
            rss_mib: rss,
            active_connections,
        });
    }

    pub fn finish(mut self) -> Resources {
        self.tick(None);
        let cpus: Vec<f64> = self.samples.iter().filter_map(|s| s.cpu_percent).collect();
        let rss: Vec<f64> = self.samples.iter().filter_map(|s| s.rss_mib).collect();
        let peak = |v: &Vec<f64>| {
            (!v.is_empty()).then(|| v.iter().copied().fold(f64::NEG_INFINITY, f64::max))
        };
        let busy = match (self.last_cpu, self.first_cpu) {
            (Some(now), Some(start)) => Some(now - start),
            _ => None,
        };
        Resources {
            samples: self.samples,
            wall_seconds: self.elapsed_at_last.as_secs_f64(),
            platform: if cfg!(target_os = "linux") {
                format!("linux {}", std::env::consts::ARCH)
            } else {
                format!("{}: no per-process sampler", std::env::consts::OS)
            },
            peak_rss_mib: peak(&rss),
            mean_cpu_percent: (!cpus.is_empty())
                .then(|| cpus.iter().sum::<f64>() / cpus.len() as f64),
            peak_cpu_percent: peak(&cpus),
            cpu_seconds: busy,
        }
    }
}

/// What PostgreSQL says about the run: traffic it counted, and the waits it recorded.
#[derive(Clone, Debug, Default, Serialize)]
pub struct DatabaseCounters {
    pub backends: i64,
    pub transactions: i64,
    pub queries_returned_rows: i64,
    pub blocks_read: i64,
    pub blocks_hit: i64,
    pub temp_files: i64,
    pub temp_bytes: i64,
    /// Rows the planner actually fetched for the reconcile read, when it can be asked.
    pub deadlocks: i64,
}

impl DatabaseCounters {
    pub async fn read(pool: &PgPool) -> anyhow::Result<DatabaseCounters> {
        let row = sqlx::query(
            "SELECT numbackends, xact_commit + xact_rollback AS transactions,
                    tup_returned + tup_fetched AS rows_read,
                    blks_read, blks_hit, temp_files, temp_bytes, deadlocks
             FROM pg_stat_database WHERE datname = current_database()",
        )
        .fetch_optional(pool)
        .await?;
        let Some(row) = row else {
            return Ok(DatabaseCounters::default());
        };
        use sqlx::Row as _;
        Ok(DatabaseCounters {
            backends: row.get::<i32, _>("numbackends") as i64,
            transactions: row.get::<Option<i64>, _>("transactions").unwrap_or(0),
            queries_returned_rows: row.get::<Option<i64>, _>("rows_read").unwrap_or(0),
            blocks_read: row.get("blks_read"),
            blocks_hit: row.get("blks_hit"),
            temp_files: row.get("temp_files"),
            temp_bytes: row.get("temp_bytes"),
            deadlocks: row.get("deadlocks"),
        })
    }

    /// The counters that moved during the run, which is what a cost model needs, not a lifetime total.
    pub fn since(&self, before: &DatabaseCounters) -> DatabaseCounters {
        DatabaseCounters {
            backends: self.backends,
            transactions: self.transactions - before.transactions,
            queries_returned_rows: self.queries_returned_rows - before.queries_returned_rows,
            blocks_read: self.blocks_read - before.blocks_read,
            blocks_hit: self.blocks_hit - before.blocks_hit,
            temp_files: self.temp_files - before.temp_files,
            temp_bytes: self.temp_bytes - before.temp_bytes,
            deadlocks: self.deadlocks - before.deadlocks,
        }
    }

    /// Blocks this server read from disk rather than cache, which is the figure a per-GiB-month I/O price keys on.
    pub fn cache_hit_ratio(&self) -> Option<f64> {
        let total = self.blocks_read + self.blocks_hit;
        (total > 0).then(|| self.blocks_hit as f64 / total as f64)
    }
}

/// One `EXPLAIN (ANALYZE, BUFFERS)` run, kept as text so a defect report can quote it.
#[derive(Clone, Debug, Serialize)]
pub struct Explain {
    pub name: String,
    pub sql: String,
    pub plan: String,
    pub milliseconds: Option<f64>,
    pub rows: Option<i64>,
    pub error: Option<String>,
}

async fn explain(pool: &PgPool, name: &str, sql: &str, user: uuid::Uuid) -> Explain {
    let text = format!("EXPLAIN (ANALYZE, BUFFERS, TIMING OFF) {sql}");
    let started = Instant::now();
    let rows = sqlx::query(sqlx::AssertSqlSafe(text.clone()))
        .bind(user)
        .fetch_all(pool)
        .await;
    let milliseconds = started.elapsed().as_secs_f64() * 1000.0;
    match rows {
        Ok(rows) => {
            let plan = rows
                .iter()
                .map(|r| sqlx::Row::get::<String, _>(r, "QUERY PLAN"))
                .collect::<Vec<_>>()
                .join("\n");
            // The top line's actual row count is the honest summary of the read.
            let first = plan.lines().next().unwrap_or("").to_owned();
            let field = |key: &str| {
                first
                    .split(&format!("{key}="))
                    .nth(1)
                    .and_then(|s| s.split([' ', '(']).next())
                    .map(str::to_owned)
            };
            Explain {
                name: name.to_owned(),
                sql: sql.to_owned(),
                plan,
                // "actual time=0.031..0.058" gives the node's own end, which is what the read cost.
                milliseconds: field("actual time")
                    .and_then(|v| v.rsplit("..").next().map(str::to_owned))
                    .and_then(|v| v.parse().ok())
                    .or(Some(milliseconds)),
                rows: field("rows").and_then(|v| v.parse().ok()),
                error: None,
            }
        }
        Err(e) => Explain {
            name: name.to_owned(),
            sql: sql.to_owned(),
            plan: String::new(),
            milliseconds: None,
            rows: None,
            error: Some(e.to_string()),
        },
    }
}

/// The reads a run depends on, planned. The reconcile query is the one `reconcile.rs:127` runs for every dirty
/// member, so its cost is the whole ledger's cost.
pub async fn plans(pool: &PgPool, user: uuid::Uuid) -> Vec<Explain> {
    let reads = [
        (
            "reconcile.read_all_events",
            "SELECT envelope FROM events WHERE user_id = $1 ORDER BY occurred_at_ms, device_id, event_id",
        ),
        (
            "credit_spans.range",
            "SELECT project_id, lower(span), upper(span), kind FROM credit_spans WHERE user_id = $1 AND span && int8range(0, 999999999999)",
        ),
        ("dirty_queue.depth", "SELECT count(*) FROM dirty_users"),
    ];
    let mut out = Vec::new();
    for (name, sql) in reads {
        out.push(explain(pool, name, sql, user).await);
    }
    out
}

/// Runs a backup and reports its size. `command` is a template with `{url}` in it, so the operator decides how
/// the dump happens; without a command this reports not measured.
pub async fn backup_size(url: &str, command: Option<&str>, dir: &std::path::Path) -> Backup {
    let Some(template) = command else {
        return Backup {
            bytes: None,
            why: "no --dump-command given, so no backup was taken".to_owned(),
            command: None,
        };
    };
    let rendered: Vec<String> = template
        .split_whitespace()
        .map(|part| part.replace("{url}", url))
        .collect();
    let Some((head, args)) = rendered.split_first() else {
        return Backup {
            bytes: None,
            why: "the dump command was empty".to_owned(),
            command: Some(template.to_owned()),
        };
    };
    let out = dir.join(format!("backup-{}.dump", epoch()));
    let started = Instant::now();
    let result = tokio::process::Command::new(head)
        .args(args)
        .arg("-Fc")
        .arg("-f")
        .arg(&out)
        .output()
        .await;
    let seconds = started.elapsed().as_secs_f64();
    let bytes = match result {
        Ok(done) if done.status.success() => std::fs::metadata(&out).ok().map(|m| m.len()),
        Ok(done) => {
            return Backup {
                bytes: None,
                why: format!(
                    "the dump command failed: {}",
                    String::from_utf8_lossy(&done.stderr)
                        .trim()
                        .chars()
                        .take(200)
                        .collect::<String>()
                ),
                command: Some(template.to_owned()),
            };
        }
        Err(e) => {
            return Backup {
                bytes: None,
                why: format!("cannot run the dump command: {e}"),
                command: Some(template.to_owned()),
            };
        }
    };
    let _ = std::fs::remove_file(&out);
    Backup {
        bytes,
        why: match bytes {
            Some(_) => format!("{seconds:.1} s to dump"),
            None => "the dump produced no file".to_owned(),
        },
        command: Some(template.to_owned()),
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Backup {
    pub bytes: Option<u64>,
    pub why: String,
    pub command: Option<String>,
}

fn epoch() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// A machine description for the report, read from the same files the sampler uses.
pub fn host() -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    #[cfg(target_os = "linux")]
    {
        if let Ok(text) = std::fs::read_to_string("/proc/cpuinfo") {
            let model = text
                .lines()
                .find_map(|l| l.strip_prefix("model name"))
                .and_then(|s| s.split_once(':'))
                .map(|(_, v)| v.trim().to_owned());
            if let Some(model) = model {
                out.insert(
                    "cpu".into(),
                    format!("{model} x {}", text.matches("model name").count()),
                );
            }
        }
        if let Ok(text) = std::fs::read_to_string("/proc/meminfo") {
            if let Some(line) = text.lines().find(|l| l.starts_with("MemTotal:")) {
                out.insert(
                    "memory".into(),
                    line.split_whitespace().nth(1).unwrap_or("?").to_owned() + " kB",
                );
            }
        }
        if let Ok(text) = std::fs::read_to_string("/proc/sys/kernel/osrelease") {
            out.insert("kernel".into(), text.trim().to_owned());
        }
    }
    out.insert("os".into(), std::env::consts::OS.into());
    out.insert("arch".into(), std::env::consts::ARCH.into());
    if let Ok(url) =
        std::env::var("TANDEM_TEST_DATABASE_URL").or_else(|_| std::env::var("DATABASE_URL"))
    {
        let host = url::Url::parse(&url)
            .ok()
            .and_then(|u| {
                u.host_str()
                    .map(|h| format!("{}:{}", h, u.port().unwrap_or(5432)))
            })
            .unwrap_or_else(|| "unknown".into());
        out.insert("database_host".into(), host);
    }
    out
}

/// The server version string, so a report says which build it measured.
pub fn server_version(binary: &std::path::Path) -> String {
    std::process::Command::new(binary)
        .arg("--version")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_else(|| "unknown".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_time_is_the_fourteenth_and_fifteenth_field_of_a_proc_stat_line() {
        // A comm with a bracket and spaces, which is why the count starts at the closing bracket.
        let line = "42 (weird (comm) name) S 1 42 42 0 -1 4194304 100 0 3 7 512 96 0 0 20 0 9 0 999 1234 5678";
        assert_eq!(stat_cpu(line), Some((512.0, 96.0)));
        // The same numbers at the wrong offset would be `cutime` and `cstime`, which are nearly always zero:
        // a sampler that read those would report a server using no CPU at all.
        assert_ne!(stat_cpu(line), Some((96.0, 0.0)));
        assert_eq!(stat_cpu("no parens here"), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_real_process_reports_cpu_time_on_this_machine() {
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{}/stat", std::process::id())) else {
            return; // not Linux: `process_usage` says so rather than guessing
        };
        let (utime, stime) = stat_cpu(&stat).expect("the test process has a stat line");
        assert!(utime + stime >= 0.0);
        let (cpu, rss) = process_usage(std::process::id());
        assert_eq!(cpu, Some((utime + stime) / clock_ticks()));
        assert!(
            rss.unwrap_or(0.0) > 0.0,
            "a live process has a resident set"
        );
    }
}
