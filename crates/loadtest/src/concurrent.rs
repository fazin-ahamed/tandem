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
    /// Refuse non-loopback databases, large fixture budgets and catch-up sends after the load window.
    /// This starts a private server on loopback; it never tests an existing HTTP deployment.
    #[arg(long)]
    pub bounded_local: bool,
    /// Leave checkpoint timing to PostgreSQL instead of forcing one immediately after seeding.
    #[arg(long)]
    pub natural_checkpoints: bool,
    /// In bounded runs, give N uploads an isolated five-second edit and check it via project time reads.
    #[arg(long, default_value_t = 0)]
    pub credit_probes: usize,
    /// Use the first live occurrence of each sampled sender instead of a historical backfill.
    #[arg(long)]
    pub fresh_credit_probes: bool,
    /// Number of simulated uploaders behind each shared proxy address.
    #[arg(long, default_value_t = 1)]
    pub peers_per_egress: usize,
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
    /// Bounded only, indexed by original scheduled second. Missing replies remain visible.
    scheduled_seconds: Vec<ScheduledSecond>,
    requests_sent: u64,
    /// Planned under the driver schedule, not the number of live sockets.
    planned_senders: usize,
    distinct_senders: usize,
    fully_acknowledged_senders: usize,
    socket_connections_measured: Option<usize>,
    scheduled_events: u64,
    submitted_events: u64,
    accepted_events: u64,
    durable_new_event_rows: i64,
    distinct_durable_senders: usize,
    senders_with_ack_row_mismatch: usize,
    incomplete_driver_tasks: usize,
    accounting_matches: bool,
    /// Compare the complete multiset after drain, including member and device. Bounded runs only.
    durable_ids_match: Option<bool>,
    /// Includes work queueing and generation before dispatch (including failed attempts).
    scheduled_to_reply: Latency,
    /// Delay between each original slot and starting its HTTP request.
    driver_lag: Latency,
    /// All WAL inserted on the cluster during this window, including concurrent workers.
    cluster_wal_bytes: i64,
    /// Exact isolated edits visible in non-provisional project time. Missing probes never pass the gate.
    visible_credit: Latency,
    /// Fresh probes only. Includes the time each event waited for its scheduled upload.
    occurrence_to_visible: Option<Latency>,
    /// Fully acknowledged live events from the bounded schedule. Excludes historical probe edits.
    occurrence_to_ack: Option<Latency>,
    /// Failed or missing responses rank after every complete acknowledgement. Null if p95 is one.
    all_planned_ack_p95_ms: Option<f64>,
    probe_reads: Latency,
    probe_errors: usize,
    /// Only successful, fully accepted batches; coverage must be read alongside it.
    scheduled_to_ack: Latency,
    statuses: BTreeMap<String, u64>,
    /// Wall time through the last reply/measurement, not the offered window.
    elapsed_through_replies_seconds: f64,
    events_accepted_per_second: f64,
    ingest: Latency,
    /// Members waiting past their debounce, sampled every two seconds.
    backlog_peak: i64,
    backlog_at_end: i64,
    /// Samples the database was too busy to answer. Backlog figures are from the ones it did.
    samples_missed: u64,
    /// Fixed-phase slots; unavailable/late queries remain null rather than becoming zero.
    queue_samples: Vec<QueueSample>,
    /// How long the longest-waiting member had been due, sampled every two seconds.
    oldest_due: Latency,
    counts_completed: i64,
    counts_per_second: f64,
    /// After the last upload, until nobody is waiting. None when it did not finish in time.
    drain_seconds: Option<f64>,
    /// Upper bound from the last HTTP result to observing an empty queue, including sampling delays.
    last_reply_to_empty_seconds: Option<f64>,
    server_cpu_cores: Option<f64>,
    server_peak_rss_mib: Option<f64>,
    database_cpu_cores: Option<f64>,
    generator_cpu_cores: Option<f64>,
    database: DatabaseCounters,
    database_bytes: i64,
}

#[derive(Debug, Serialize)]
struct QueueSample {
    planned_second: u64,
    due_members: Option<i64>,
    oldest_due_ms: Option<f64>,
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

#[derive(Default, Debug, Serialize)]
struct ScheduledSecond {
    planned: u64,
    outcomes: u64,
    refused_429: u64,
    fully_acked: u64,
    acked_within_250ms: u64,
}

#[derive(Default)]
struct Sent {
    seconds: Vec<ScheduledSecond>,
    latencies: Vec<f64>,
    statuses: BTreeMap<String, u64>,
    accepted: u64,
    submitted: u64,
    scheduled_reply: Vec<f64>,
    driver_lag: Vec<f64>,
    scheduled_ack: Vec<f64>,
    occurrence_ack: Vec<f64>,
    last_reply: Option<Instant>,
    /// Actual (including zero-ack) senders, indexed only in memory.
    per_user: BTreeMap<Uuid, u64>,
    expected_ids: Vec<(Uuid, Uuid, Uuid)>,
}

/// Exact deterministic phasing: latency is relative to a common experiment origin, not task startup.
/// Equal spacing is a smooth reference workload, not a claim about bursty real clients.
#[derive(Clone, Copy)]
struct Schedule {
    offset: Duration,
    ticks: u64,
    carry: f64,
    per_tick: f64,
}
impl Schedule {
    fn for_user(index: usize, users: usize, seconds: u64, cadence_seconds: u64, eps: f64) -> Self {
        let cadence_ns = u128::from(cadence_seconds) * 1_000_000_000;
        let horizon_ns = u128::from(seconds) * 1_000_000_000;
        let offset_ns = cadence_ns * index as u128 / users as u128;
        let ticks = horizon_ns.saturating_sub(offset_ns).div_ceil(cadence_ns) as u64;
        Self {
            offset: Duration::from_nanos(offset_ns as u64),
            ticks,
            // Stagger fractional event credits across people as well as upload phases.
            carry: (index as f64 + 0.5) / users as f64,
            per_tick: eps * cadence_seconds as f64,
        }
    }
    fn through(&self, ticks: u64) -> u64 {
        (self.carry + ticks as f64 * self.per_tick).floor() as u64
    }
    fn record_slots(&self, seconds: &mut [ScheduledSecond], cadence: u64) {
        for tick in 0..self.ticks {
            if self.through(tick + 1) > self.through(tick) {
                seconds[(self.offset.as_secs() + tick * cadence) as usize].planned += 1;
            }
        }
    }
    fn counts(&self) -> (u64, u64) {
        let events = self.through(self.ticks);
        (self.ticks.min(events), events)
    }
}

fn check_local_admin(admin: &str) -> Result<()> {
    let u = url::Url::parse(admin).map_err(|_| anyhow::anyhow!("invalid local database URL"))?;
    // Non-special URL schemes can expose an IPv4 literal as a domain. Parse it as an IP,
    // never resolve a hostname. Query parameters that could select another host are refused.
    let local = u
        .host_str()
        .unwrap_or("")
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<std::net::IpAddr>()
        .is_ok_and(|address| address.is_loopback());
    anyhow::ensure!(
        matches!(u.scheme(), "postgres" | "postgresql")
            && local
            && u.fragment().is_none()
            && u.query_pairs()
                .all(|(k, v)| k == "sslmode" && v == "disable"),
        "--bounded-local requires a numeric loopback PostgreSQL address without override parameters"
    );
    Ok(())
}

/// A malformed response cannot certify a full acknowledgment (even if it repeats "accepted").
fn accepted_indices(body: &Value, expected: usize) -> usize {
    let Some(results) = body["results"].as_array().filter(|r| r.len() == expected) else {
        return 0;
    };
    let mut seen = vec![false; expected];
    let mut accepted = 0;
    for entry in results {
        let Some(index) = entry["index"]
            .as_u64()
            .and_then(|i| usize::try_from(i).ok())
            .filter(|&i| i < expected && !seen[i])
        else {
            return 0;
        };
        seen[index] = true;
        accepted += usize::from(entry["status"] == "accepted");
    }
    accepted
}

/// Treat missing outcomes as unbounded instead of quietly reducing the denominator.
fn all_planned_p95(ack: &mut [f64], planned: u64) -> Option<f64> {
    let rank = usize::try_from((planned * 95).div_ceil(100)).ok()?;
    if rank == 0 || rank > ack.len() || ack.len() as u64 > planned {
        return None;
    }
    Some(*ack.select_nth_unstable_by(rank - 1, f64::total_cmp).1)
}

#[derive(Clone, Copy)]
struct UploadPlan {
    index: usize,
    schedule: Schedule,
    start: Instant,
    origin_ms: i64,
    until: Instant,
    cadence_seconds: u64,
    history: usize,
    bounded: bool,
    // Only historical probes override their occurrence time.
    probe: Option<(u64, Option<i64>)>,
}

// At 1,000 uploads/s the last slot is just 1 ms before the cutoff. Tokio's
// millisecond timer can round that wake past the end even on an idle host.
// Use an OS timer for the last few slots without moving any deadline, sending
// early, blocking the runtime, or granting a grace period after the cutoff.
async fn wait_for_slot(deadline: Instant, until: Instant) {
    if until.saturating_duration_since(deadline) <= Duration::from_millis(2) {
        tokio::time::sleep_until((deadline - Duration::from_millis(5)).into()).await;
        tokio::task::spawn_blocking(move || {
            std::thread::sleep(deadline.saturating_duration_since(Instant::now()))
        })
        .await
        .expect("upload timer failed");
    } else {
        tokio::time::sleep_until(deadline.into()).await;
    }
}

async fn upload(
    client: reqwest::Client,
    url: Arc<str>,
    builder: Builder,
    plan: UploadPlan,
    sent: Arc<Mutex<Sent>>,
) {
    let UploadPlan {
        index,
        schedule,
        start,
        origin_ms,
        until,
        cadence_seconds,
        history,
        bounded,
        probe,
    } = plan;
    let cadence = Duration::from_secs(cadence_seconds);
    let address = format!(
        "10.{}.{}.{}",
        index >> 16 & 255,
        index >> 8 & 255,
        index & 255
    );
    let first = start + schedule.offset;
    let mut sequence = history as u64;
    for tick in 0..schedule.ticks {
        let deadline = first + cadence.mul_f64(tick as f64);
        wait_for_slot(deadline, until).await;
        // Do not hide saturation by delivering a burst of missed slots minutes after the run.
        if bounded && Instant::now() >= until {
            break;
        }
        let count = (schedule.through(tick + 1) - schedule.through(tick)) as usize;
        if count == 0 {
            continue;
        }
        // The synthetic source works on schedule even when its HTTP client runs late.
        let slot_ms = origin_ms + deadline.duration_since(start).as_millis() as i64;
        let gap = (cadence_seconds as i64 * 1_000) / count as i64;
        let events: Vec<Value> = (0..count)
            .map(|n| {
                sequence += 1;
                let at = slot_ms - (count - n) as i64 * gap;
                if let Some((target, historical)) = probe
                    && tick == target
                    && n == 0
                {
                    // Substitute one known edit without changing any batch size or deadline.
                    let mut edit = event(&builder, 2, historical.unwrap_or(at), "probe");
                    edit["sequence"] = json!(sequence);
                    return edit;
                }
                event(&builder, sequence, at, "live")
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
                let accepted = if status == reqwest::StatusCode::ACCEPTED {
                    accepted_indices(&body, count)
                } else {
                    0
                };
                (status.as_u16().to_string(), accepted as u64)
            }
            Err(error) if error.is_timeout() => ("timeout".to_owned(), 0),
            Err(_) => ("transport_error".to_owned(), 0),
        };
        let finished = Instant::now();
        let since_due = finished.saturating_duration_since(deadline).as_secs_f64() * 1000.0;
        let mut sent = sent.lock().expect("no upload panics holding it");
        if bounded {
            let row = &mut sent.seconds[deadline.duration_since(start).as_secs() as usize];
            row.outcomes += 1;
            row.refused_429 += u64::from(status == "429");
            if accepted == count as u64 && status == "202" {
                row.fully_acked += 1;
                row.acked_within_250ms += u64::from(since_due <= 250.0);
            }
            sent.expected_ids.extend(events.iter().map(|event| {
                let id = event["event_id"].as_str().unwrap().parse::<Uuid>().unwrap();
                (builder.user, builder.device, id)
            }));
        }
        sent.last_reply = Some(sent.last_reply.map_or(finished, |last| last.max(finished)));
        sent.submitted += count as u64;
        *sent.per_user.entry(builder.user).or_default() += accepted;
        sent.scheduled_reply.push(since_due);
        sent.driver_lag
            .push(started.saturating_duration_since(deadline).as_secs_f64() * 1000.0);
        if accepted == count as u64 && status == "202" {
            sent.scheduled_ack.push(since_due);
            if bounded {
                for (n, event) in events.iter().enumerate() {
                    if n == 0 && matches!(probe, Some((target, Some(_))) if target == tick) {
                        continue;
                    }
                    let waited = slot_ms - event["occurred_at_ms"].as_i64().unwrap();
                    sent.occurrence_ack.push(since_due + waited as f64);
                }
            }
        }
        sent.latencies
            .push(finished.duration_since(started).as_secs_f64() * 1000.0);
        *sent.statuses.entry(status).or_default() += 1;
        sent.accepted += accepted;
    }
}

async fn observe_credit(
    client: reqwest::Client,
    url: String,
    cookie: String,
    due: Instant,
) -> (Vec<f64>, Option<f64>, usize) {
    let mut reads = Vec::new();
    let mut errors = 0;
    let until = due + Duration::from_secs(30);
    tokio::time::sleep_until((due + Duration::from_millis(500)).into()).await;
    while Instant::now() < until {
        let start = Instant::now();
        let request = async {
            let bytes = client
                .get(&url)
                .header("cookie", &cookie)
                .send()
                .await?
                .error_for_status()?
                .bytes()
                .await?;
            Ok::<_, anyhow::Error>(serde_json::from_slice::<Value>(&bytes)?)
        };
        let result = tokio::time::timeout_at(until.into(), request).await;
        reads.push(start.elapsed().as_secs_f64() * 1_000.0);
        match result {
            Ok(Ok(body)) if body["total_milliseconds"] == 5_000 && body["provisional"] == false => {
                return (reads, Some(due.elapsed().as_secs_f64() * 1_000.0), errors);
            }
            Ok(Ok(body)) if body["provisional"] == true || body["total_milliseconds"] == 0 => {}
            _ => errors += 1,
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    (reads, None, errors)
}

pub async fn run(args: ConcurrentArgs) -> Result<()> {
    anyhow::ensure!(
        args.peers_per_egress > 0
            && args.builders > 0
            && args.cadence_seconds > 0
            && args.seconds > 0,
        "builders, peers per egress, cadence and seconds must be above zero"
    );
    anyhow::ensure!(
        args.seconds <= 86_400
            && args.cadence_seconds <= 3_600
            && args.builders <= 100_000
            && args.events_per_second.is_finite()
            && args.events_per_second > 0.0
            && args.events_per_second * args.cadence_seconds as f64 <= 200.0,
        "workload exceeds valid timing, builder, or 200-event per-upload bounds"
    );
    anyhow::ensure!(
        args.credit_probes == 0
            || (args.bounded_local
                && args.credit_probes <= args.builders.min(100)
                && args.seconds >= args.cadence_seconds
                && args.events_per_second * args.cadence_seconds as f64 >= 1.0),
        "credit probes require a bounded run with at least one complete cadence and event per slot, at most 100 distinct members"
    );
    // The first edit must be exactly one cadence old and end no later than the next
    // occurrence. The time endpoint can then establish exactly five seconds in isolation.
    anyhow::ensure!(
        !args.fresh_credit_probes
            || (args.credit_probes > 0
                && args.cadence_seconds >= 5
                && (args.events_per_second * args.cadence_seconds as f64).ceil()
                    <= (args.cadence_seconds / 5).min(2) as f64),
        "fresh credit probes require probes and one or two events per cadence, at least 5s apart"
    );
    if args.bounded_local {
        anyhow::ensure!(
            args.builders <= 15_000
                && args.seconds <= 120
                && args.builders.saturating_mul(args.history_events) <= 1_000_000
                && args.builders as u64 * args.seconds.div_ceil(args.cadence_seconds) <= 200_000,
            "bounded-local fixture cap exceeded"
        );
        let offered_events: u64 = (0..args.builders)
            .map(|i| {
                Schedule::for_user(
                    i,
                    args.builders,
                    args.seconds,
                    args.cadence_seconds,
                    args.events_per_second,
                )
                .counts()
                .1
            })
            .sum();
        anyhow::ensure!(
            (1..=500_000).contains(&offered_events),
            "bounded-local requires 1..=500,000 planned live events"
        );
        check_local_admin(
            args.database_url
                .as_deref()
                .context("--bounded-local needs an explicit synthetic local test database URL")?,
        )?;
    }
    let binary = server::server_binary(args.server_bin.as_deref())?;
    let admin = match &args.database_url {
        Some(url) => url.clone(),
        None => server::admin_url()?,
    };
    let mut server = Server::start(
        &binary,
        &admin,
        &format!("tandem_concurrent_{}", Uuid::new_v4().simple()),
        false,
        args.server_log.as_deref(),
    )
    .await?;
    // On cancellation, dropping JoinSet aborts outstanding uploads. Teardown still kills the
    // private server and removes only this run's randomly named database.
    let result = if args.bounded_local {
        match tokio::time::timeout(
            Duration::from_secs(args.seconds + 240),
            measure_run(&args, &server),
        )
        .await
        {
            Ok(result) => result,
            Err(_) => Err(anyhow::anyhow!(
                "bounded-local measurement exceeded its wall-clock budget"
            )),
        }
    } else {
        measure_run(&args, &server).await
    };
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
    // Synthetic browser sessions exist only inside the disposable fixture.
    let mut watches = BTreeMap::new();
    for n in 0..args.credit_probes {
        let index = n * args.builders / args.credit_probes;
        let cookie = format!("{:032x}", rand::random::<u128>());
        sqlx::query("INSERT INTO sessions (digest, user_id, expires_at) VALUES ($1, $2, now() + interval '1 hour')")
            .bind(Sha256::digest(cookie.as_bytes()).to_vec()).bind(builders[index].user)
            .execute(&db).await?;
        watches.insert(index, (n, format!("tandem_session={cookie}")));
    }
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
        drain(
            &db,
            Duration::from_secs(if args.bounded_local { 120 } else { 1_800 }),
        )
        .await?
        .context("the history backlog did not drain within the allowed time")?;
    }
    let backfill_seconds = backfill_from.elapsed().as_secs_f64();
    eprintln!("counted the history in {backfill_seconds:.0} s");
    // Flush what seeding wrote, so the measured minutes don't pay for it.
    if !args.natural_checkpoints {
        sqlx::query("CHECKPOINT").execute(&db).await?;
    }

    let url: Arc<str> = format!("{}/api/v1/events/batch", server.origin).into();
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .build()?;
    let mut measurements = Sent::default();
    if args.bounded_local {
        measurements
            .seconds
            .resize_with(args.seconds as usize, ScheduledSecond::default);
        for i in 0..args.builders {
            Schedule::for_user(
                i,
                args.builders,
                args.seconds,
                args.cadence_seconds,
                args.events_per_second,
            )
            .record_slots(&mut measurements.seconds, args.cadence_seconds);
        }
    }
    let sent = Arc::new(Mutex::new(measurements));
    let completed_before = completed(&db).await?;
    let before = DatabaseCounters::read(&db).await?;
    let wal_start: String = sqlx::query_scalar("SELECT pg_current_wal_insert_lsn()::text")
        .fetch_one(&db)
        .await?;
    let mut sampler = Sampler::new(server.pid());
    let database_cpu = cgroup_cpu_seconds(args.db_cpu_stat.as_ref());
    let generator_cpu = measure::process_usage(std::process::id()).0;
    // Seeding is committed before this database-clock anchor; the private database has no other writers.
    let db_anchor: chrono::DateTime<chrono::Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&db)
        .await?;
    let load_from = Instant::now();
    let until = load_from + Duration::from_secs(args.seconds);
    let mut tasks = tokio::task::JoinSet::new();
    let mut probes = tokio::task::JoinSet::new();
    let mut expected = BTreeMap::new();
    let mut requests_planned = 0;
    let mut scheduled_events = 0;
    for (index, builder) in builders.into_iter().enumerate() {
        let schedule = Schedule::for_user(
            index,
            args.builders,
            args.seconds,
            args.cadence_seconds,
            args.events_per_second,
        );
        let (requests, events) = schedule.counts();
        if requests > 0 {
            expected.insert(builder.user, events);
        }
        requests_planned += requests;
        scheduled_events += events;
        let probe = watches.remove(&index).map(|(n, cookie)| {
            let tick = if args.fresh_credit_probes {
                0
            } else {
                n as u64 % schedule.ticks
            };
            let due =
                load_from + schedule.offset + Duration::from_secs(tick * args.cadence_seconds);
            // Keep the historical correction scenario separate from fresh visible credit.
            let historical =
                (!args.fresh_credit_probes).then_some(db_anchor - chrono::Duration::hours(1));
            let at = historical.unwrap_or_else(|| {
                db_anchor + chrono::Duration::milliseconds(schedule.offset.as_millis() as i64)
                    - chrono::Duration::seconds(args.cadence_seconds as i64)
            });
            let (from, to) = if args.fresh_credit_probes {
                (0, 5)
            } else {
                (-10, 10)
            };
            let stamp = |time: chrono::DateTime<chrono::Utc>| {
                time.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
            };
            let path = format!(
                "{}/api/v1/projects/{}/time?from={}&to={}",
                server.origin,
                builder.project,
                stamp(at + chrono::Duration::seconds(from)),
                stamp(at + chrono::Duration::seconds(to))
            );
            probes.spawn(observe_credit(client.clone(), path, cookie, due));
            (tick, historical.map(|at| at.timestamp_millis()))
        });
        tasks.spawn(upload(
            client.clone(),
            url.clone(),
            builder,
            UploadPlan {
                index: index / args.peers_per_egress,
                schedule,
                start: load_from,
                origin_ms: db_anchor.timestamp_millis(),
                until,
                cadence_seconds: args.cadence_seconds,
                history: args.history_events,
                bounded: args.bounded_local,
                probe,
            },
            sent.clone(),
        ));
    }
    let (mut ages, mut backlog_peak, mut samples_missed) = (Vec::new(), 0, 0);
    let mut queue_samples = Vec::new();
    for slot in 1..=args.seconds / 2 {
        let planned_second = 2 * slot;
        let due = load_from + Duration::from_secs(planned_second);
        tokio::time::sleep_until(due.into()).await;
        let deadline = due + Duration::from_secs(1);
        // A blocked sampler must not silently skip slots or call late answers on-time.
        let observation = if Instant::now() < deadline {
            tokio::time::timeout_at(deadline.into(), waiting(&db))
                .await
                .ok()
                .and_then(Result::ok)
        } else {
            None
        };
        if let Some((backlog, age)) = observation {
            backlog_peak = backlog_peak.max(backlog);
            ages.push(age * 1000.0);
        } else {
            samples_missed += 1;
        }
        queue_samples.push(QueueSample {
            planned_second,
            due_members: observation.map(|(n, _)| n),
            oldest_due_ms: observation.map(|(_, seconds)| seconds * 1000.0),
        });
        sampler.tick(None);
    }
    tokio::time::sleep_until(until.into()).await;
    let backlog_at_end = tokio::time::timeout(Duration::from_secs(1), waiting(&db))
        .await
        .ok()
        .and_then(Result::ok)
        .map_or(-1, |w| w.0);
    let mut incomplete_driver_tasks = 0;
    while let Some(result) = tasks.join_next().await {
        if result.is_err() {
            incomplete_driver_tasks += 1;
        }
    }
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
    let cluster_wal_bytes: i64 = sqlx::query_scalar(
        "SELECT pg_wal_lsn_diff(pg_current_wal_insert_lsn(), $1::text::pg_lsn)::bigint",
    )
    .bind(wal_start)
    .fetch_one(&db)
    .await?;
    let drain_seconds = drain(
        &db,
        Duration::from_secs(if args.bounded_local { 60 } else { 300 }),
    )
    .await?;
    let observed_empty = drain_seconds.map(|_| Instant::now());
    let database_bytes: i64 = sqlx::query_scalar("SELECT pg_database_size(current_database())")
        .fetch_one(&db)
        .await?;
    let (mut visible, mut reads, mut probe_errors) = (Vec::new(), Vec::new(), 0);
    while let Some(result) = probes.join_next().await {
        let (times, delay, errors) = result?;
        visible.extend(delay);
        reads.extend(times);
        probe_errors += errors;
    }
    let mut sent = std::mem::take(&mut *sent.lock().expect("uploads finished"));
    let durable_ids_match = if args.bounded_local {
        let mut stored = sqlx::query_as::<_, (Uuid, Uuid, Uuid)>(
            "SELECT user_id, device_id, event_id FROM events WHERE received_at >= $1",
        )
        .bind(db_anchor)
        .fetch_all(&db)
        .await?;
        stored.sort_unstable();
        sent.expected_ids.sort_unstable();
        Some(stored == sent.expected_ids)
    } else {
        None
    };
    let durable: BTreeMap<Uuid, i64> = sqlx::query_as::<_, (Uuid, i64)>(
        "SELECT user_id, count(*) FROM events WHERE received_at >= $1 GROUP BY user_id",
    )
    .bind(db_anchor)
    .fetch_all(&db)
    .await?
    .into_iter()
    .collect();
    let mismatched = sent
        .per_user
        .iter()
        .filter(|(user, count)| durable.get(*user).copied().unwrap_or(0) != **count as i64)
        .count()
        + durable
            .keys()
            .filter(|user| !sent.per_user.contains_key(*user))
            .count();
    let fully_acknowledged_senders = expected
        .iter()
        .filter(|(user, count)| sent.per_user.get(*user) == Some(*count))
        .count();
    let requests_sent: u64 = sent.statuses.values().sum();
    let accounting_matches = durable_ids_match != Some(false)
        && requests_planned > 0
        && scheduled_events > 0
        && incomplete_driver_tasks == 0
        && requests_sent == requests_planned
        && sent.scheduled_ack.len() as u64 == requests_planned
        && sent.submitted == scheduled_events
        && sent.accepted == scheduled_events
        && fully_acknowledged_senders == expected.len()
        && mismatched == 0;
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
                        | "TANDEM_SHARED_UPLOADS"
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
        requests_planned,
        scheduled_seconds: sent.seconds,
        requests_sent,
        planned_senders: expected.len(),
        distinct_senders: sent.per_user.len(),
        fully_acknowledged_senders,
        socket_connections_measured: None,
        scheduled_events,
        submitted_events: sent.submitted,
        accepted_events: sent.accepted,
        durable_new_event_rows: durable.values().sum(),
        distinct_durable_senders: durable.len(),
        senders_with_ack_row_mismatch: mismatched,
        incomplete_driver_tasks,
        accounting_matches,
        durable_ids_match,
        scheduled_to_reply: Latency::of(sent.scheduled_reply),
        driver_lag: Latency::of(sent.driver_lag),
        occurrence_to_visible: args.fresh_credit_probes.then(|| {
            Latency::of(
                visible
                    .iter()
                    .map(|v| v + args.cadence_seconds as f64 * 1000.0)
                    .collect(),
            )
        }),
        occurrence_to_ack: args.bounded_local.then(|| Latency::of(sent.occurrence_ack)),
        all_planned_ack_p95_ms: all_planned_p95(&mut sent.scheduled_ack, requests_planned),
        visible_credit: Latency::of(visible),
        probe_reads: Latency::of(reads),
        probe_errors,
        cluster_wal_bytes,
        scheduled_to_ack: Latency::of(sent.scheduled_ack),
        statuses: sent.statuses,
        elapsed_through_replies_seconds: load_seconds,
        events_accepted_per_second: sent.accepted as f64 / load_seconds,
        ingest: Latency::of(sent.latencies),
        backlog_peak,
        backlog_at_end,
        samples_missed,
        queue_samples,
        oldest_due: Latency::of(ages),
        counts_completed: counted_during,
        counts_per_second: counted_during as f64 / load_seconds,
        drain_seconds,
        last_reply_to_empty_seconds: observed_empty
            .zip(sent.last_reply)
            .map(|(empty, last)| empty.duration_since(last).as_secs_f64()),
        server_cpu_cores: resources.cpu_seconds.map(|s| s / load_seconds),
        server_peak_rss_mib: resources.peak_rss_mib,
        database_cpu_cores,
        generator_cpu_cores,
        database: after.since(&before),
        database_bytes,
    })
}

#[cfg(test)]
mod bounded_tests {
    use super::*;

    #[test]
    fn scheduled_seconds_include_missed_slots_and_exclude_empty_batches() {
        for (users, horizon, cadence, eps) in [(7, 19, 10, 0.04), (15_000, 20, 10, 0.15)] {
            let mut seconds: Vec<_> = (0..horizon).map(|_| ScheduledSecond::default()).collect();
            let mut planned = 0;
            for i in 0..users {
                let s = Schedule::for_user(i, users, horizon, cadence, eps);
                s.record_slots(&mut seconds, cadence);
                planned += s.counts().0;
            }
            assert_eq!(seconds.iter().map(|s| s.planned).sum::<u64>(), planned);
            assert!(seconds.iter().all(|s| s.fully_acked == 0));
            if users == 15_000 {
                assert!(seconds.iter().all(|s| s.planned == 1_500));
            }
        }
    }

    #[test]
    fn failures_and_missing_slots_sort_after_the_last_ack() {
        let mut acks: Vec<_> = (1..=20).rev().map(f64::from).collect();
        assert_eq!(all_planned_p95(&mut acks, 20), Some(19.0));
        assert_eq!(all_planned_p95(&mut acks, 21), Some(20.0));
        assert_eq!(all_planned_p95(&mut acks, 22), None);
        assert_eq!(all_planned_p95(&mut acks, 19), None);
        assert_eq!(all_planned_p95(&mut [], 0), None);
    }

    #[tokio::test]
    async fn final_timer_never_advances_a_slot() {
        let deadline = Instant::now() + Duration::from_millis(10);
        wait_for_slot(deadline, deadline + Duration::from_millis(1)).await;
        assert!(Instant::now() >= deadline);
    }

    #[test]
    fn balanced_ten_thousand_reference_and_event_headroom() {
        for (eps, desired) in [(0.15, 30_000), (0.225, 45_000)] {
            let mut actual = (0, 0);
            for ix in 0..10_000 {
                let p = Schedule::for_user(ix, 10_000, 20, 10, eps);
                assert_eq!(p.ticks, 2);
                let planned = p.counts();
                let mut enumerated = (0, 0);
                for tick in 0..p.ticks {
                    let count = p.through(tick + 1) - p.through(tick);
                    enumerated.0 += u64::from(count > 0);
                    enumerated.1 += count;
                }
                assert_eq!(planned, enumerated);
                actual.0 += planned.0;
                actual.1 += planned.1;
            }
            assert_eq!(actual, (20_000, desired));
        }
    }
    #[test]
    fn incomplete_windows_and_sub_event_rates_report_real_plans() {
        assert_eq!(Schedule::for_user(0, 2, 5, 10, 0.15).ticks, 1);
        assert_eq!(Schedule::for_user(1, 2, 5, 10, 0.15).ticks, 0);
        let p = Schedule::for_user(0, 1, 20, 10, 0.025);
        assert_eq!(p.counts(), (1, 1));
    }
    #[test]
    fn acknowledgment_must_cover_distinct_input_positions() {
        let response = |x| json!({"results": x});
        let a = json!({"index":0,"status":"accepted"});
        let b = json!({"index":1,"status":"accepted"});
        assert_eq!(
            accepted_indices(&response(vec![b.clone(), a.clone()]), 2),
            2
        );
        assert_eq!(
            accepted_indices(&response(vec![a.clone(), a.clone()]), 2),
            0
        );
        assert_eq!(accepted_indices(&response(vec![a.clone()]), 2), 0);
        assert_eq!(
            accepted_indices(
                &response(vec![a.clone(), json!({"index":1,"status":"rejected"})]),
                2
            ),
            1
        );
        assert_eq!(
            accepted_indices(
                &response(vec![a, json!({"index":4,"status":"accepted"})]),
                2
            ),
            0
        );
    }
    #[test]
    fn bounded_local_will_not_drive_remote_or_parameter_redirected_database() {
        for url in [
            "postgres://bench@127.0.0.1:55443/postgres",
            "postgresql://[::1]/postgres?sslmode=disable",
        ] {
            assert!(check_local_admin(url).is_ok());
        }
        for url in [
            "postgres://remote.example/db",
            "postgres://127.0.0.1/db?host=remote.example",
            "https://127.0.0.1/db",
            "postgres://localhost/db",
        ] {
            assert!(check_local_admin(url).is_err());
        }
    }
}
