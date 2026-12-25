// SPDX-License-Identifier: AGPL-3.0-only
//! The driver. It provisions members and paired devices through the server's own routes, sends the model's events
//! through the real batch ingest and WakaTime-compatible endpoints, reads through the real read routes, and writes
//! down what each one cost. Nothing is written to the database: members, devices, projects, keys, grants and
//! events all arrive as requests, the way a recorder and a dashboard make them arrive.

use crate::measure::{self, DatabaseCounters, Explain, Latency, Sampler};
use crate::model::{
    self, Generator, LiveFeed, MemberPlan, Plan, REPLAY_DAYS, UPLOAD_EVERY_MS, batches,
    client_address,
};
use crate::server::Server;
use anyhow::{Context, Result};
use base64::Engine;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use uuid::Uuid;

/// Seconds a working device waits between uploads: the recorder's own slot.
const SLOT_SECONDS: f64 = UPLOAD_EVERY_MS as f64 / 1000.0;
/// The strings the privacy probe sends. They are synthetic and appear nowhere else in a run.
const PROBE_PATH: &str = "Secret ledger 2026.rs";
const PROBE_PROJECT: &str = "probe-privacy-project";
const PROBE_TEXT: &str = "rewrite the whole module and keep the sentence verbatim";
/// Spacing between one reader's requests. The server allows 20 requests a second per address, and each read
/// route runs several readers at once, so this keeps a read measurement out of the limiter's way.
const READ_PAUSE_MS: u64 = 120;

/// What a run sends, at what size, and for how long. Everything the report needs to restate.
#[derive(Clone, Debug, Serialize)]
pub struct Options {
    /// Fraction of the reference month this run stands for.
    pub scale: f64,
    /// 1, 2 or 4: the agent-heavy variants from Addendum 11.
    pub variant: u64,
    pub seed: u64,
    /// Days of history each member replays before the live phase. The reference month is 30.
    pub backfill_days: i64,
    /// The replay's pace in requests a second, held below the per-credential limit.
    pub backfill_requests_per_second: f64,
    /// Wall seconds for the steady phase, and for each peak phase.
    pub steady_seconds: f64,
    pub peak_seconds: f64,
    /// Seconds of as-fast-as-it-can traffic, looking for where refusals begin.
    pub ceiling_seconds: f64,
    /// How long to wait for the ledger to catch up after the replay. 0 skips the wait.
    pub drain_seconds: f64,
    pub readers: usize,
    pub reads_each: usize,
    /// How many streams also time reconciliation lag and SSE delivery.
    pub watch_streams: usize,
    pub lag_timeout_seconds: f64,
    /// One watched stream in this many sends its heartbeats through the WakaTime endpoint. 0 turns it off.
    pub compat_share: u64,
    /// Paired devices per member, which is how a peak reaches its stream count at a small population.
    pub max_devices_per_member: u64,
    /// A command that dumps the run's database, with `{url}` where the URL goes.
    pub dump_command: Option<String>,
    /// Where the server's own log was appended, when the run asked for one.
    pub server_log: Option<std::path::PathBuf>,
    /// Stop the run after this many seconds.
    pub deadline_seconds: f64,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            scale: 0.01,
            variant: 1,
            seed: 20_261_206,
            backfill_days: REPLAY_DAYS,
            backfill_requests_per_second: 200.0,
            steady_seconds: 60.0,
            peak_seconds: 40.0,
            ceiling_seconds: 8.0,
            drain_seconds: 180.0,
            readers: 8,
            reads_each: 25,
            watch_streams: 8,
            lag_timeout_seconds: 30.0,
            compat_share: 4,
            max_devices_per_member: 40,
            dump_command: None,
            server_log: None,
            deadline_seconds: 1500.0,
        }
    }
}

/// One paired device and the token the register route returned for it.
struct Device {
    id: Uuid,
    user: Uuid,
    token: String,
    /// This device's own client address, so the per-address limits see a fleet rather than one client.
    forwarded: String,
}

/// A member, as the routes made it.
struct Member {
    index: u64,
    user: Uuid,
    cookie: String,
    projects: Vec<Uuid>,
    project_names: Vec<String>,
    devices: Vec<Device>,
    api_key: Option<String>,
    /// An OAuth access token, for the SDK's reads.
    app_token: Option<String>,
}

impl Member {
    fn project_name(&self) -> &str {
        self.project_names
            .first()
            .map(String::as_str)
            .unwrap_or("load-project")
    }
}

/// A response, timed.
struct Reply {
    status: u16,
    body: Value,
    cookie: Option<String>,
    /// What the limiter said to wait, when it refused.
    retry_after: Option<u64>,
    seconds: f64,
    sent: u64,
    received: u64,
}

#[derive(Default)]
struct Tally {
    requests: u64,
    events: u64,
    accepted: u64,
    duplicates: u64,
    conflicts: u64,
    rejected: u64,
    http_errors: u64,
    /// Failed requests by status code. `0` stands for a request that never got a response.
    error_status: BTreeMap<u16, u64>,
    throttled: u64,
    timeouts: u64,
    bytes_sent: u64,
    bytes_received: u64,
    retry_after: Vec<u64>,
    ms: Vec<f64>,
}

impl Tally {
    fn record(&mut self, reply: &Reply, events: usize) {
        self.requests += 1;
        self.events += events as u64;
        self.bytes_sent += reply.sent;
        self.bytes_received += reply.received;
        self.ms.push(reply.seconds * 1000.0);
        if reply.status == 429 {
            self.throttled += 1;
            self.retry_after.push(reply.retry_after.unwrap_or(0));
            return;
        }
        if !(200..300).contains(&reply.status) {
            self.http_errors += 1;
            *self.error_status.entry(reply.status).or_insert(0) += 1;
            return;
        }
        for result in reply.body["results"].as_array().into_iter().flatten() {
            match result["status"].as_str() {
                Some("accepted") => self.accepted += 1,
                Some("duplicate") => self.duplicates += 1,
                Some("conflict") => self.conflicts += 1,
                _ => self.rejected += 1,
            }
        }
    }

    /// A request that never became a response. A timeout is counted apart, because a slow server and a dead
    /// one are different findings.
    fn failed(&mut self, error: &anyhow::Error) {
        self.requests += 1;
        let timeout = error
            .downcast_ref::<reqwest::Error>()
            .is_some_and(|e| e.is_timeout());
        if timeout {
            self.timeouts += 1;
        } else {
            self.http_errors += 1;
            *self.error_status.entry(0).or_insert(0) += 1;
        }
    }
}

/// One measured phase.
#[derive(Clone, Debug, Serialize)]
pub struct Phase {
    pub name: String,
    pub seconds: f64,
    pub streams: u64,
    pub requests: u64,
    pub events_sent: u64,
    pub accepted: u64,
    pub duplicates: u64,
    pub conflicts: u64,
    pub rejected: u64,
    pub http_errors: u64,
    /// The `http_errors` count, split by status code (`0` for a request that never got a response).
    pub http_error_status: BTreeMap<u16, u64>,
    pub throttled: u64,
    pub timeouts: u64,
    /// Requests refused or lost, over all requests.
    pub error_rate: f64,
    pub bytes_sent: u64,
    pub bytes_received: u64,
    pub mean_events_per_request: f64,
    pub target_uploads_per_second: f64,
    pub target_events_per_second: f64,
    pub achieved_uploads_per_second: f64,
    pub achieved_events_per_second: f64,
    /// How much of the target rate the run held, and `extrapolated` when it is below one.
    pub rate_attainment: f64,
    /// The `Retry-After` values, first 32 in the order they arrived.
    pub retry_after_seconds: Vec<u64>,
    /// Every refusal counted, by the `Retry-After` it carried: seconds to how many said that.
    pub retry_after_values: BTreeMap<u64, u64>,
    pub ingest: Latency,
    /// Why the achieved figures differ from the targets, when they do.
    pub note: Option<String>,
}

/// Each value counted, so a run that refused thousands of requests reports that in one line.
fn histogram(values: &[u64]) -> BTreeMap<u64, u64> {
    let mut out = BTreeMap::new();
    for value in values {
        *out.entry(*value).or_insert(0u64) += 1;
    }
    out
}

fn phase_of(name: &str, tally: &Tally, seconds: f64, streams: u64, note: Option<String>) -> Phase {
    let refused = tally.http_errors + tally.throttled + tally.timeouts;
    Phase {
        name: name.to_owned(),
        seconds,
        streams,
        requests: tally.requests,
        events_sent: tally.events,
        accepted: tally.accepted,
        duplicates: tally.duplicates,
        conflicts: tally.conflicts,
        rejected: tally.rejected,
        http_errors: tally.http_errors,
        http_error_status: tally.error_status.clone(),
        throttled: tally.throttled,
        timeouts: tally.timeouts,
        error_rate: if tally.requests > 0 {
            refused as f64 / tally.requests as f64
        } else {
            0.0
        },
        bytes_sent: tally.bytes_sent,
        bytes_received: tally.bytes_received,
        mean_events_per_request: if tally.requests > 0 {
            tally.events as f64 / tally.requests as f64
        } else {
            0.0
        },
        target_uploads_per_second: 0.0,
        target_events_per_second: 0.0,
        achieved_uploads_per_second: if seconds > 0.0 {
            tally.requests as f64 / seconds
        } else {
            0.0
        },
        achieved_events_per_second: if seconds > 0.0 {
            tally.events as f64 / seconds
        } else {
            0.0
        },
        rate_attainment: 0.0,
        retry_after_seconds: tally.retry_after.iter().take(32).copied().collect(),
        retry_after_values: histogram(&tally.retry_after),
        ingest: Latency::of(tally.ms.clone()),
        note,
    }
}

/// One route's reads.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Reads {
    /// Requests made, including the ones that never got an answer.
    pub requests: u64,
    /// Requests that did not come back 2xx with a JSON body: the latency below only covers the ones that did.
    pub errors: u64,
    /// Status code counts, with 0 standing for "no response arrived". A route that fails is only useful if the
    /// report can say with what.
    pub statuses: BTreeMap<u16, u64>,
    pub bytes_received: u64,
    pub latency: Latency,
    /// Responses that parsed and carried the fields the route is supposed to answer with.
    pub checked: u64,
    pub target_ms: f64,
    pub meets_target: Option<bool>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Lag {
    /// Wall seconds from an accepted upload to a ledger revision published after it.
    pub ingest_to_ledger: Latency,
    /// Watched uploads the probe ran on, so a zero above can be read as "nothing was probed" or "every probe
    /// waited too long", which are different findings.
    pub probes: u64,
    /// Watches of those where the ledger became current without a new revision: the recomputed ledger matched the
    /// one stored, so nothing was republished.
    pub queued_clear: u64,
    pub timed_out: u64,
    /// The server debounces a dirty member for 3 s before it reconciles (crates/server/src/reconcile.rs), so a
    /// number below that here would mean the probe is wrong rather than that the server is fast.
    pub debounce_seconds: f64,
    pub queue_depth_peak: i64,
    pub queue_depth_after_backfill: i64,
    pub queue_depth_last: i64,
    pub drain_seconds: f64,
    pub drain_complete: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Sse {
    pub opened: u64,
    pub events: u64,
    /// Seconds from an accepted upload to the invalidation that followed it on that member's stream.
    pub delay: Latency,
    pub note: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct WebhookProbe {
    pub url: String,
    pub created: bool,
    pub deliveries: i64,
    pub attempted: i64,
    pub dead: i64,
    pub delivered: i64,
    pub first_error: Option<String>,
    /// The gap the server wrote between a failed attempt and the next, in seconds.
    pub backoff_seconds: Vec<f64>,
    pub note: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Privacy {
    /// Stored envelopes still carrying a probe path or a prompt-shaped free text: both must be zero.
    pub path_in_events: i64,
    pub branch_in_events: i64,
    /// The project name the WakaTime route derived from the heartbeat.
    pub derived_project: Option<String>,
    pub events_checked: i64,
    pub note: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Idempotency {
    /// Re-sending a batch the server already took: every event comes back a duplicate.
    pub resent: u64,
    pub seen_duplicate: u64,
    /// The same event id with a different body: a conflict, never an overwrite.
    pub resent_changed: u64,
    pub seen_conflict: u64,
    /// An event past the backfill window, and one dated in the future.
    pub seen_rejected: u64,
    /// The statuses a too-large batch and an over-limit body came back with.
    pub refusals: Vec<u16>,
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Compat {
    pub requests: u64,
    pub heartbeats: u64,
    pub latency: Latency,
    pub errors: u64,
    /// Projects the compat route created while naming these heartbeats.
    pub projects: i64,
    /// Beats sent in a category the endpoint is meant to recognise and not store.
    pub skipped: u64,
    pub statuses: Vec<u16>,
    pub note: String,
}

/// What the run measured.
#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub started_at: String,
    pub options: Options,
    pub plan: Plan,
    pub host: BTreeMap<String, String>,
    pub server_version: String,
    pub database: String,
    pub members: u64,
    pub devices: u64,
    pub devices_per_member: u64,
    pub provision_seconds: f64,
    pub seconds: f64,
    pub phases: Vec<Phase>,
    pub reads_during_load: BTreeMap<String, Reads>,
    pub reads_quiet: BTreeMap<String, Reads>,
    pub lag: Lag,
    pub sse: Sse,
    pub webhooks: WebhookProbe,
    pub privacy: Privacy,
    pub idempotency: Idempotency,
    pub compat: Compat,
    pub counters: DatabaseCounters,
    pub cache_hit_ratio: Option<f64>,
    pub resources: measure::Resources,
    pub db: crate::server::DbStats,
    pub explains: Vec<Explain>,
    pub backup: measure::Backup,
    pub not_measured: Vec<String>,
}

/// One member's open stream: the invalidations it saw, and the moment its last upload landed.
#[derive(Clone)]
struct Watch {
    task: Arc<tokio::task::JoinHandle<()>>,
    arrivals: Arc<Mutex<VecDeque<Instant>>>,
    events: Arc<AtomicU64>,
    upload: Arc<Mutex<Option<Instant>>>,
}

/// The watched members, keyed by user.
#[derive(Default)]
struct Watches {
    inner: Mutex<HashMap<Uuid, Watch>>,
}

impl Watches {
    fn add(&self, user: Uuid, watch: Watch) {
        self.inner
            .lock()
            .expect("the watch map")
            .insert(user, watch);
    }

    fn get(&self, user: Uuid) -> Option<Watch> {
        self.inner
            .lock()
            .expect("the watch map")
            .get(&user)
            .cloned()
    }

    fn len(&self) -> usize {
        self.inner.lock().expect("the watch map").len()
    }

    fn close(&self) {
        for watch in self.inner.lock().expect("the watch map").values() {
            watch.task.abort();
        }
        self.inner.lock().expect("the watch map").clear();
    }
}

/// Where the watched probes put their numbers.
#[derive(Clone, Default)]
struct Samples {
    lags: Arc<Mutex<Vec<f64>>>,
    delays: Arc<Mutex<Vec<f64>>>,
    timed_out: Arc<AtomicU64>,
    /// Watches watched uploads that the queue cleared without a new revision appearing, which is the server
    /// saying the ledger already said the same thing.
    stayed_queued_clear: Arc<AtomicU64>,
    /// Watched uploads that started a lag probe, so a short list has a denominator.
    watched_uploads: Arc<AtomicU64>,
    /// The lag and delay probes run after the upload they watch, so the phase waits for these before it reads
    /// the lists: a lag still in flight would be reported as a lag that never happened.
    probes: Arc<Mutex<Vec<tokio::task::JoinHandle<()>>>>,
}

pub struct Driver {
    http: reqwest::Client,
    origin: String,
    host: String,
    binary: PathBuf,
    db_url: String,
    opts: Options,
    plan: Plan,
    started: Instant,
    deadline: Duration,
}

/// The driver is shared with the tasks it spawns.
pub type Shared = Arc<Driver>;

impl Driver {
    pub fn new(binary: &std::path::Path, server: &Server, opts: Options) -> Result<Shared> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .pool_max_idle_per_host(256)
            .build()?;
        let plan = model::plan(opts.scale, opts.variant);
        let deadline = Duration::from_secs_f64(opts.deadline_seconds.max(0.0));
        Ok(Arc::new(Driver {
            http,
            origin: server.origin.clone(),
            host: server.host.clone(),
            binary: binary.to_path_buf(),
            db_url: server.url.clone(),
            opts,
            plan,
            started: Instant::now(),
            deadline,
        }))
    }

    fn expired(&self) -> bool {
        self.started.elapsed() > self.deadline
    }

    async fn send(
        &self,
        method: reqwest::Method,
        path: &str,
        cookie: Option<&str>,
        bearer: Option<&str>,
        forwarded: &str,
        body: Option<&Value>,
    ) -> Result<Reply> {
        let mut request = self
            .http
            .request(method, format!("{}{path}", self.origin))
            .header(reqwest::header::ORIGIN, &self.origin)
            .header("x-forwarded-for", forwarded);
        if let Some(cookie) = cookie {
            request = request.header(reqwest::header::COOKIE, cookie);
        }
        if let Some(token) = bearer {
            request = request.header(reqwest::header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let text = body.map(|b| b.to_string());
        if let Some(text) = &text {
            request = request
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(text.clone());
        }
        let sent = text.map(|t| t.len() as u64).unwrap_or(0);
        let at = Instant::now();
        let reply = request.send().await?;
        let status = reply.status().as_u16();
        let cookie = reply
            .headers()
            .get(reqwest::header::SET_COOKIE)
            .and_then(|v| v.to_str().ok())
            .map(|v| v.split(';').next().unwrap_or(v).to_owned());
        let retry_after = reply
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse().ok());
        let bytes = reply.bytes().await?;
        Ok(Reply {
            status,
            body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
            cookie,
            retry_after,
            seconds: at.elapsed().as_secs_f64(),
            sent,
            received: bytes.len() as u64,
        })
    }

    async fn get(
        &self,
        path: &str,
        cookie: Option<&str>,
        bearer: Option<&str>,
        forwarded: &str,
    ) -> Result<Reply> {
        self.send(reqwest::Method::GET, path, cookie, bearer, forwarded, None)
            .await
    }

    async fn post(
        &self,
        path: &str,
        cookie: Option<&str>,
        bearer: Option<&str>,
        body: &Value,
        forwarded: &str,
    ) -> Result<Reply> {
        self.send(
            reqwest::Method::POST,
            path,
            cookie,
            bearer,
            forwarded,
            Some(body),
        )
        .await
    }

    async fn form(
        &self,
        path: &str,
        pairs: &[(&str, String)],
        cookie: Option<&str>,
    ) -> Result<Reply> {
        let body = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(pairs)
            .finish();
        let mut request = self
            .http
            .post(format!("{}{path}", self.origin))
            .header(reqwest::header::ORIGIN, &self.origin)
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/x-www-form-urlencoded",
            );
        if let Some(cookie) = cookie {
            request = request.header(reqwest::header::COOKIE, cookie);
        }
        let at = Instant::now();
        let reply = request.body(body).send().await?;
        let status = reply.status().as_u16();
        let bytes = reply.bytes().await?;
        Ok(Reply {
            status,
            body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
            cookie: None,
            retry_after: None,
            seconds: at.elapsed().as_secs_f64(),
            sent: 0,
            received: bytes.len() as u64,
        })
    }

    /// A one-time sign-in code, from the server's own `invite` command: the admin route a deployment uses.
    async fn invite(&self, handle: &str) -> Result<String> {
        let binary = self.binary.clone();
        let db = self.db_url.clone();
        let handle = handle.to_owned();
        let named = handle.clone();
        let out = tokio::task::spawn_blocking(move || {
            std::process::Command::new(&binary)
                .args(["--database-url", &db, "invite", &handle])
                .output()
        })
        .await?
        .with_context(|| format!("cannot run {} invite", self.binary.display()))?;
        if !out.status.success() {
            anyhow::bail!(
                "invite {named}: {}",
                String::from_utf8_lossy(&out.stderr)
                    .trim()
                    .chars()
                    .take(200)
                    .collect::<String>()
            );
        }
        Ok(String::from_utf8(out.stdout)?.trim().to_owned())
    }

    /// A member and its paired devices, made the way the product makes them: an invite, a sign-in, a pairing
    /// code and a registration per device, then projects and a WakaTime key.
    async fn provision(&self, plan: &MemberPlan, devices: u64) -> Result<Member> {
        let home = client_address(plan.index);
        let code = self.invite(&plan.handle).await?;
        let login = self
            .post(
                "/api/v1/auth/login",
                None,
                None,
                &json!({ "code": code }),
                &home,
            )
            .await?;
        if login.status != 204 {
            anyhow::bail!("login: {} {}", login.status, login.body);
        }
        let cookie = login.cookie.context("the login route set no cookie")?;
        let me = self.get("/api/v1/me", Some(&cookie), None, &home).await?;
        let user: Uuid = me.body["id"].as_str().unwrap_or_default().parse()?;
        let mut member = Member {
            index: plan.index,
            user,
            cookie,
            projects: Vec::new(),
            project_names: (0..3)
                .map(|n| format!("load-project-{:05}-{n}", plan.index))
                .collect(),
            devices: Vec::new(),
            api_key: None,
            app_token: None,
        };
        for n in 0..devices {
            let address = client_address(plan.index * 64 + n);
            let pairing = self
                .post(
                    "/api/v1/devices/pairing-codes",
                    Some(&member.cookie),
                    None,
                    &json!({ "label": format!("Load device {n}") }),
                    &address,
                )
                .await?;
            if pairing.status != 201 {
                if n == 0 {
                    anyhow::bail!("pairing code: {} {}", pairing.status, pairing.body);
                }
                break;
            }
            let registered = self
                .post(
                    "/api/v1/devices/register",
                    None,
                    None,
                    &json!({ "code": pairing.body["code"], "platform": "linux" }),
                    &address,
                )
                .await?;
            if registered.status != 201 {
                if n == 0 {
                    anyhow::bail!("register: {} {}", registered.status, registered.body);
                }
                break;
            }
            member.devices.push(Device {
                id: registered.body["device_id"]
                    .as_str()
                    .unwrap_or_default()
                    .parse()?,
                user,
                token: registered.body["token"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                forwarded: address,
            });
        }
        if member.devices.is_empty() {
            anyhow::bail!("no device paired");
        }
        // Projects belong to the member, so one device makes them and every device of that member may use them.
        let head = &member.devices[0];
        for name in member.project_names.clone() {
            let made = self
                .post(
                    "/api/v1/projects",
                    None,
                    Some(&head.token),
                    &json!({ "name": name }),
                    &head.forwarded,
                )
                .await?;
            if made.status == 201 {
                member
                    .projects
                    .push(made.body["id"].as_str().unwrap_or_default().parse()?);
            }
        }
        let key = self
            .post(
                "/api/v1/devices/wakatime-keys",
                Some(&member.cookie),
                None,
                &json!({ "label": "Load editors" }),
                &head.forwarded,
            )
            .await?;
        member.api_key = (key.status == 201)
            .then(|| key.body["api_key"].as_str().unwrap_or_default().to_owned())
            .filter(|k| !k.is_empty());
        Ok(member)
    }

    async fn provision_all(self: &Arc<Self>, plans: &[MemberPlan]) -> Result<Vec<Member>> {
        let per_member = self
            .devices_per_member()
            .min(self.opts.max_devices_per_member);
        let gate = Arc::new(tokio::sync::Semaphore::new(4));
        let mut tasks = Vec::new();
        for plan in plans {
            let gate = gate.clone();
            let driver = self.clone();
            let plan = plan.clone();
            tasks.push(tokio::spawn(async move {
                let _permit = gate
                    .acquire_owned()
                    .await
                    .expect("the gate is never closed");
                driver.provision(&plan, per_member).await.ok()
            }));
        }
        let mut out = Vec::new();
        for task in tasks {
            if let Some(member) = task.await.unwrap_or(None) {
                out.push(member);
            }
        }
        if out.is_empty() {
            anyhow::bail!("no member could be provisioned through the real routes");
        }
        Ok(out)
    }

    /// Enough paired devices that the top peak factor is many streams, not one device past its own limit.
    fn devices_per_member(&self) -> u64 {
        let top = *model::PEAK_FACTORS.last().unwrap_or(&1) as f64;
        let streams = (self.plan.average.uploads_per_second * top * SLOT_SECONDS).ceil() as u64;
        streams.div_ceil(self.plan.members.max(1)).max(1)
    }

    /// Streams needed to hold a factor of the reference average at a real device cadence.
    fn streams_for(&self, factor: f64) -> u64 {
        (self.plan.average.uploads_per_second * factor * SLOT_SECONDS).ceil() as u64
    }

    /// The whole run.
    pub async fn run(self: &Arc<Self>, server: &Server) -> Result<Report> {
        let member_plans = model::members(&self.plan, self.opts.seed);
        let at = Instant::now();
        let mut members = self.provision_all(&member_plans).await?;
        let provision_seconds = at.elapsed().as_secs_f64();
        for member in members.iter_mut().take(4) {
            member.app_token = self.grant(member).await;
        }
        let devices: u64 = members.iter().map(|m| m.devices.len() as u64).sum();
        let devices_per_member = devices / members.len().max(1) as u64;
        eprintln!(
            "provisioned {} members, {} devices, in {provision_seconds:.1} s",
            members.len(),
            devices
        );

        let observe = server.observe().await?;
        let before = DatabaseCounters::read(&observe).await?;
        let sampler = Arc::new(Mutex::new(Some(Sampler::new(server.pid()))));
        let depths = Arc::new(Mutex::new(Vec::<i64>::new()));
        let sampler_task = {
            let sampler = sampler.clone();
            let depths = depths.clone();
            let db = observe.clone();
            tokio::spawn(async move {
                loop {
                    let depth = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM dirty_users")
                        .fetch_one(&db)
                        .await
                        .unwrap_or(-1);
                    // The guard has to be gone before the sleep, or the task is not `Send`.
                    {
                        let mut guard = sampler.lock().expect("the sampler lock");
                        let Some(sampler) = guard.as_mut() else { break };
                        if depth >= 0 {
                            depths.lock().expect("the depth list").push(depth);
                        }
                        sampler.tick(if depth < 0 { None } else { Some(depth) });
                    }
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
            })
        };

        let mut phases = Vec::new();
        let mut notes = Vec::new();
        let watches = Arc::new(Watches::default());
        let mut lag = Lag {
            ingest_to_ledger: Latency::default(),
            probes: 0,
            queued_clear: 0,
            timed_out: 0,
            debounce_seconds: 3.0,
            queue_depth_peak: 0,
            queue_depth_after_backfill: 0,
            queue_depth_last: 0,
            drain_seconds: 0.0,
            drain_complete: false,
        };
        let mut sse = Sse {
            opened: 0,
            events: 0,
            delay: Latency::default(),
            note: "no stream was opened".to_owned(),
        };

        let mut backfill = self.replay(&members, &observe).await?;
        lag.queue_depth_after_backfill = peak_depth(&depths);
        let drain_at = Instant::now();
        let drained = self.drain(&observe).await;
        lag.drain_seconds = drain_at.elapsed().as_secs_f64();
        lag.drain_complete = drained;
        if let Some(note) = backfill.note.as_mut() {
            note.push_str(&format!(
                "; the queue then took {:.0} s to empty, {}",
                lag.drain_seconds,
                if drained {
                    "and it did empty"
                } else {
                    "and it had not emptied when the wait ended"
                }
            ));
        }
        phases.push(backfill);

        let (steady, steady_lag, steady_sse, reads_during) = self
            .live(
                &members,
                &observe,
                &watches,
                1.0,
                self.opts.steady_seconds,
                true,
            )
            .await?;
        phases.push(steady);
        lag.ingest_to_ledger = steady_lag.0;
        lag.timed_out = steady_lag.1;
        lag.probes = steady_lag.2;
        lag.queued_clear = steady_lag.3;
        // A run with nothing watched keeps the placeholder note instead of an empty result.
        sse = if steady_sse.opened > 0 {
            steady_sse
        } else {
            sse
        };
        watches.close();
        for factor in model::PEAK_FACTORS.map(|f| f as f64) {
            let (peak, _, _, _) = self
                .live(
                    &members,
                    &observe,
                    &watches,
                    factor,
                    self.opts.peak_seconds,
                    false,
                )
                .await?;
            phases.push(peak);
            watches.close();
        }
        phases.push(self.ceiling(&members[0], &observe).await?);
        lag.queue_depth_peak = peak_depth(&depths);
        lag.queue_depth_last = last_depth(&depths);

        let compat = self.compat_probe(&members[0], &observe).await?;
        let targets = self.read_targets(&members);
        let reads_quiet = self.reads(&targets).await?;
        let idempotency = self.idempotency(&members[0]).await;
        let privacy = self.privacy(&observe, &members[0]).await?;
        let webhooks = self.webhooks(&members[0], &observe).await?;
        let counters = DatabaseCounters::read(&observe).await?.since(&before);
        let cache_hit_ratio = counters.cache_hit_ratio();
        let explains = measure::plans(&observe, members[0].user).await;
        let db = server.stats().await?;
        let backup =
            measure::backup_size(&self.db_url, self.opts.dump_command.as_deref(), &dump_dir())
                .await;

        let resources = {
            let sampler = {
                let mut guard = sampler.lock().expect("the sampler lock");
                guard.take()
            };
            let _ = sampler_task.await;
            match sampler {
                Some(sampler) => sampler.finish(),
                None => measure::Resources::default(),
            }
        };

        notes.push(format!(
            "population: the reference month is {} members; this run provisioned {}, so {} reference members are \
             represented by each one. Rates are as measured; every total is scaled."
                ,
            model::REFERENCE_MEMBERS,
            members.len(),
            self.plan.population_shortfall as i64
        ));
        if members.len() as u64 != self.plan.members {
            notes.push(format!(
                "{} of {} members provisioned; the rest could not sign in or pair",
                members.len(),
                self.plan.members
            ));
        }
        if devices_per_member < self.devices_per_member() {
            notes.push(format!(
                "{} devices per member instead of the {} a 30x peak needs: the 30x phase below is short of its \
                 target rate and the shortfall is extrapolated, not measured",
                devices_per_member,
                self.devices_per_member()
            ));
        }
        if self.opts.backfill_days < REPLAY_DAYS {
            notes.push(format!(
                "the replay covers {} of the reference month's {} days, so lifetime ledger size and the storage \
                 totals are lower than the model's and are labelled extrapolated in the summary"
                    ,
                self.opts.backfill_days,
                REPLAY_DAYS + 1
            ));
        }
        notes.push(
            "prices: the run itself prices nothing. prices.example.toml carries one cited basket (Hetzner Cloud EU \
             shared plans plus Object Storage, pages read 2026-12-06, VAT excluded, converted at the ECB reference \
             rate of 2026-12-04), which is the cheapest shape that could host this, not a quote for the deployment \
             Tandem would really run"
                .to_owned(),
        );
        notes.push(
            "invoices: this repository has none, so the cost claim is unverified: no invoice"
                .to_owned(),
        );
        notes.push(
            "real members: every request here is generated. The peak phases use 20x and 33x of the reference \
             average, which are section 18.1's stated peak and the factor that reaches section 18.3's 500 uploads a \
             second at reference scale, but a run at a fraction of scale sends a fraction of that rate, so no \
             factor in a report is observed traffic"
                .to_owned(),
        );
        notes.push(
            "hosting: measured on one machine with the server and PostgreSQL on it, which is not any provider's \
             shape; per-vCPU, per-GiB and per-request prices are all outside this run"
                .to_owned(),
        );
        notes.push(
            "SSE fan-out: each watched member holds one stream, so the run measures a few streams rather than \
             section 18.1's 1k and 3k connections or the reconnect storm it asks for"
                .to_owned(),
        );
        notes.push(
            "sustained rate: the ceiling phase pushes one device as fast as the limiter allows, which measures the \
             refusal path rather than whether a deployment holds section 18.3's 500 uploads a second for an hour"
                .to_owned(),
        );
        notes.push(
            "hosted deployment: no provider, region, instance class, redundancy, IOPS class, tax or invoice is \
             modelled here, so section 18.3's service objectives and Addendum 11's budget are untested as written"
                .to_owned(),
        );

        Ok(Report {
            started_at: chrono::Utc::now().to_rfc3339(),
            options: self.opts.clone(),
            plan: self.plan.clone(),
            host: measure::host(),
            server_version: measure::server_version(&self.binary),
            database: server.database.clone(),
            members: members.len() as u64,
            devices,
            devices_per_member,
            provision_seconds,
            seconds: self.started.elapsed().as_secs_f64(),
            phases,
            reads_during_load: reads_during,
            reads_quiet,
            lag,
            sse,
            webhooks,
            privacy,
            idempotency,
            compat,
            counters,
            cache_hit_ratio,
            resources,
            db,
            explains,
            backup,
            not_measured: notes,
        })
    }

    /// The backfill: each member replays its own days, dense-packed to the recorder's caps, paced below the
    /// per-credential limit so a catch-up stays a catch-up.
    async fn replay(self: &Arc<Self>, members: &[Member], observe: &PgPool) -> Result<Phase> {
        let days = self.opts.backfill_days.max(1).min(REPLAY_DAYS);
        let member_plans = model::members(&self.plan, self.opts.seed);
        let interval = Duration::from_secs_f64(
            members.len() as f64 / self.opts.backfill_requests_per_second.max(1.0),
        );
        let tally = Arc::new(Mutex::new(Tally::default()));
        let idle = Samples::default();
        let started = Instant::now();
        let mut tasks = Vec::new();
        for (position, member) in members.iter().enumerate() {
            let plan = member_plans[position % member_plans.len()].clone();
            let tally = tally.clone();
            let idle = idle.clone();
            let driver = self.clone();
            let device = match member.devices.first() {
                Some(device) => Device {
                    id: device.id,
                    user: device.user,
                    token: device.token.clone(),
                    forwarded: device.forwarded.clone(),
                },
                None => continue,
            };
            let projects = member.projects.clone();
            let observe = observe.clone();
            let seed = self.opts.seed ^ (member.index << 21) ^ 0xba5e;
            tasks.push(tokio::spawn(async move {
                let mut generator = Generator::new(seed, device.id, projects);
                let now = chrono::Utc::now().timestamp_millis();
                for day in (REPLAY_DAYS - days)..REPLAY_DAYS {
                    let minutes = plan.day_minutes[day as usize];
                    if minutes == 0 {
                        continue;
                    }
                    // History that ends at least a day before now, so nothing here is from the future.
                    let start = now - (REPLAY_DAYS - day) * 86_400_000 - 60_000;
                    let events = generator.session(start, minutes, &plan.day_events[day as usize]);
                    for batch in batches(&events, true) {
                        driver
                            .ingest(&device, &batch, &tally, None, &observe, &idle)
                            .await;
                        tokio::time::sleep(interval).await;
                        if driver.expired() {
                            return;
                        }
                    }
                }
            }));
        }
        for task in tasks {
            let _ = task.await;
        }
        let seconds = started.elapsed().as_secs_f64();
        // What the replay really covered, so a reader can see the fraction of the month the size figures are for.
        let planned_minutes: u64 = member_plans.iter().map(|plan| plan.minutes).sum();
        let replayed_minutes: u64 = member_plans
            .iter()
            .flat_map(|plan| plan.day_minutes.iter().rev().take(days as usize))
            .sum();
        let tally = tally.lock().expect("the replay tally");
        let mut out = phase_of(
            &format!("backfill {days} days"),
            &tally,
            seconds,
            members.len() as u64,
            Some(format!(
                "batches of up to {} events, the recorder's packed shape, paced at {:.0} requests a second in \
                 total; these members replay {:.1} of their {:.1} planned tracked hours, the {} newest days of the \
                 model's {}",
                model::MAX_BATCH_EVENTS,
                self.opts.backfill_requests_per_second,
                replayed_minutes as f64 / 60.0,
                planned_minutes as f64 / 60.0,
                days,
                REPLAY_DAYS + 1
            )),
        );
        out.target_uploads_per_second = self.opts.backfill_requests_per_second;
        out.target_events_per_second = self.plan.average.events_per_second;
        out.rate_attainment = attainment(
            out.achieved_uploads_per_second,
            out.target_uploads_per_second,
        );
        Ok(out)
    }

    /// A live phase: `streams_for(factor)` device streams, each uploading one slot every `UPLOAD_EVERY_MS`,
    /// staggered so the aggregate is level. `watched` adds the lag, SSE and read probes.
    async fn live(
        self: &Arc<Self>,
        members: &[Member],
        observe: &PgPool,
        watches: &Arc<Watches>,
        factor: f64,
        seconds: f64,
        watched: bool,
    ) -> Result<(
        Phase,
        (Latency, u64, u64, u64),
        Sse,
        BTreeMap<String, Reads>,
    )> {
        let want = self.streams_for(factor);
        let have: u64 = members.iter().map(|m| m.devices.len() as u64).sum();
        let count = want.min(have).max(1);
        let tally = Arc::new(Mutex::new(Tally::default()));
        let compat_tally = Arc::new(Mutex::new(Tally::default()));
        let samples = Samples::default();
        if watched {
            self.open_streams(members, watches).await;
        }
        let started = Instant::now();
        let reads = if watched {
            let targets = self.read_targets(members);
            let driver = self.clone();
            Some(tokio::spawn(
                async move { driver.reads(&targets).await.ok() },
            ))
        } else {
            None
        };
        let mut tasks = Vec::new();
        // Device first, then member, so streams spread over the population instead of piling onto member 0.
        for position in 0..count {
            let member_at = (position % members.len() as u64) as usize;
            let device_at = (position / members.len().max(1) as u64) as usize;
            let (Some(member), Some(device)) = (
                members.get(member_at),
                members
                    .get(member_at)
                    .and_then(|m| m.devices.get(device_at)),
            ) else {
                continue;
            };
            let tally = tally.clone();
            let compat_tally = compat_tally.clone();
            let samples = samples.clone();
            let observe = observe.clone();
            let driver = self.clone();
            let watches = watches.clone();
            let projects = member.projects.clone();
            let device = Device {
                id: device.id,
                user: device.user,
                token: device.token.clone(),
                forwarded: device.forwarded.clone(),
            };
            let name = member.project_name().to_owned();
            let waka_key = member.api_key.clone();
            let seed = self.opts.seed ^ (device.id.as_u128() as u64);
            let variant = self.opts.variant;
            let use_compat = watched
                && self.opts.compat_share > 0
                && (position % self.opts.compat_share.max(1)) == 0;
            tasks.push(tokio::spawn(async move {
                let mut feed = LiveFeed::new(Generator::new(seed, device.id, projects), variant);
                // Stagger the first upload across one slot so the aggregate rate is level, not a metronome.
                let offset = (position as f64 / count as f64) * SLOT_SECONDS;
                let mut next = tokio::time::Instant::now() + Duration::from_secs_f64(offset);
                let until = Duration::from_secs_f64(seconds);
                loop {
                    if started.elapsed() >= until || driver.expired() {
                        break;
                    }
                    // The slot ends 200 ms ago: an event may not be dated in the future.
                    let mut slot =
                        feed.slot(chrono::Utc::now().timestamp_millis() - 200, SLOT_SECONDS);
                    if use_compat {
                        let beats: Vec<Value> = slot
                            .iter()
                            .filter(|e| e["event_type"] == "editor.heartbeat")
                            .map(|e| {
                                feed.generator_mut().wakatime_heartbeat(
                                    e["occurred_at_ms"].as_i64().unwrap_or_default(),
                                    &name,
                                    None,
                                )
                            })
                            .collect();
                        slot.retain(|e| e["event_type"] != "editor.heartbeat");
                        if !beats.is_empty() {
                            if let Some(key) = &waka_key {
                                driver
                                    .compat_send(key, &device.forwarded, &beats, &compat_tally)
                                    .await;
                            }
                        }
                    }
                    if !slot.is_empty() {
                        let watch = if watched {
                            watches.get(device.user)
                        } else {
                            None
                        };
                        driver
                            .ingest(&device, &slot, &tally, watch.as_ref(), &observe, &samples)
                            .await;
                    }
                    next += Duration::from_secs_f64(SLOT_SECONDS);
                    tokio::time::sleep_until(next).await;
                }
            }));
        }
        for task in tasks {
            let _ = task.await;
        }
        let measured = started.elapsed().as_secs_f64();
        let reads_during = match reads {
            Some(task) => task.await.ok().flatten().unwrap_or_default(),
            None => BTreeMap::new(),
        };
        let mut phase = {
            let tally = tally.lock().expect("the live tally");
            phase_of(
                &format!("steady {factor:.0}x"),
                &tally,
                measured,
                count,
                None,
            )
        };
        phase.name = if (factor - 1.0).abs() < 0.01 {
            "steady 1x".to_owned()
        } else {
            format!("peak {factor:.0}x")
        };
        phase.target_uploads_per_second = self.plan.average.uploads_per_second * factor;
        phase.target_events_per_second = self.plan.average.events_per_second * factor;
        phase.rate_attainment = attainment(
            phase.achieved_uploads_per_second,
            phase.target_uploads_per_second,
        );
        {
            let compat = compat_tally.lock().expect("the compat tally");
            phase.requests += compat.requests;
            phase.bytes_received += compat.bytes_received;
            phase.ingest.merge(&Latency::of(compat.ms.clone()));
        }
        // The probes outlive the last upload by design, so the phase waits for them: reading the lists early is
        // how a lag that was still being measured came to be reported as one that never happened.
        let probes: Vec<tokio::task::JoinHandle<()>> =
            std::mem::take(&mut *samples.probes.lock().expect("the probe list"));
        let grace = Duration::from_secs_f64(self.opts.lag_timeout_seconds) + Duration::from_secs(5);
        let waited = tokio::time::timeout(grace, async {
            for probe in probes {
                let _ = probe.await;
            }
        })
        .await;
        let lats = std::mem::take(&mut *samples.lags.lock().expect("the lag list"));
        let delays = std::mem::take(&mut *samples.delays.lock().expect("the delay list"));
        let timed_out = samples.timed_out.load(Ordering::Relaxed);
        let opened = watches.len() as u64;
        let mut events = 0u64;
        for user in watches.users() {
            if let Some(watch) = watches.get(user) {
                events += watch.events.load(Ordering::Relaxed);
            }
        }
        phase.note = Some(format!(
            "{count} streams, each uploading one {} ms slot of its own events; {} of them sent their heartbeats \
             through the WakaTime endpoint instead",
            UPLOAD_EVERY_MS,
            if watched && self.opts.compat_share > 0 {
                count.div_ceil(self.opts.compat_share.max(1))
            } else {
                0
            },
        ));
        if waited.is_err() {
            if let Some(note) = phase.note.as_mut() {
                note.push_str(&format!(
                    "; the lag probes had not all returned within the {:.0} s grace",
                    grace.as_secs_f64()
                ));
            }
        }
        if count < want {
            if let Some(note) = phase.note.as_mut() {
                note.push_str(&format!(
                    "; {want} streams would hold the {factor:.0}x target, this run has {have} devices, so the \
                     achieved rate is {}x of the reference average and the rest of the target is extrapolated",
                    (phase.achieved_uploads_per_second / self.plan.average.uploads_per_second.max(0.0001)) as i64
                ));
            }
        }
        let sse = Sse {
            opened,
            events,
            delay: Latency::of(delays.clone()),
            note: if opened == 0 {
                "no stream was opened for this phase".to_owned()
            } else if delays.is_empty() {
                format!(
                    "{events} invalidations arrived on {opened} streams but none fell after an upload this probe \
                     watched, so no delay is measured: delay is from the accepted upload to the next invalidation \
                     on that member's own stream"
                )
            } else {
                "delay is from the upload that was accepted to the next invalidation on that member's own stream; \
                 a member's queue is shared, so an event may answer an earlier upload"
                    .to_owned()
            },
        };
        let probes = samples.watched_uploads.load(Ordering::Relaxed);
        let stayed = samples.stayed_queued_clear.load(Ordering::Relaxed);
        Ok((
            phase,
            (Latency::of(lats), timed_out, probes, stayed),
            sse,
            reads_during,
        ))
    }

    /// Open one SSE connection per watched member, on that member's cookie and address.
    async fn open_streams(self: &Arc<Self>, members: &[Member], watches: &Arc<Watches>) {
        for member in members.iter().take(self.opts.watch_streams) {
            let host = self.host.clone();
            let cookie = member.cookie.clone();
            let address = member.devices[0].forwarded.clone();
            let arrivals = Arc::new(Mutex::new(VecDeque::new()));
            let events = Arc::new(AtomicU64::new(0));
            let task = Arc::new(tokio::spawn({
                let arrivals = arrivals.clone();
                let events = events.clone();
                async move { sse_reader(host, cookie, address, arrivals, events).await }
            }));
            watches.add(
                member.user,
                Watch {
                    task,
                    arrivals,
                    events,
                    upload: Arc::new(Mutex::new(None)),
                },
            );
        }
    }

    /// One batch, timed, into the tally. A watched device also gets a lag and SSE measurement, taken off the
    /// stream's own clock so the upload cadence is not disturbed.
    async fn ingest(
        &self,
        device: &Device,
        events: &[Value],
        tally: &Arc<Mutex<Tally>>,
        watch: Option<&Watch>,
        observe: &PgPool,
        samples: &Samples,
    ) {
        let reply = self
            .post(
                "/api/v1/events/batch",
                None,
                Some(&device.token),
                &json!({ "events": events }),
                &device.forwarded,
            )
            .await;
        let reply = match reply {
            Ok(reply) => reply,
            Err(e) => {
                tally.lock().expect("the tally").failed(&e);
                return;
            }
        };
        let taken = reply.status == 202 && count_of(&reply.body, "accepted") > 0;
        tally
            .lock()
            .expect("the tally")
            .record(&reply, events.len());
        let Some(watch) = watch else { return };
        if !taken {
            return;
        }
        // The clock starts when the server took the batch, not when the request left.
        let landed = Instant::now();
        *watch.upload.lock().expect("the upload stamp") = Some(landed);
        let watch = watch.clone();
        let user = device.user;
        let observe = observe.clone();
        let samples = samples.clone();
        let timeout = Duration::from_secs_f64(self.opts.lag_timeout_seconds);
        samples.watched_uploads.fetch_add(1, Ordering::Relaxed);
        let task = tokio::spawn(async move {
            let started = Instant::now();
            // Two signs that the ledger is fresh: its revision moved, or the member left the reconcile queue.
            // The server publishes a new revision only when the recomputed ledger differs (reconcile.rs, "stores a
            // ledger as a new revision only when its result changed"), so an upload that changed nothing leaves the
            // revision where it was, and only the queue says the work was done.
            let (revision, queued) = ledger_state(&observe, user).await;
            let mut lag = None;
            let mut moved = false;
            while started.elapsed() < timeout {
                tokio::time::sleep(Duration::from_millis(100)).await;
                let (now_revision, now_queued) = ledger_state(&observe, user).await;
                if now_revision > revision {
                    lag = Some(started.elapsed().as_secs_f64() * 1000.0);
                    moved = true;
                    break;
                }
                if queued.is_some() && now_queued.is_none() {
                    lag = Some(started.elapsed().as_secs_f64() * 1000.0);
                    break;
                }
            }
            match lag {
                Some(lag) => {
                    samples.lags.lock().expect("the lag list").push(lag);
                    if !moved {
                        samples.stayed_queued_clear.fetch_add(1, Ordering::Relaxed);
                    }
                }
                None => {
                    samples.timed_out.fetch_add(1, Ordering::Relaxed);
                }
            }
            // The server debounces a dirty member for 3 s, so a shorter window would report "not measured" for
            // every upload. The lag sample above uses the same timeout.
            if let Some(delay) = watched_delay(&watch, landed, timeout).await {
                samples.delays.lock().expect("the delay list").push(delay);
            }
        });
        samples.probes.lock().expect("the probe list").push(task);
    }

    /// Heartbeats as a WakaTime plugin sends them: the compat endpoint, bulk, with the plugin's user agent.
    async fn compat_send(
        &self,
        key: &str,
        forwarded: &str,
        beats: &[Value],
        tally: &Arc<Mutex<Tally>>,
    ) {
        let reply = self
            .compat_request(
                "/api/compat/wakatime/v1/users/current/heartbeats.bulk",
                key,
                forwarded,
                &Value::Array(beats.to_vec()),
            )
            .await;
        match reply {
            Ok(reply) => {
                let mut guard = tally.lock().expect("the tally");
                guard.record(&reply, beats.len());
            }
            Err(e) => tally.lock().expect("the tally").failed(&e),
        }
    }

    /// Wait for the reconcile queue to empty, which is how long the replay really cost.
    async fn drain(&self, observe: &PgPool) -> bool {
        let until = Instant::now() + Duration::from_secs_f64(self.opts.drain_seconds);
        while Instant::now() < until {
            let depth = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM dirty_users")
                .fetch_one(observe)
                .await
                .unwrap_or(-1);
            if depth <= 0 {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        false
    }

    /// Past the limits on purpose, with one device, to find where refusals start and what they say.
    async fn ceiling(self: &Arc<Self>, member: &Member, observe: &PgPool) -> Result<Phase> {
        let device = &member.devices[0];
        let mut feed = LiveFeed::new(
            Generator::new(
                self.opts.seed ^ 0x0c_e11,
                device.id,
                member.projects.clone(),
            ),
            self.opts.variant,
        );
        let tally = Arc::new(Mutex::new(Tally::default()));
        let started = Instant::now();
        let mut retry_after = Vec::new();
        while started.elapsed() < Duration::from_secs_f64(self.opts.ceiling_seconds)
            && !self.expired()
        {
            // One slot at a time, sent back to back: this is an offline device catching up as fast as it may.
            let slot = feed.slot(
                chrono::Utc::now().timestamp_millis() - 200,
                SLOT_SECONDS * 6.0,
            );
            if slot.is_empty() {
                continue;
            }
            let reply = self
                .post(
                    "/api/v1/events/batch",
                    None,
                    Some(&device.token),
                    &json!({ "events": slot }),
                    &device.forwarded,
                )
                .await;
            match reply {
                Ok(reply) => {
                    if reply.status == 429 {
                        // The server sends `Retry-After` as a header, so the body has no such field.
                        retry_after.push(reply.retry_after.unwrap_or(0));
                    }
                    tally.lock().expect("the tally").record(&reply, slot.len());
                }
                Err(e) => tally.lock().expect("the tally").failed(&e),
            }
        }
        let seconds = started.elapsed().as_secs_f64();
        let tally = tally.lock().expect("the ceiling tally");
        let mut out = phase_of(
            "one device, unpaced",
            &tally,
            seconds,
            1,
            Some(format!(
                "{} requests in {seconds:.1} s on one device token: the credential limit is 2 a second with a \
                 burst of 120 and the per-address client limit is 20 a second with a burst of 100 \
                 (crates/server/src/limits.rs); {} were refused, and Retry-After said {}",
                tally.requests,
                tally.throttled,
                histogram(&retry_after)
                    .iter()
                    .map(|(seconds, count)| format!("{seconds} s x {count}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
        );
        out.target_uploads_per_second = self.plan.average.uploads_per_second * 30.0;
        out.rate_attainment = attainment(
            out.achieved_uploads_per_second,
            out.target_uploads_per_second,
        );
        let _ = observe;
        Ok(out)
    }

    /// A dashboard or SDK read, with the route named in the key so the report can show it per path.
    fn read_targets(&self, members: &[Member]) -> Vec<ReadTarget> {
        let now = chrono::Utc::now();
        // The server parses these as RFC 3339, and a `+00:00` offset written raw into a query string arrives as a
        // space, so the `Z` form is the one that works.
        let iso =
            |t: chrono::DateTime<chrono::Utc>| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let from = iso(now - chrono::Duration::days(6));
        let to = iso(now + chrono::Duration::hours(1));
        let edges: String = (0..7)
            .map(|d| (now - chrono::Duration::days(d)).timestamp_millis())
            .rev()
            .map(|ms| ms.to_string())
            .collect::<Vec<_>>()
            .join(",");
        // `/api/v1/timeline` takes one day, which is its start and its end: 7 edges would be six days and a 400.
        let day = format!(
            "{},{}",
            (now - chrono::Duration::days(1)).timestamp_millis(),
            now.timestamp_millis()
        );
        let mut out = Vec::new();
        for member in members.iter().take(self.opts.readers.max(1)) {
            let Some(device) = member.devices.first() else {
                continue;
            };
            let dashboard = [
                (
                    "GET /api/v1/time",
                    format!("/api/v1/time?from={from}&to={to}"),
                ),
                (
                    "GET /api/v1/days",
                    format!("/api/v1/days?from={from}&to={to}"),
                ),
                (
                    "GET /api/v1/breakdown",
                    format!("/api/v1/breakdown?from={from}&to={to}"),
                ),
                (
                    "GET /api/v1/overview",
                    format!("/api/v1/overview?edges={edges}"),
                ),
                (
                    "GET /api/v1/timeline",
                    format!("/api/v1/timeline?edges={day}"),
                ),
            ];
            for (label, path) in dashboard {
                out.push(ReadTarget {
                    label: label.to_owned(),
                    path,
                    cookie: Some(member.cookie.clone()),
                    bearer: None,
                    forwarded: device.forwarded.clone(),
                });
            }
            if let Some(token) = member.app_token.clone() {
                let Some(project) = member.projects.first() else {
                    continue;
                };
                for (label, path) in [
                    (
                        "SDK GET /api/v1/projects/{id}/time",
                        format!("/api/v1/projects/{project}/time?from={from}&to={to}"),
                    ),
                    (
                        "SDK GET /api/v1/projects/{id}/days",
                        format!("/api/v1/projects/{project}/days?from={from}&to={to}"),
                    ),
                    (
                        "SDK GET /api/v1/projects/{id}/analytics",
                        format!("/api/v1/projects/{project}/analytics?from={from}&to={to}"),
                    ),
                    (
                        "SDK GET /api/v1/projects/{id}/evidence",
                        format!("/api/v1/projects/{project}/evidence?from={from}&to={to}"),
                    ),
                ] {
                    out.push(ReadTarget {
                        label: label.to_owned(),
                        path,
                        cookie: None,
                        bearer: Some(token.clone()),
                        forwarded: device.forwarded.clone(),
                    });
                }
            }
        }
        out
    }

    async fn reads(self: &Arc<Self>, targets: &[ReadTarget]) -> Result<BTreeMap<String, Reads>> {
        // Each route gets `readers` concurrent clients, each making `reads_each` calls.
        let mut grouped: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (index, target) in targets.iter().enumerate() {
            grouped.entry(target.label.clone()).or_default().push(index);
        }
        let mut out = BTreeMap::new();
        for (label, indexes) in grouped {
            let mut tasks = Vec::new();
            for slot in 0..self.opts.readers {
                let Some(index) = indexes.get(slot % indexes.len()) else {
                    continue;
                };
                let target = targets[*index].clone();
                let driver = self.clone();
                tasks.push(tokio::spawn(async move {
                    let mut samples = Vec::new();
                    let mut bytes = 0u64;
                    let mut errors = 0u64;
                    let mut checked = 0u64;
                    let mut requests = 0u64;
                    let mut statuses: BTreeMap<u16, u64> = BTreeMap::new();
                    for _ in 0..driver.opts.reads_each {
                        requests += 1;
                        match driver
                            .get(
                                &target.path,
                                target.cookie.as_deref(),
                                target.bearer.as_deref(),
                                &target.forwarded,
                            )
                            .await
                        {
                            Ok(reply)
                                if (200..300).contains(&reply.status)
                                    && (reply.body.is_object() || reply.body.is_array()) =>
                            {
                                *statuses.entry(reply.status).or_default() += 1;
                                samples.push(reply.seconds * 1000.0);
                                bytes += reply.received;
                                checked += 1;
                            }
                            Ok(reply) => {
                                *statuses.entry(reply.status).or_default() += 1;
                                errors += 1;
                            }
                            Err(_) => {
                                *statuses.entry(0).or_default() += 1;
                                errors += 1;
                            }
                        }
                        // A dashboard refetches on a timer, and the server caps one address at 20 requests a
                        // second, so this stays well under it: a read measured through a 429 is not a read.
                        tokio::time::sleep(Duration::from_millis(READ_PAUSE_MS)).await;
                    }
                    (samples, bytes, errors, checked, requests, statuses)
                }));
            }
            let mut all = Vec::new();
            let mut bytes = 0u64;
            let mut errors = 0u64;
            let mut checked = 0u64;
            let mut requests = 0u64;
            let mut statuses: BTreeMap<u16, u64> = BTreeMap::new();
            for task in tasks {
                let (samples, b, e, c, r, s) = task.await?;
                all.extend(samples);
                bytes += b;
                errors += e;
                checked += c;
                requests += r;
                for (code, count) in s {
                    *statuses.entry(code).or_default() += count;
                }
            }
            let latency = Latency::of(all);
            let meets_target = (requests > 0).then(|| {
                errors == 0
                    && checked == requests
                    && latency
                        .p95_ms
                        .is_some_and(|p95| p95 <= model::READ_P95_TARGET_MS)
            });
            out.insert(
                label,
                Reads {
                    requests,
                    errors,
                    statuses,
                    bytes_received: bytes,
                    checked,
                    latency,
                    target_ms: model::READ_P95_TARGET_MS,
                    meets_target,
                },
            );
        }
        Ok(out)
    }

    /// An app, a consent and a token, so the SDK's reads are a real grant rather than a session cookie.
    async fn grant(&self, member: &Member) -> Option<String> {
        let redirect = "https://loadtest.invalid/callback";
        let address = member.devices.first()?.forwarded.clone();
        let created = self
            .post(
                "/api/v1/apps",
                Some(&member.cookie),
                None,
                &json!({ "name": "Load SDK", "redirect_uris": [redirect] }),
                &address,
            )
            .await
            .ok()?;
        if created.status != 201 {
            return None;
        }
        self.consent(
            member,
            created.body["client_id"].as_str()?,
            redirect,
            &address,
            &member.projects,
            "time:read projects:read analytics:read evidence:read",
        )
        .await
        .map(|(_, token)| token)
    }

    /// The PKCE dance: authorize, consent, exchange. Returns the client id and the access token.
    async fn consent(
        &self,
        member: &Member,
        client: &str,
        redirect: &str,
        address: &str,
        projects: &[Uuid],
        scope: &str,
    ) -> Option<(String, String)> {
        let verifier = "v".repeat(64);
        let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(Sha256::digest(verifier.as_bytes()));
        let query = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs([
                ("client_id", client),
                ("redirect_uri", redirect),
                ("scope", scope),
                ("state", "load"),
                ("code_challenge", challenge.as_str()),
                ("code_challenge_method", "S256"),
            ])
            .finish();
        let consent = self
            .get(
                &format!("/api/v1/oauth/authorize?{query}"),
                Some(&member.cookie),
                None,
                address,
            )
            .await
            .ok()?;
        if consent.status != 200 {
            return None;
        }
        let decided = self
            .post(
                "/api/v1/oauth/authorize",
                Some(&member.cookie),
                None,
                &json!({
                    "client_id": client, "redirect_uri": redirect, "scope": scope, "state": "load",
                    "code_challenge": challenge, "code_challenge_method": "S256", "approve": true,
                    "project_ids": projects,
                }),
                address,
            )
            .await
            .ok()?;
        if decided.status != 200 {
            return None;
        }
        let code = url::Url::parse(decided.body["redirect"].as_str()?)
            .ok()?
            .query_pairs()
            .find(|(k, _)| k == "code")
            .map(|(_, v)| v.into_owned())?;
        let token = self
            .form(
                "/api/v1/oauth/token",
                &[
                    ("grant_type", "authorization_code".to_owned()),
                    ("client_id", client.to_owned()),
                    ("code", code),
                    ("redirect_uri", redirect.to_owned()),
                    ("code_verifier", verifier),
                ],
                None,
            )
            .await
            .ok()?;
        if token.status != 200 {
            return None;
        }
        Some((
            client.to_owned(),
            token.body["access_token"].as_str()?.to_owned(),
        ))
    }

    /// Idempotency, retries and the caps around a batch, in one small burst on one device.
    async fn idempotency(self: &Arc<Self>, member: &Member) -> Idempotency {
        let device = &member.devices[0];
        let mut feed = LiveFeed::new(
            Generator::new(self.opts.seed ^ 0x1de0, device.id, member.projects.clone()),
            self.opts.variant,
        );
        let now = chrono::Utc::now().timestamp_millis();
        // One slot's worth, cut down to what a single request may carry: at 4x a slot is bigger than
        // the server's batch cap, and a cap refusal would hide the duplicate and conflict answers.
        let mut batch = feed.slot(now - 1_000, SLOT_SECONDS * 60.0);
        batch.truncate(model::MAX_BATCH_EVENTS);
        let token = device.token.clone();
        let address = device.forwarded.clone();
        let send = move |body: Value| {
            let this = self.clone();
            let token = token.clone();
            let address = address.clone();
            async move {
                this.post("/api/v1/events/batch", None, Some(&token), &body, &address)
                    .await
            }
        };
        let mut out = Idempotency {
            resent: batch.len() as u64,
            seen_duplicate: 0,
            resent_changed: 0,
            seen_conflict: 0,
            seen_rejected: 0,
            refusals: Vec::new(),
            notes: Vec::new(),
        };
        let first = match send(json!({ "events": batch })).await {
            Ok(reply) => reply,
            Err(e) => {
                out.notes
                    .push(format!("the first batch never arrived: {e}"));
                return out;
            }
        };
        out.notes
            .push(format!("{} events sent: {}", batch.len(), first.status));
        // The same request again, as a device does when its answer is lost: nothing may be counted twice.
        if let Ok(reply) = send(json!({ "events": batch })).await {
            out.seen_duplicate = count_of(&reply.body, "duplicate");
            out.notes.push(format!(
                "an identical resend: {} {} of {} were duplicates",
                out.seen_duplicate,
                reply.status,
                batch.len()
            ));
        }
        // The same event ids with different bodies: the stored events stay, and the server says so for each one.
        let mut changed = batch.clone();
        let mut mutated = 0u64;
        for event in &mut changed {
            let at = event["occurred_at_ms"].as_i64().unwrap_or(now);
            event["occurred_at_ms"] = json!(at - 1);
            mutated += 1;
        }
        if let Ok(reply) = send(json!({ "events": changed })).await {
            out.seen_conflict = count_of(&reply.body, "conflict");
            out.resent_changed = mutated;
            out.notes.push(format!(
                "the same {} event ids, each one millisecond later: {} {} were conflicts",
                mutated, out.seen_conflict, reply.status
            ));
        }
        // Outside the window on both sides, in one batch.
        let mut stale: Vec<Value> = feed
            .slot(now - 2_000, SLOT_SECONDS * 60.0)
            .into_iter()
            .take(2)
            .collect();
        if let Some(event) = stale.first_mut() {
            event["occurred_at_ms"] = json!(now - 45 * 86_400_000);
        }
        if stale.len() > 1 {
            let at = stale[1]["occurred_at_ms"].as_i64().unwrap_or(now);
            stale[1]["occurred_at_ms"] = json!(at + 3_600_000);
        }
        if let Ok(reply) = send(json!({ "events": stale })).await {
            out.seen_rejected = count_of(&reply.body, "rejected");
            out.notes.push(format!(
                "an event 45 days old and one an hour ahead: {} {} of {} refused",
                out.seen_rejected,
                reply.status,
                stale.len()
            ));
        }
        // More than a batch's worth, then a body over the limit: both refused before anything is stored.
        let many: Vec<Value> = feed.slot(now - 3_000, SLOT_SECONDS * 150.0);
        let many = &many[..many.len().min(model::MAX_BATCH_EVENTS + 1)];
        if many.len() > model::MAX_BATCH_EVENTS {
            if let Ok(reply) = send(json!({ "events": many })).await {
                out.refusals.push(reply.status);
                out.notes.push(format!(
                    "a batch of {} events: {}",
                    many.len(),
                    reply.status
                ));
            }
        } else {
            out.notes.push(format!(
                "a {} event batch could not be built at this variant, so the count limit was not exercised",
                model::MAX_BATCH_EVENTS + 1
            ));
        }
        let mut padded = json!({ "events": &many[..many.len().min(2)] });
        padded["pad"] = json!("x".repeat(1024 * 1024));
        if let Ok(reply) = self
            .post(
                "/api/v1/events/batch",
                None,
                Some(&device.token),
                &padded,
                &device.forwarded,
            )
            .await
        {
            out.refusals.push(reply.status);
            out.notes
                .push(format!("a body over 1 MiB: {}", reply.status));
        }
        out.notes.push(
            "backoff between retries was not simulated: this drives the server's limits, and the recorder's own \
             retry schedule lives in crates/daemon"
                .to_owned(),
        );
        out
    }

    /// The least validated ingress gets the most sensitive probe: a path, a branch and a prompt-shaped string.
    async fn privacy(&self, observe: &PgPool, member: &Member) -> Result<Privacy> {
        let device = &member.devices[0];
        let before: i64 = sqlx::query_scalar("SELECT count(*) FROM events WHERE user_id = $1")
            .bind(member.user)
            .fetch_one(observe)
            .await?;
        let now = chrono::Utc::now().timestamp_millis();
        let beat = json!([{
            "time": (now - 60_000) as f64 / 1000.0,
            "entity": format!("/home/ana/Very Private/{PROBE_PATH}"),
            "type": "file",
            "project": PROBE_PROJECT,
            "language": "Rust",
            "is_write": true,
            "lineno": 12,
            "category": "coding",
        }]);
        let mut derived = None;
        let mut compat_status = None;
        if let Some(key) = member.api_key.as_deref() {
            if let Ok(reply) = self
                .compat_request(
                    "/api/compat/wakatime/v1/users/current/heartbeats.bulk",
                    key,
                    &device.forwarded,
                    &beat,
                )
                .await
            {
                compat_status = Some(reply.status);
                derived = sqlx::query_scalar::<_, String>(
                    "SELECT name FROM projects WHERE user_id = $1 AND name = $2",
                )
                .bind(member.user)
                .bind(PROBE_PROJECT)
                .fetch_optional(observe)
                .await
                .ok()
                .flatten();
            }
        }
        // The batch route validates payloads against a closed vocabulary, so the same free text goes in as an
        // unknown field: either the request is refused, or the stored event carries it and shows up below.
        let mut feed = LiveFeed::new(
            Generator::new(self.opts.seed ^ 0x5eed, device.id, member.projects.clone()),
            self.opts.variant,
        );
        let native_status = match feed
            .slot(now - 2_000, SLOT_SECONDS * 60.0)
            .into_iter()
            .next()
        {
            None => None,
            Some(mut event) => {
                if let Some(payload) = event.get_mut("payload").and_then(Value::as_object_mut) {
                    payload.insert("text".to_owned(), json!(PROBE_TEXT));
                }
                self.post(
                    "/api/v1/events/batch",
                    None,
                    Some(&device.token),
                    &json!({ "events": [event] }),
                    &device.forwarded,
                )
                .await
                .ok()
                .map(|reply| reply.status)
            }
        };
        let path_in_events = count_like(observe, member.user, PROBE_PATH).await;
        let branch_in_events = count_like(observe, member.user, PROBE_TEXT).await;
        let after: i64 =
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM events WHERE user_id = $1")
                .bind(member.user)
                .fetch_one(observe)
                .await
                .unwrap_or(0);
        Ok(Privacy {
            path_in_events,
            branch_in_events,
            derived_project: derived,
            events_checked: after - before,
            note: format!(
                "the compat route took the heartbeat (status {}) and the batch route took a prompt event carrying \
                 a free-text field (status {}); the stored envelopes are then read back. A path, a prompt or an \
                 unknown field in a stored event is a privacy defect. A project name from the compat route is the \
                 intended behaviour, so {} is expected to be present.",
                compat_status
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| "not sent".to_owned()),
                native_status
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| "not sent".to_owned()),
                if member.api_key.is_some() {
                    PROBE_PROJECT
                } else {
                    "nothing: no WakaTime key"
                }
            ),
        })
    }

    /// A receiver that can never answer: what the server queues, how long it waits between tries, and when it
    /// gives up.
    async fn webhooks(&self, member: &Member, observe: &PgPool) -> Result<WebhookProbe> {
        let url = "https://no-such-endpoint-for-loadtest.invalid/hook".to_owned();
        let redirect = "https://loadtest.invalid/callback";
        let address = member.devices[0].forwarded.clone();
        let created = self
            .post(
                "/api/v1/apps",
                Some(&member.cookie),
                None,
                &json!({ "name": "Load receiver", "redirect_uris": [redirect] }),
                &address,
            )
            .await?;
        let client = match created.body["client_id"].as_str() {
            Some(client) if created.status == 201 => client.to_owned(),
            _ => {
                return Ok(WebhookProbe {
                    url,
                    created: false,
                    deliveries: 0,
                    attempted: 0,
                    dead: 0,
                    delivered: 0,
                    first_error: None,
                    backoff_seconds: Vec::new(),
                    note: format!("the app was refused: {} {}", created.status, created.body),
                });
            }
        };
        let granted = self
            .consent(
                member,
                &client,
                redirect,
                &address,
                &member.projects,
                "time:read",
            )
            .await;
        let made = self
            .post(
                &format!("/api/v1/apps/{client}/webhooks"),
                Some(&member.cookie),
                None,
                &json!({ "url": url }),
                &address,
            )
            .await?;
        let webhook: Uuid = made.body["id"]
            .as_str()
            .unwrap_or_default()
            .parse()
            .unwrap_or_default();
        // A new revision per upload: deliveries are queued when a ledger is published for a live grant.
        let device = &member.devices[0];
        let mut feed = LiveFeed::new(
            Generator::new(self.opts.seed ^ 0x400b, device.id, member.projects.clone()),
            self.opts.variant,
        );
        let tally = Arc::new(Mutex::new(Tally::default()));
        let idle = Samples::default();
        let mut published = 0u64;
        for _ in 0..4 {
            let events = feed.slot(
                chrono::Utc::now().timestamp_millis() - 500,
                SLOT_SECONDS * 8.0,
            );
            if events.is_empty() {
                continue;
            }
            self.ingest(device, &events, &tally, None, observe, &idle)
                .await;
            published += 1;
            tokio::time::sleep(Duration::from_secs(4)).await;
        }
        let deliveries: i64 =
            sqlx::query_scalar("SELECT count(*) FROM deliveries WHERE webhook_id = $1")
                .bind(webhook)
                .fetch_one(observe)
                .await
                .unwrap_or(-1);
        let mut backoff = Vec::new();
        let mut first_error = None;
        let mut attempted = 0i64;
        let mut dead = 0i64;
        let mut delivered = 0i64;
        if let Ok(rows) = sqlx::query(
            "SELECT attempts, last_error, EXTRACT(EPOCH FROM (next_attempt_at - created_at))::float8 AS gap, \
                    (dead_at IS NOT NULL) AS is_dead, (delivered_at IS NOT NULL) AS is_delivered \
             FROM deliveries WHERE webhook_id = $1 ORDER BY created_at LIMIT 8",
        )
        .bind(webhook)
        .fetch_all(observe)
        .await
        {
            use sqlx::Row;
            for row in rows {
                if row.get::<i32, _>("attempts") > 0 {
                    attempted += 1;
                }
                if row.get::<bool, _>("is_dead") {
                    dead += 1;
                }
                if row.get::<bool, _>("is_delivered") {
                    delivered += 1;
                }
                if let Some(gap) = row.get::<Option<f64>, _>("gap") {
                    backoff.push(gap);
                }
                if first_error.is_none() {
                    first_error = row
                        .get::<Option<String>, _>("last_error")
                        .map(|e| e.chars().take(240).collect());
                }
            }
        }
        Ok(WebhookProbe {
            url,
            created: made.status == 201,
            deliveries,
            attempted,
            dead,
            delivered,
            first_error,
            backoff_seconds: backoff,
            note: format!(
                "the receiver is a name that cannot resolve, so the failures are DNS rather than a server that \
                 refused: grant {}, webhook {}, {} revisions published",
                granted.is_some(),
                made.status,
                published
            ),
        })
    }

    /// A compat request in the shape a plugin sends: Basic auth from the api key, and the plugin's user agent,
    /// which is where the route reads the editor from.
    async fn compat_request(
        &self,
        path: &str,
        key: &str,
        forwarded: &str,
        body: &Value,
    ) -> Result<Reply> {
        let basic = base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            format!("{key}:"),
        );
        let text = body.to_string();
        let at = Instant::now();
        let reply = self
            .http
            .post(format!("{}{path}", self.origin))
            .header(reqwest::header::ORIGIN, &self.origin)
            .header("x-forwarded-for", forwarded)
            .header(reqwest::header::AUTHORIZATION, format!("Basic {basic}"))
            .header(
                reqwest::header::USER_AGENT,
                "wakatime/v1.90 (linux) go1.22 vscode/1.99 vscode-wakatime/25",
            )
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(text.clone())
            .send()
            .await?;
        let status = reply.status().as_u16();
        let bytes = reply.bytes().await?;
        Ok(Reply {
            status,
            body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
            cookie: None,
            retry_after: None,
            seconds: at.elapsed().as_secs_f64(),
            sent: text.len() as u64,
            received: bytes.len() as u64,
        })
    }

    /// Heartbeats the way an editor plugin sends them: the single route, the bulk route, a resend of a batch
    /// already taken, and one beat in the category the endpoint is meant to recognise and not store.
    async fn compat_probe(&self, member: &Member, observe: &PgPool) -> Result<Compat> {
        let Some(key) = member.api_key.clone() else {
            return Ok(Compat {
                note: "the wakatime-keys route gave this member no key, so the compat endpoint was not driven"
                    .to_owned(),
                ..Default::default()
            });
        };
        if member.devices.is_empty() {
            return Ok(Compat {
                note: "this member has no paired device to hold the key".to_owned(),
                ..Default::default()
            });
        }
        let address = member.devices[0].forwarded.clone();
        let before = compat_counts(observe, member.user).await;
        let mut generator = Generator::new(
            self.opts.seed ^ 0x4a1a,
            member.devices[0].id,
            member.projects.clone(),
        );
        let mut requests = 0u64;
        let mut heartbeats = 0u64;
        let mut errors = 0u64;
        let mut skipped = 0u64;
        let mut ms = Vec::new();
        let mut statuses = Vec::new();
        let mut last_bulk: Vec<Value> = Vec::new();
        let now = chrono::Utc::now().timestamp_millis();
        for round in 0..12u64 {
            let at = now - (12 - round as i64) * 30_000;
            let mut beats = vec![generator.wakatime_heartbeat(at, member.project_name(), None)];
            let bulk = round > 0;
            if bulk {
                beats.push(generator.wakatime_heartbeat(
                    (at + 7_000).min(now - 1_000),
                    member.project_name(),
                    None,
                ));
            }
            if round == 5 {
                beats.push(generator.wakatime_heartbeat(
                    (at + 12_000).min(now - 1_000),
                    member.project_name(),
                    Some("ai coding"),
                ));
            }
            heartbeats += beats.len() as u64;
            if round == 8 && !last_bulk.is_empty() {
                // The same content twice: the event id is derived from the beat, so this must be idempotent.
                beats.clone_from(&last_bulk);
            }
            if bulk {
                last_bulk.clone_from(&beats);
            }
            let body = if bulk {
                Value::Array(beats.clone())
            } else {
                beats[0].clone()
            };
            let path = if bulk {
                "/api/compat/wakatime/v1/users/current/heartbeats.bulk"
            } else {
                "/api/compat/wakatime/v1/users/current/heartbeats"
            };
            requests += 1;
            match self.compat_request(path, &key, &address, &body).await {
                Ok(reply) => {
                    if reply.status >= 400 {
                        errors += 1;
                    }
                    if statuses.len() < 64 {
                        statuses.push(reply.status);
                    }
                    // The bulk route answers each heartbeat with its own status, and 202 is the route saying it
                    // took the beat and counted nothing: that is the skip, counted from the answer, not assumed.
                    // The single route has no per-beat list, so its answer is the request's own status.
                    match reply.body.get("responses").and_then(Value::as_array) {
                        Some(rows) => {
                            skipped += rows
                                .iter()
                                .filter(|row| row.get(1).and_then(Value::as_i64) == Some(202))
                                .count() as u64;
                        }
                        None if reply.status == 202 => skipped += 1,
                        None => {}
                    }
                    ms.push(reply.seconds * 1000.0);
                }
                Err(_) => errors += 1,
            }
            // The compat device's own credential limit is 2 requests a second, so a probe that went faster
            // would measure the limiter rather than the route.
            tokio::time::sleep(Duration::from_millis(600)).await;
        }
        let after = compat_counts(observe, member.user).await;
        Ok(Compat {
            requests,
            heartbeats,
            latency: Latency::of(ms),
            errors,
            projects: after.0 - before.0,
            skipped,
            statuses,
            note: format!(
                "{} heartbeats in {requests} requests through the compat routes; the run holds {} events and {} \
                 projects for this member afterwards",
                heartbeats, after.1, after.0
            ),
        })
    }
}

/// Projects and events a member has, read straight from the run's database for the compat probe's delta.
async fn compat_counts(observe: &PgPool, user: Uuid) -> (i64, i64) {
    let projects = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM projects WHERE user_id = $1")
        .bind(user)
        .fetch_one(observe)
        .await
        .unwrap_or(-1);
    let events = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM events WHERE user_id = $1")
        .bind(user)
        .fetch_one(observe)
        .await
        .unwrap_or(-1);
    (projects, events)
}

/// How many of a member's stored envelopes contain a probe string. `-1` means the read itself failed, which is a
/// different answer from zero.
async fn count_like(observe: &PgPool, user: Uuid, needle: &str) -> i64 {
    sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM events WHERE user_id = $1 AND envelope::text LIKE ('%' || $2 || '%')",
    )
    .bind(user)
    .bind(needle)
    .fetch_one(observe)
    .await
    .unwrap_or(-1)
}

/// A read the driver makes, with everything a task needs owned.
#[derive(Clone)]
struct ReadTarget {
    label: String,
    path: String,
    cookie: Option<String>,
    bearer: Option<String>,
    forwarded: String,
}

fn attainment(achieved: f64, target: f64) -> f64 {
    if target <= 0.0 {
        0.0
    } else {
        achieved / target
    }
}

fn count_of(body: &Value, status: &str) -> u64 {
    body["results"]
        .as_array()
        .map(|a| a.iter().filter(|r| r["status"] == status).count() as u64)
        .unwrap_or(0)
}

fn peak_depth(depths: &Arc<Mutex<Vec<i64>>>) -> i64 {
    depths
        .lock()
        .expect("the depth list")
        .iter()
        .copied()
        .max()
        .unwrap_or(0)
}

fn last_depth(depths: &Arc<Mutex<Vec<i64>>>) -> i64 {
    depths
        .lock()
        .expect("the depth list")
        .last()
        .copied()
        .unwrap_or(0)
}

/// The highest revision a member's ledger holds, whichever policy it is under.
async fn ledger_revision(observe: &PgPool, user: Uuid) -> i64 {
    sqlx::query_scalar::<_, Option<i64>>(
        "SELECT max(revision) FROM current_ledgers WHERE user_id = $1",
    )
    .bind(user)
    .fetch_one(observe)
    .await
    .unwrap_or(None)
    .unwrap_or(0)
}

/// The member's ledger revision and its place in the reconcile queue, which is `None` once the ledger is current.
async fn ledger_state(observe: &PgPool, user: Uuid) -> (i64, Option<i64>) {
    let revision = ledger_revision(observe, user).await;
    let queued =
        sqlx::query_scalar::<_, Option<i64>>("SELECT seq FROM dirty_users WHERE user_id = $1")
            .bind(user)
            .fetch_optional(observe)
            .await
            .ok()
            .flatten()
            .flatten();
    (revision, queued)
}

/// Milliseconds from the accepted upload to the invalidation that followed it on the member's own stream.
async fn watched_delay(watch: &Watch, at: Instant, within: Duration) -> Option<f64> {
    let deadline = Instant::now() + within;
    loop {
        let found = {
            let arrivals = watch.arrivals.lock().expect("the arrival list");
            arrivals.iter().copied().filter(|t| *t > at).min()
        };
        if let Some(found) = found {
            return Some(found.duration_since(at).as_secs_f64() * 1000.0);
        }
        if Instant::now() >= deadline {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Holds one member's SSE connection and stamps every invalidation as it arrives.
async fn sse_reader(
    host: String,
    cookie: String,
    address: String,
    arrivals: Arc<Mutex<VecDeque<Instant>>>,
    events: Arc<AtomicU64>,
) {
    let Ok(mut socket) = TcpStream::connect(&host).await else {
        return;
    };
    let request = format!(
        "GET /api/v1/stream HTTP/1.1\r\nHost: {host}\r\nCookie: {cookie}\r\nX-Forwarded-For: {address}\r\n\
         Accept: text/event-stream\r\nConnection: keep-alive\r\n\r\n"
    );
    if socket.write_all(request.as_bytes()).await.is_err() {
        return;
    }
    let mut buffer = vec![0u8; 16 * 1024];
    let mut carry = String::new();
    loop {
        let read = match socket.read(&mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        let now = Instant::now();
        carry.push_str(&String::from_utf8_lossy(&buffer[..read]));
        let complete = carry.clone();
        for line in complete.split_inclusive('\n') {
            if line.trim_end() == "event: revision.changed" {
                events.fetch_add(1, Ordering::Relaxed);
                let mut guard = arrivals.lock().expect("the arrival list");
                guard.push_back(now);
                while guard.len() > 512 {
                    guard.pop_front();
                }
            }
        }
        carry = carry.rsplit('\n').next().unwrap_or_default().to_owned();
    }
}

fn dump_dir() -> PathBuf {
    let dir = PathBuf::from("/tmp");
    if dir.is_dir() {
        dir
    } else {
        PathBuf::from(".")
    }
}

impl Watches {
    fn users(&self) -> Vec<Uuid> {
        self.inner
            .lock()
            .expect("the watch map")
            .keys()
            .copied()
            .collect()
    }
}
