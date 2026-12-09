// SPDX-License-Identifier: AGPL-3.0-only
//! Many builders active at once. Members are written straight into a throwaway database, so tens of thousands are
//! possible, then each uploads at the recorder's cadence to the real server, which counts them as it goes.
//!
//! The generator shares the machine with the server and the database, so a result says where this machine gives
//! out, not what a deployment of separate hosts would do.

use crate::measure::{self, DatabaseCounters, Latency, Sampler};
use crate::server::{self, Server};
use anyhow::{Context, Result};
use clap::Args;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tandem_events::Event;
use uuid::Uuid;

#[derive(Args, Clone, Debug, Serialize)]
pub struct ConcurrentArgs {
    /// Builders working at the same time.
    #[arg(long, default_value_t = 1_000)]
    pub builders: usize,
    /// How long they upload for.
    #[arg(long, default_value_t = 120)]
    pub seconds: u64,
    /// Seconds between a builder's uploads. The recorder's is 10.
    #[arg(long, default_value_t = 10)]
    pub cadence_seconds: u64,
    /// Events each builder produces. 0.15 is the reference mix of 540 an hour.
    #[arg(long, default_value_t = 0.15)]
    pub events_per_second: f64,
    /// Events each builder already has, from an hour that ended three hours ago.
    #[arg(long, default_value_t = 540)]
    pub history_events: usize,
    #[arg(long)]
    pub server_bin: Option<PathBuf>,
    /// PostgreSQL to create the run's database on. Defaults to TANDEM_TEST_DATABASE_URL, then DATABASE_URL.
    #[arg(long, env = "TANDEM_LOADTEST_DATABASE_URL", hide_env_values = true)]
    #[serde(skip)]
    pub database_url: Option<String>,
    /// The database's `cpu.stat` file (cgroup v2), to measure the processor time it used.
    #[arg(long)]
    #[serde(skip)]
    pub db_cpu_stat: Option<PathBuf>,
    /// Where to write the measurements as JSON.
    #[arg(long)]
    #[serde(skip)]
    pub out: Option<PathBuf>,
    #[arg(long)]
    #[serde(skip)]
    pub server_log: Option<PathBuf>,
}

#[derive(Debug, Serialize)]
struct Report {
    settings: ConcurrentArgs,
    host: BTreeMap<String, String>,
    /// The server settings taken from this process's environment.
    server_environment: BTreeMap<String, String>,
    seed_seconds: f64,
    history_rows: usize,
    /// Counting every member's history once, from nothing.
    backfill_seconds: f64,
    backfill_members_per_second: f64,
    requests_planned: u64,
    requests_sent: u64,
    statuses: BTreeMap<String, u64>,
    events_accepted_per_second: f64,
    ingest: Latency,
    /// Members waiting past their debounce, sampled every two seconds.
    backlog_peak: i64,
    backlog_at_end: i64,
    /// Samples the database was too busy to answer. Backlog figures are from the ones it did.
    samples_missed: u64,
    /// How long the longest-waiting member had been due, sampled every two seconds.
    oldest_due: Latency,
    counts_completed: i64,
    counts_per_second: f64,
    /// After the last upload, until nobody is waiting. None when it did not finish in time.
    drain_seconds: Option<f64>,
    server_cpu_cores: Option<f64>,
    server_peak_rss_mib: Option<f64>,
    database_cpu_cores: Option<f64>,
    generator_cpu_cores: Option<f64>,
    database: DatabaseCounters,
    database_bytes: i64,
}

struct Builder {
    device: Uuid,
    user: Uuid,
    project: Uuid,
    token: String,
}

fn event(builder: &Builder, sequence: u64, at: i64, run: &str) -> Value {
    let (kind, actor, payload) = match sequence % 10 {
        1 | 5 => (
            "focus.sample",
            "unknown",
            json!({"surface": "editor", "focused": true}),
        ),
        2 | 7 => (
            "human.activity.span",
            "human",
            json!({"surface": "editor", "activity": "edit"}),
        ),
        4 => ("agent.run.start", "agent", json!({"harness": "claude"})),
        8 => ("agent.run.end", "agent", json!({"status": "completed"})),
        9 => ("test.result", "human", json!({"outcome": "pass"})),
        _ => (
            "editor.heartbeat",
            "unknown",
            json!({"write": true, "editor": "vim"}),
        ),
    };
    let mut event = json!({
        "schema_version": 1, "event_id": Uuid::from_u128(rand::random()), "device_id": builder.device,
        "boot_id": Uuid::from_u128(7), "source_id": "vscode", "source_version": "1.0.0", "sequence": sequence,
        "event_type": kind, "actor": actor, "actor_basis": "observed_interaction", "project_basis": "workspace",
        "project_id": builder.project, "occurred_at_ms": at, "payload": payload,
    });
    if kind == "human.activity.span" {
        event["duration_ms"] = json!(5_000);
    }
    if kind.starts_with("agent.run") {
        event["run_id"] = json!(format!("{run}-{}", sequence / 10));
    }
    event
}

async fn seed(db: &PgPool, builders: usize) -> Result<Vec<Builder>> {
    let all: Vec<Builder> = (0..builders)
        .map(|_| Builder {
            device: Uuid::from_u128(rand::random()),
            user: Uuid::from_u128(rand::random()),
            project: Uuid::from_u128(rand::random()),
            token: format!("tdd_{:032x}", rand::random::<u128>()),
        })
        .collect();
    for (chunk_index, chunk) in all.chunks(5_000).enumerate() {
        let users: Vec<Uuid> = chunk.iter().map(|b| b.user).collect();
        let devices: Vec<Uuid> = chunk.iter().map(|b| b.device).collect();
        let projects: Vec<Uuid> = chunk.iter().map(|b| b.project).collect();
        let handles: Vec<String> = (0..chunk.len())
            .map(|i| format!("bench-{}", chunk_index * 5_000 + i))
            .collect();
        let tokens: Vec<Vec<u8>> = chunk
            .iter()
            .map(|b| Sha256::digest(b.token.as_bytes()).to_vec())
            .collect();
        sqlx::query("INSERT INTO users (id, handle) SELECT * FROM unnest($1::uuid[], $2::text[])")
            .bind(&users)
            .bind(&handles)
            .execute(db)
            .await?;
        sqlx::query(
            "INSERT INTO devices (id, user_id, label, token_digest)
             SELECT d, u, 'bench', t FROM unnest($1::uuid[], $2::uuid[], $3::bytea[]) AS x(d, u, t)",
        )
        .bind(&devices)
        .bind(&users)
        .bind(&tokens)
        .execute(db)
        .await?;
        sqlx::query(
            "INSERT INTO projects (id, user_id, name)
             SELECT p, u, 'bench' FROM unnest($1::uuid[], $2::uuid[]) AS x(p, u)",
        )
        .bind(&projects)
        .bind(&users)
        .execute(db)
        .await?;
    }
    Ok(all)
}

#[derive(Default)]
struct Rows {
    user: Vec<Uuid>,
    device: Vec<Uuid>,
    id: Vec<Uuid>,
    digest: Vec<Vec<u8>>,
    at: Vec<i64>,
    project: Vec<Uuid>,
    kind: Vec<String>,
    envelope: Vec<Value>,
}

impl Rows {
    async fn insert(&mut self, db: &PgPool) -> Result<()> {
        let rows = std::mem::take(self);
        sqlx::query(
            "INSERT INTO events (user_id, device_id, event_id, digest, occurred_at_ms, project_id, source_id,
                 event_type, envelope, ingest_channel, observer_root)
             SELECT u, d, i, g, a, p, 'vscode', k, e, 'device_key', d
             FROM unnest($1::uuid[], $2::uuid[], $3::uuid[], $4::bytea[], $5::bigint[], $6::uuid[], $7::text[],
                  $8::jsonb[]) AS x(u, d, i, g, a, p, k, e)",
        )
        .bind(rows.user)
        .bind(rows.device)
        .bind(rows.id)
        .bind(rows.digest)
        .bind(rows.at)
        .bind(rows.project)
        .bind(rows.kind)
        .bind(rows.envelope)
        .execute(db)
        .await?;
        Ok(())
    }
}

/// An hour of work for each builder that ended three hours ago, which leaves a quiet stretch to resume after.
async fn history(db: &PgPool, builders: &[Builder], each: usize) -> Result<usize> {
    if each == 0 {
        return Ok(0);
    }
    let end = chrono::Utc::now().timestamp_millis() - 3 * 3_600_000;
    let step = 3_600_000 / each as i64;
    let mut rows = Rows::default();
    for builder in builders {
        for n in 0..each {
            let at = end - (each - n) as i64 * step;
            let value = event(builder, n as u64 + 1, at, "past");
            let checked = Event::parse(&value).map_err(|e| anyhow::anyhow!("{e}"))?;
            rows.user.push(builder.user);
            rows.device.push(builder.device);
            rows.id.push(checked.envelope.event_id);
            rows.digest.push(checked.digest().to_vec());
            rows.at.push(at);
            rows.project.push(builder.project);
            rows.kind.push(checked.envelope.event_type.clone());
            rows.envelope.push(value);
            if rows.id.len() == 5_000 {
                rows.insert(db).await?;
            }
        }
    }
    if !rows.id.is_empty() {
        rows.insert(db).await?;
    }
    Ok(builders.len() * each)
}

async fn waiting(db: &PgPool) -> Result<(i64, f64)> {
    Ok(sqlx::query_as(
        "SELECT count(*), coalesce(extract(epoch FROM now() - min(due_at)), 0)::float8
         FROM dirty_users WHERE due_at <= now()",
    )
    .fetch_one(db)
    .await?)
}

/// Rows removed from the waiting list, which is one per finished count.
async fn completed(db: &PgPool) -> Result<i64> {
    // The statistics views lag the work by about a second.
    tokio::time::sleep(Duration::from_millis(1_200)).await;
    Ok(sqlx::query_scalar(
        "SELECT coalesce(n_tup_del, 0) FROM pg_stat_user_tables WHERE relname = 'dirty_users'",
    )
    .fetch_one(db)
    .await?)
}

async fn drain(db: &PgPool, within: Duration) -> Result<Option<f64>> {
    let started = Instant::now();
    while started.elapsed() < within {
        let left: i64 = sqlx::query_scalar("SELECT count(*) FROM dirty_users")
            .fetch_one(db)
            .await?;
        if left == 0 {
            return Ok(Some(started.elapsed().as_secs_f64()));
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    Ok(None)
}

fn cgroup_cpu_seconds(path: Option<&PathBuf>) -> Option<f64> {
    let text = std::fs::read_to_string(path?).ok()?;
    let usec = text.lines().find_map(|l| l.strip_prefix("usage_usec "))?;
    Some(usec.trim().parse::<f64>().ok()? / 1_000_000.0)
}

#[derive(Default)]
struct Sent {
    latencies: Vec<f64>,
    statuses: BTreeMap<String, u64>,
    accepted: u64,
}

async fn upload(
    client: reqwest::Client,
    url: Arc<str>,
    builder: Arc<Builder>,
    index: usize,
    args: ConcurrentArgs,
    until: Instant,
    sent: Arc<Mutex<Sent>>,
) {
    let cadence = Duration::from_secs(args.cadence_seconds);
    let per_upload = args.events_per_second * args.cadence_seconds as f64;
    let address = format!(
        "10.{}.{}.{}",
        index >> 16 & 255,
        index >> 8 & 255,
        index & 255
    );
    let mut next = tokio::time::Instant::now() + cadence.mul_f64(rand::random::<f64>());
    let (mut owed, mut sequence) = (rand::random::<f64>(), args.history_events as u64);
    while next.into_std() < until {
        tokio::time::sleep_until(next).await;
        next += cadence;
        owed += per_upload;
        let count = (owed as usize).min(200);
        owed -= count as f64;
        if count == 0 {
            continue;
        }
        let now = chrono::Utc::now().timestamp_millis();
        let gap = (args.cadence_seconds as i64 * 1_000) / count as i64;
        let events: Vec<Value> = (0..count)
            .map(|n| {
                sequence += 1;
                event(&builder, sequence, now - (count - n) as i64 * gap, "live")
            })
            .collect();
        let started = Instant::now();
        let reply = client
            .post(url.as_ref())
            .bearer_auth(&builder.token)
            .header("x-forwarded-for", &address)
            .header("content-type", "application/json")
            .body(json!({ "events": events }).to_string())
            .send()
            .await;
        let (status, accepted) = match reply {
            Ok(reply) => {
                let status = reply.status();
                let body: Value = reply
                    .bytes()
                    .await
                    .ok()
                    .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                    .unwrap_or_default();
                let accepted = body["results"].as_array().map_or(0, |r| {
                    r.iter().filter(|r| r["status"] == "accepted").count()
                });
                (status.as_u16().to_string(), accepted as u64)
            }
            Err(error) if error.is_timeout() => ("timeout".to_owned(), 0),
            Err(_) => ("transport_error".to_owned(), 0),
        };
        let mut sent = sent.lock().expect("no upload panics holding it");
        sent.latencies
            .push(started.elapsed().as_secs_f64() * 1000.0);
        *sent.statuses.entry(status).or_default() += 1;
        sent.accepted += accepted;
    }
}

pub async fn run(args: ConcurrentArgs) -> Result<()> {
    anyhow::ensure!(
        args.builders > 0 && args.cadence_seconds > 0 && args.seconds > 0,
        "builders, cadence and seconds must be above zero"
    );
    let binary = server::server_binary(args.server_bin.as_deref())?;
    let admin = match &args.database_url {
        Some(url) => url.clone(),
        None => server::admin_url()?,
    };
    let mut server = Server::start(
        &binary,
        &admin,
        &format!("tandem_concurrent_{}", std::process::id()),
        false,
        args.server_log.as_deref(),
    )
    .await?;
    let result = measure_run(&args, &server).await;
    server.teardown().await;
    let report = result?;
    let text = serde_json::to_string_pretty(&report)?;
    if let Some(path) = &args.out {
        std::fs::write(path, &text).with_context(|| format!("cannot write {}", path.display()))?;
    }
    println!("{text}");
    Ok(())
}

async fn measure_run(args: &ConcurrentArgs, server: &Server) -> Result<Report> {
    let db = server.observe().await?;
    let started = Instant::now();
    // Held back until the history is in, so the server does not count anyone early.
    let builders = seed(&db, args.builders).await?;
    let history_rows = history(&db, &builders, args.history_events).await?;
    sqlx::query("ANALYZE").execute(&db).await?;
    let seed_seconds = started.elapsed().as_secs_f64();
    eprintln!(
        "seeded {} builders and {history_rows} events in {seed_seconds:.0} s",
        builders.len()
    );

    let backfill_from = Instant::now();
    if history_rows > 0 {
        sqlx::query("INSERT INTO dirty_users (user_id) SELECT id FROM users")
            .execute(&db)
            .await?;
        drain(&db, Duration::from_secs(1_800))
            .await?
            .context("the history was not counted within 30 minutes")?;
    }
    let backfill_seconds = backfill_from.elapsed().as_secs_f64();
    eprintln!("counted the history in {backfill_seconds:.0} s");
    // Flush what seeding wrote, so the measured minutes don't pay for it.
    sqlx::query("CHECKPOINT").execute(&db).await?;

    let url: Arc<str> = format!("{}/api/v1/events/batch", server.origin).into();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()?;
    let sent = Arc::new(Mutex::new(Sent::default()));
    let completed_before = completed(&db).await?;
    let before = DatabaseCounters::read(&db).await?;
    let mut sampler = Sampler::new(server.pid());
    let database_cpu = cgroup_cpu_seconds(args.db_cpu_stat.as_ref());
    let generator_cpu = measure::process_usage(std::process::id()).0;
    let load_from = Instant::now();
    let until = load_from + Duration::from_secs(args.seconds);
    let mut tasks = tokio::task::JoinSet::new();
    for (index, builder) in builders.into_iter().enumerate() {
        tasks.spawn(upload(
            client.clone(),
            url.clone(),
            Arc::new(builder),
            index,
            args.clone(),
            until,
            sent.clone(),
        ));
    }
    let (mut ages, mut backlog_peak, mut samples_missed) = (Vec::new(), 0, 0);
    while Instant::now() < until {
        tokio::time::sleep(Duration::from_secs(2)).await;
        // A saturated database is a result, not a reason to lose the run.
        match waiting(&db).await {
            Ok((backlog, age)) => {
                backlog_peak = backlog_peak.max(backlog);
                ages.push(age * 1000.0);
            }
            Err(_) => samples_missed += 1,
        }
        sampler.tick(None);
    }
    let backlog_at_end = waiting(&db).await.map_or(-1, |w| w.0);
    while tasks.join_next().await.is_some() {}
    let load_seconds = load_from.elapsed().as_secs_f64();
    let resources = sampler.finish();
    let per_second =
        |after: Option<f64>, before: Option<f64>| Some((after? - before?) / load_seconds);
    let database_cpu_cores =
        per_second(cgroup_cpu_seconds(args.db_cpu_stat.as_ref()), database_cpu);
    let generator_cpu_cores =
        per_second(measure::process_usage(std::process::id()).0, generator_cpu);
    let counted_during = completed(&db).await? - completed_before;
    let after = DatabaseCounters::read(&db).await?;
    let drain_seconds = drain(&db, Duration::from_secs(300)).await?;
    let database_bytes: i64 = sqlx::query_scalar("SELECT pg_database_size(current_database())")
        .fetch_one(&db)
        .await?;
    let sent = std::mem::take(&mut *sent.lock().expect("uploads finished"));
    Ok(Report {
        settings: args.clone(),
        host: measure::host(),
        server_environment: std::env::vars()
            .filter(|(name, _)| {
                matches!(
                    name.as_str(),
                    "TANDEM_WORKERS"
                        | "TANDEM_FULL_REPLAY_SECONDS"
                        | "TANDEM_DB_CONNECTIONS"
                        | "TANDEM_RECOUNT_SECONDS"
                        | "TANDEM_MAX_REQUESTS_PER_SECOND"
                )
            })
            .collect(),
        seed_seconds,
        history_rows,
        backfill_seconds,
        backfill_members_per_second: if history_rows > 0 {
            args.builders as f64 / backfill_seconds
        } else {
            0.0
        },
        requests_planned: (args.builders as u64 * args.seconds) / args.cadence_seconds,
        requests_sent: sent.statuses.values().sum(),
        statuses: sent.statuses,
        events_accepted_per_second: sent.accepted as f64 / load_seconds,
        ingest: Latency::of(sent.latencies),
        backlog_peak,
        backlog_at_end,
        samples_missed,
        oldest_due: Latency::of(ages),
        counts_completed: counted_during,
        counts_per_second: counted_during as f64 / load_seconds,
        drain_seconds,
        server_cpu_cores: resources.cpu_seconds.map(|s| s / load_seconds),
        server_peak_rss_mib: resources.peak_rss_mib,
        database_cpu_cores,
        generator_cpu_cores,
        database: after.since(&before),
        database_bytes,
    })
}
