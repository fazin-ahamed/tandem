// SPDX-License-Identifier: AGPL-3.0-only
//! Pairing and upload (PRD §14.3). An event is marked sent only once the server answers for it. The server counts a
//! repeated event once, so an answer lost on the way just means it's sent again. Any failure leaves the events
//! waiting. Only an event the server refuses on its own is settled, marked rejected with the reason and kept, so
//! it never holds up the queue.

use crate::repo;
use crate::secrets;
use crate::store::Store;
use anyhow::{Context, Result, anyhow, bail};
use reqwest::{Client, Method, RequestBuilder, Response, StatusCode, header};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;
use uuid::Uuid;

/// Events per request. The server takes at most this many.
const BATCH: i64 = 200;
/// Bytes per request, well under the server's 1 MiB body limit.
const MAX_BODY: usize = 512 * 1024;
/// Repository links are read this often, not on every event.
const LINK_EVERY_MS: i64 = 3_600_000;
/// A held event is tried again this often. A server that was upgraded since reads it, and one that was not turns it
/// away again at the cost of one small answer.
const HOLD_RETRY_MS: i64 = 30 * 60 * 1000;
/// An event the server still cannot read after this long is settled as rejected, so a malformed one is not kept forever.
const HOLD_LIMIT_MS: i64 = 14 * 24 * 3_600_000;
const REFUSED_KEY: &str =
    "The server no longer accepts this computer's key. Pair it again with `tandem login`.";

#[derive(Debug, Default, PartialEq)]
pub struct Sent {
    /// Events the server answered for in this round.
    pub answered: usize,
    /// A held row no longer blocks the next batch, but isn't an acknowledgement.
    pub deferred: bool,
    /// The server asked for a pause of this long.
    pub wait: Option<Duration>,
    /// A project was looked up again, so its events can go straight away.
    pub remapped: bool,
}

struct Server {
    url: String,
    device: Uuid,
    token: String,
}

/// An unsent event, as stored.
struct Waiting {
    seq: i64,
    project: Option<String>,
    body: Option<String>,
}

/// An event ready to send. Its text is the envelope exactly as the server will check it.
struct Outgoing {
    seq: i64,
    project: Option<String>,
    text: String,
}

enum Reply {
    Answered(Sent),
    /// The batch was refused as a whole, so it is halved and each half sent.
    Split,
    /// One event was refused on its own.
    Refused(String),
    Wait(Duration),
}

#[derive(Deserialize)]
struct Answers {
    results: Vec<Answer>,
}

#[derive(Deserialize)]
struct Answer {
    index: usize,
    status: Outcome,
    reason: Option<String>,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    Accepted,
    Duplicate,
    Conflict,
    Rejected,
}

#[derive(Clone, Deserialize)]
struct Remote {
    id: Uuid,
    name: String,
    #[serde(default)]
    repo_url: String,
}

pub fn lock(store: &Mutex<Store>) -> MutexGuard<'_, Store> {
    // A panic while holding the journal leaves SQLite consistent, so carry on.
    store
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn client() -> Result<Client> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    Ok(Client::builder()
        .user_agent(concat!("tandem-recorder/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()?)
}

/// The server's origin. Plain http is only for a server on this computer.
pub fn origin(raw: &str) -> Result<String> {
    let url = url::Url::parse(raw.trim()).context("that isn't a server address")?;
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if !(url.scheme() == "https" || url.scheme() == "http" && local) {
        bail!("use an https server address");
    }
    if !url.username().is_empty() || url.password().is_some() {
        bail!("leave sign-in details out of the server address");
    }
    Ok(url.origin().ascii_serialization())
}

/// The hosted Tandem service, which is what a computer pairs with when nothing says otherwise. Set
/// `TANDEM_DEFAULT_SERVER` at build time for another address.
pub const HOSTED: &str = match option_env!("TANDEM_DEFAULT_SERVER") {
    Some(server) => server,
    None => "https://tandem.fazin.surf",
};

/// The address to pair with when nothing was given and none was remembered: `TANDEM_SERVER`, then
/// [HOSTED]. Tests set `TANDEM_SERVER` so nothing here ever reaches the real service.
pub fn default_server() -> String {
    match std::env::var("TANDEM_SERVER") {
        Ok(server) if !server.trim().is_empty() => server,
        _ => HOSTED.to_owned(),
    }
}

/// The server a command pairs with: the one given, then the one this computer was last paired with,
/// then [default_server].
pub fn pair_with(store: &Store, given: Option<&str>) -> Result<String> {
    if let Some(server) = given {
        return Ok(server.to_owned());
    }
    Ok(store.meta("server")?.unwrap_or_else(default_server))
}

fn json_body(request: RequestBuilder, body: &Value) -> RequestBuilder {
    request
        .header(header::CONTENT_TYPE, "application/json")
        .body(body.to_string())
}

fn request(client: &Client, server: &Server, method: Method, path: &str) -> RequestBuilder {
    client
        .request(method, format!("{}{path}", server.url))
        .bearer_auth(&server.token)
}

/// Why the server couldn't be reached, in words that give no address.
fn reach(error: &reqwest::Error) -> &'static str {
    if error.is_timeout() {
        "the server did not answer in time"
    } else if error.is_connect() {
        "could not connect to the server"
    } else {
        "the connection to the server broke"
    }
}

async fn upload_detail(response: Response) -> String {
    match response.status() {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => REFUSED_KEY.to_owned(),
        _ => detail(response).await,
    }
}

/// The server's own explanation for a refusal, or the status if it gave none.
async fn detail(response: Response) -> String {
    let status = response.status().as_u16();
    let text = response
        .text()
        .await
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| {
            v["detail"]
                .as_str()
                .map(|d| d.chars().take(120).collect::<String>())
        });
    match text {
        Some(text) => format!("{text} (HTTP {status})"),
        None => format!("the server answered {status}"),
    }
}

/// How long the server asked us to wait.
fn retry_after(response: &Response) -> Duration {
    wait_for(
        response
            .headers()
            .get(header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok()),
    )
}

/// A `Retry-After` value, seconds or a date. Without a usable one, wait 30 seconds. Capped at 15 minutes.
fn wait_for(value: Option<&str>) -> Duration {
    let value = value.map(str::trim);
    let seconds = value.and_then(|v| {
        v.parse::<u64>().ok().or_else(|| {
            let at = chrono::DateTime::parse_from_rfc2822(v).ok()?;
            Some((at.timestamp() - chrono::Utc::now().timestamp()).max(0) as u64)
        })
    });
    Duration::from_secs(seconds.unwrap_or(30).clamp(1, 900))
}

/// Records why sending failed, for `tandem status`, and returns it as the error.
fn trouble(store: &Mutex<Store>, why: impl Into<String>) -> anyhow::Error {
    let why: String = why.into().chars().take(200).collect();
    let _ = lock(store).problem(&why);
    anyhow!(why)
}

/// Existing pending events may belong to a different account, even at the same URL.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum History {
    KeepLocal,
    Send,
}

pub fn preview(store: &Store, url: &str, history: Option<History>) -> Result<()> {
    let held: i64 = store
        .db
        .query_row("SELECT count(*) FROM paused_work", [], |r| r.get(0))?;
    if held > 0 || store.paused()? {
        bail!("Resume and decide about {held} held events before pairing. They remain local.");
    }
    if history.is_none() {
        let waiting: i64 =
            store
                .db
                .query_row("SELECT count(*) FROM events WHERE sent=0", [], |r| r.get(0))?;
        if waiting > 0 {
            bail!(
                "{waiting} queued events may belong to another account. To pair with {url}, choose --history keep-local to keep them on this computer, or --history send to share them with the account you select."
            );
        }
    }
    Ok(())
}

fn partition(store: &Store, history: Option<History>) -> Result<()> {
    if history != Some(History::Send) {
        // Value 2 means local-only, distinct from acknowledged (1) and queued (0).
        // Older recorders also send only 0. Never revive these on a later re-pair.
        store
            .db
            .execute("UPDATE events SET sent=2 WHERE sent=0", [])?;
        store.db.execute_batch(
            "DELETE FROM sessions; DELETE FROM prompts; DELETE FROM touched;
            DELETE FROM physical_touches; DELETE FROM run_usage;",
        )?;
    }
    crate::recovery::invalidate(store)?;
    Ok(())
}

/// Exchanges a one-time pairing code, typed in by hand, for this computer's device key. Returns where the key was kept.
pub async fn pair(
    store: &Mutex<Store>,
    server: &str,
    code: &str,
    history: Option<History>,
) -> Result<String> {
    enroll(store, server, code, None, history).await
}

/// Exchanges a code for this computer's device key. `verifier` is the PKCE verifier of a code made in the browser.
/// Returns where the key was kept.
pub async fn enroll(
    store: &Mutex<Store>,
    server: &str,
    code: &str,
    verifier: Option<&str>,
    history: Option<History>,
) -> Result<String> {
    let url = origin(server)?;
    preview(&lock(store), &url, history)?;
    #[derive(Deserialize)]
    struct Registered {
        device_id: Uuid,
        token: String,
    }
    let platform = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    let mut body = json!({ "code": code.trim(), "platform": platform });
    if let Some(verifier) = verifier {
        body["code_verifier"] = json!(verifier);
    }
    let request = client()?.post(format!("{url}/api/v1/devices/register"));
    let response = json_body(request, &body).send().await?;
    if response.status() != StatusCode::CREATED {
        bail!("{}", detail(response).await);
    }
    let registered: Registered = serde_json::from_slice(&response.bytes().await?)?;
    let device = registered.device_id.to_string();
    let path = lock(store).state.join("upload.lock");
    let _held = tokio::task::spawn_blocking(move || upload_lock(&path)).await??;
    let store = lock(store);
    let tx =
        rusqlite::Transaction::new_unchecked(&store.db, rusqlite::TransactionBehavior::Immediate)?;
    preview(&store, &url, history)?;
    let previous = store.meta("device")?;
    let had_key = store.meta("token")?.is_some();
    partition(&store, history)?;
    let kept = secrets::save(&store, &device, &registered.token)?;
    store.set_meta("server", Some(&url))?;
    store.set_meta("device", Some(&device))?;
    store.set_meta("problem", None)?;
    store.set_meta("problem_ms", None)?;
    // Projects belong to an account, so they're looked up again.
    tx.execute(
        "UPDATE projects SET server_id = NULL, repo_on_server = NULL, repo_refused = NULL",
        [],
    )?;
    tx.commit()?;
    if had_key && store.meta("token")?.is_none() {
        secrets::compact(&store)?;
    }
    if let Some(old) = previous.filter(|old| *old != device) {
        secrets::remove_from_system(&store, &old)?;
    }
    Ok(kept)
}

pub fn unpair(store: &Store) -> Result<()> {
    let _held = upload_lock(&store.state.join("upload.lock"))?;
    let device = store.meta("device")?;
    for key in ["server", "device", "problem", "problem_ms"] {
        store.set_meta(key, None)?;
    }
    secrets::erase(store, device.as_deref())
}

fn paired(store: &Store) -> Result<Option<(String, Uuid)>> {
    let (Some(url), Some(device)) = (store.meta("server")?, store.meta("device")?) else {
        return Ok(None);
    };
    Ok(Some((url, Uuid::parse_str(&device)?)))
}

fn links_on(store: &Store) -> Result<bool> {
    Ok(store.meta("repo_links")?.as_deref() != Some("off"))
}

fn unsent(store: &Store) -> Result<Vec<Waiting>> {
    let mut statement = store.db.prepare(
        "SELECT seq, project, body FROM events WHERE sent = 0 AND (held_ms IS NULL OR held_ms <= ?2)
         AND (project IS NULL OR EXISTS(SELECT 1 FROM projects WHERE id=events.project)) ORDER BY seq LIMIT ?1",
    )?;
    let rows = statement.query_map(params![BATCH, crate::now_ms() - HOLD_RETRY_MS], |r| {
        Ok(Waiting {
            seq: r.get(0)?,
            project: r.get(1)?,
            body: r.get_ref(2)?.as_str().ok().map(str::to_owned),
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Local project ID to server project ID, for every project that has one.
fn mapped(store: &Store) -> Result<BTreeMap<String, Uuid>> {
    let mut statement = store
        .db
        .prepare("SELECT id, server_id FROM projects WHERE server_id IS NOT NULL")?;
    let rows = statement.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let mut found = BTreeMap::new();
    for row in rows {
        let (local, remote) = row?;
        found.insert(local, Uuid::parse_str(&remote)?);
    }
    Ok(found)
}

/// Projects whose repository link is due to be read again: local ID, folder, and server ID.
fn due_links(store: &Store, now: i64) -> Result<Vec<(String, String, Uuid)>> {
    let mut statement = store.db.prepare(
        "SELECT id, root, server_id FROM projects WHERE server_id IS NOT NULL
         AND (repo_checked_ms IS NULL OR repo_checked_ms < ?1)",
    )?;
    let rows = statement.query_map([now - LINK_EVERY_MS], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })?;
    let mut due = Vec::new();
    for row in rows {
        let (local, root, remote) = row?;
        due.push((local, root, Uuid::parse_str(&remote)?));
    }
    Ok(due)
}

/// Whether a refusal means the server could not read the event, which an older server says of anything it does not
/// know yet, rather than that the event is wrong.
fn unreadable(reason: &str) -> bool {
    [
        "payload does not match the event type",
        "unknown event type",
        "unknown schema version",
        "feature record is not valid",
        "feature record does not describe this event",
    ]
    .iter()
    .any(|known| reason.starts_with(known))
}

/// Keeps an event the server could not read, and tries it again later. Past the limit it is settled as rejected.
fn hold(db: &Connection, seq: i64, reason: &str) -> rusqlite::Result<usize> {
    let now = crate::now_ms();
    db.execute(
        "UPDATE events SET rejected = ?2, held_ms = ?3, sent = (occurred_at_ms < ?4) WHERE seq = ?1",
        params![seq, reason, now, now - HOLD_LIMIT_MS],
    )
}

/// Marks one event as settled. A reason means the server refused it.
fn settle(db: &Connection, seq: i64, rejected: Option<&str>) -> rusqlite::Result<usize> {
    db.execute(
        "UPDATE events SET sent = 1, rejected = ?2 WHERE seq = ?1",
        params![seq, rejected],
    )
}

/// Finds or creates the server project for each local one that has none yet. A folder whose repository the server
/// already knows joins that project, whatever its name or folder, because it's the same repository. Otherwise it
/// joins a project of the same name that has no link and that no other folder here uses, so pairing again or adding
/// a remote doesn't make a second copy. A project linked to another repository is never joined. Returns a pause to
/// wait out.
async fn map_projects(
    store: &Mutex<Store>,
    client: &Client,
    server: &Server,
    needed: &[String],
) -> Result<Option<Duration>> {
    let response = request(client, server, Method::GET, "/api/v1/projects")
        .send()
        .await
        .map_err(|e| trouble(store, reach(&e)))?;
    if response.status() == StatusCode::TOO_MANY_REQUESTS {
        return Ok(Some(retry_after(&response)));
    }
    if !response.status().is_success() {
        return Err(trouble(store, upload_detail(response).await));
    }
    let mut remote: Vec<Remote> = serde_json::from_slice(
        &response
            .bytes()
            .await
            .map_err(|e| trouble(store, reach(&e)))?,
    )
    .map_err(|_| trouble(store, "the server's answer was not understood"))?;
    let links = links_on(&lock(store))?;
    for local in needed {
        let found: Option<(String, String)> = {
            let store = lock(store);
            store
                .db
                .query_row(
                    "SELECT name, root FROM projects WHERE id = ?1",
                    [local],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?
        };
        // A project removed while sending.
        let Some((name, root)) = found else { continue };
        let link = if links {
            repo::link(Path::new(&root))
        } else {
            None
        };
        let taken: Vec<String> = {
            let store = lock(store);
            let mut statement = store
                .db
                .prepare("SELECT server_id FROM projects WHERE server_id IS NOT NULL")?;
            statement
                .query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        lock(store).db.execute(
            "UPDATE projects SET repo = ?2, repo_checked_ms = ?3 WHERE id = ?1",
            params![local, link, crate::now_ms()],
        )?;
        let by_repo = link.as_ref().and_then(|link| {
            remote
                .iter()
                .find(|r| repo::normalize(&r.repo_url).as_deref() == Some(link.as_str()))
                .map(|r| r.id)
        });
        let by_name = || {
            remote
                .iter()
                .find(|r| {
                    r.name == name
                        && r.repo_url.trim().is_empty()
                        && !taken.contains(&r.id.to_string())
                })
                .map(|r| r.id)
        };
        // A project joined by name has no link on the server yet, so its link is still to be sent.
        let mut unsent_link = false;
        let id = match by_repo.or_else(|| {
            let found = by_name();
            unsent_link = link.is_some() && found.is_some();
            found
        }) {
            Some(id) => id,
            None => {
                let label = label_for(&name, &remote);
                let body = json!({ "name": label, "repo_url": link.clone().unwrap_or_default() });
                let response = json_body(
                    request(client, server, Method::POST, "/api/v1/projects"),
                    &body,
                )
                .send()
                .await
                .map_err(|e| trouble(store, reach(&e)))?;
                if response.status() == StatusCode::TOO_MANY_REQUESTS {
                    return Ok(Some(retry_after(&response)));
                }
                if response.status() != StatusCode::CREATED {
                    return Err(trouble(store, upload_detail(response).await));
                }
                let created: Remote = serde_json::from_slice(
                    &response
                        .bytes()
                        .await
                        .map_err(|e| trouble(store, reach(&e)))?,
                )
                .map_err(|_| trouble(store, "the server's answer was not understood"))?;
                let id = created.id;
                remote.push(created);
                id
            }
        };
        lock(store).db.execute(
            "UPDATE projects SET server_id = ?2, repo_on_server = ?3,
             repo_checked_ms = CASE WHEN ?4 THEN NULL ELSE repo_checked_ms END WHERE id = ?1",
            params![
                local,
                id.to_string(),
                link.filter(|_| !unsent_link),
                unsent_link
            ],
        )?;
    }
    Ok(None)
}

/// The first of `name`, `name 2`, `name 3`... that no remote project uses.
fn label_for(name: &str, remote: &[Remote]) -> String {
    let mut label = name.to_owned();
    let mut number = 2;
    while remote.iter().any(|r| r.name == label) {
        label = format!("{name} {number}");
        number += 1;
    }
    label
}

/// Sets the repository link on each mapped project whose folder has one the server doesn't have yet. It runs about
/// once an hour per project. A 409 means the owner set a different link, so it's never overwritten and never
/// retried for the same link. A 404 or 405 means the server doesn't take links yet, which isn't an error.
async fn link_repos(
    store: &Mutex<Store>,
    client: &Client,
    server: &Server,
    due: Vec<(String, String, Uuid)>,
) -> Result<()> {
    for (local, root, remote) in due {
        let link = repo::link(Path::new(&root));
        let (on_server, refused) = {
            let store = lock(store);
            store.db.execute(
                "UPDATE projects SET repo = ?2, repo_checked_ms = ?3 WHERE id = ?1",
                params![local, link, crate::now_ms()],
            )?;
            store.db.query_row(
                "SELECT repo_on_server, repo_refused FROM projects WHERE id = ?1",
                [&local],
                |r| {
                    Ok((
                        r.get::<_, Option<String>>(0)?,
                        r.get::<_, Option<String>>(1)?,
                    ))
                },
            )?
        };
        let Some(link) = link else { continue };
        if on_server.as_deref() == Some(link.as_str()) || refused.as_deref() == Some(link.as_str())
        {
            continue;
        }
        let path = format!("/api/v1/projects/{remote}/repo");
        let request = json_body(
            request(client, server, Method::PUT, &path),
            &json!({ "repo_url": link }),
        );
        // Best effort: a failed link never holds back events, and it's tried again at the next check.
        let Ok(response) = request.send().await else {
            continue;
        };
        if response.status().is_success() {
            lock(store).db.execute(
                "UPDATE projects SET repo_on_server = ?2 WHERE id = ?1",
                params![local, link],
            )?;
        } else if response.status() == StatusCode::CONFLICT {
            lock(store).db.execute(
                "UPDATE projects SET repo_refused = ?2 WHERE id = ?1",
                params![local, link],
            )?;
        }
    }
    Ok(())
}

pub(crate) fn upload_lock(path: &std::path::Path) -> Result<std::fs::File> {
    crate::store::private_file(path)?;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)?;
    file.lock()?;
    Ok(file)
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum Period {
    Week,
    Month,
}

/// The leaderboard as the paired member sees it. The only thing a computer reads back about anyone.
pub async fn board(store: &Store, period: Period) -> Result<Value> {
    let missing = "This computer isn't paired.";
    let (url, device) = paired(store)?.context(missing)?;
    let token = secrets::load(store)?.context(missing)?;
    let server = Server { url, device, token };
    let period = match period {
        Period::Week => "week",
        Period::Month => "month",
    };
    let path = format!("/api/v1/leaderboard?period={period}");
    let response = request(&client()?, &server, Method::GET, &path)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!(reach(&e)))?;
    match response.status() {
        StatusCode::OK => Ok(serde_json::from_str(&response.text().await?)?),
        StatusCode::FORBIDDEN => {
            bail!("This server doesn't share the leaderboard with the app yet.")
        }
        _ => bail!("{}", upload_detail(response).await),
    }
}

/// Sends until the server has nothing more to take now. Returns how many events it settled, and any pause it asked
/// for. Rounds go back to back while they make progress. A project looked up again gets up to three extra rounds.
/// A file lock holds the whole drain, so the daemon and a `tandem sync` run never map the same project twice.
pub async fn drain(store: &Mutex<Store>, client: &Client) -> Result<(usize, Option<Duration>)> {
    let path = lock(store).state.join("upload.lock");
    let _held = tokio::task::spawn_blocking(move || upload_lock(&path)).await??;
    let mut total = 0;
    let mut remaps = 0;
    loop {
        let sent = once(store, client).await?;
        total += sent.answered;
        if sent.wait.is_some() {
            return Ok((total, sent.wait));
        }
        if sent.remapped && remaps < 3 {
            remaps += 1;
            continue;
        }
        if sent.answered == 0 && !sent.deferred {
            return Ok((total, None));
        }
    }
}

/// Runs one round: keeps repository links current when due, then sends one batch of the oldest unsent events.
pub async fn once(store: &Mutex<Store>, client: &Client) -> Result<Sent> {
    let (paired, waiting, due, key) = {
        let store = lock(store);
        let Some(paired) = paired(&store)? else {
            return Ok(Sent::default());
        };
        let waiting = unsent(&store)?;
        let due = if links_on(&store)? {
            due_links(&store, crate::now_ms())?
        } else {
            Vec::new()
        };
        if waiting.is_empty() && due.is_empty() {
            return Ok(Sent::default());
        }
        let key = secrets::load(&store).map_err(|e| format!("{e:#}"));
        (paired, waiting, due, key)
    };
    let token = match key {
        Ok(Some(token)) => token,
        Ok(None) => {
            return Err(trouble(
                store,
                "this computer's key is missing. Pair it again with `tandem login`.",
            ));
        }
        Err(why) => return Err(trouble(store, why)),
    };
    let server = Server {
        url: paired.0,
        device: paired.1,
        token,
    };
    link_repos(store, client, &server, due).await?;
    if waiting.is_empty() {
        return Ok(Sent::default());
    }
    let needed: Vec<String> = {
        let known = mapped(&lock(store))?;
        let mut needed: Vec<String> = Vec::new();
        for project in waiting.iter().filter_map(|w| w.project.as_ref()) {
            if !known.contains_key(project) && !needed.contains(project) {
                needed.push(project.clone());
            }
        }
        needed
    };
    if !needed.is_empty() {
        if let Some(wait) = map_projects(store, client, &server, &needed).await? {
            return Ok(Sent {
                wait: Some(wait),
                ..Sent::default()
            });
        }
    }
    let mut codex = false;
    let mut claude = false;
    let mut unreadable = Vec::new();
    let outgoing = {
        let store = lock(store);
        let known = mapped(&store)?;
        let mut outgoing = Vec::new();
        let mut size = 0;
        for item in &waiting {
            let project = match &item.project {
                Some(local) => match known.get(local) {
                    Some(id) => Some(*id),
                    // Its folder was removed while sending.
                    None => continue,
                },
                None => None,
            };
            let Some(envelope) = item
                .body
                .as_deref()
                .and_then(|body| Store::envelope(body, item.seq, server.device, project).ok())
            else {
                unreadable.push(item.seq);
                continue;
            };
            let text = serde_json::to_string(&envelope)?;
            if !outgoing.is_empty() && size + text.len() > MAX_BODY {
                break;
            }
            codex |= envelope.source_id.as_str() == "codex";
            claude |= matches!(envelope.source_id.as_str(), "claude" | "claude-code");
            size += text.len();
            outgoing.push(Outgoing {
                seq: item.seq,
                project: item.project.clone(),
                text,
            });
        }
        if !unreadable.is_empty() {
            // This reader cannot decode the original bytes. Preserve them for
            // retry without assigning a rejection or expiring them as sent.
            let tx = store.db.unchecked_transaction()?;
            let now = crate::now_ms();
            for seq in &unreadable {
                tx.execute(
                    "UPDATE events SET held_ms = ?1, rejected = NULL WHERE seq = ?2 AND sent = 0",
                    params![now, seq],
                )?;
            }
            store.problem("some local events could not be read. They are kept for retry")?;
            tx.commit()?;
        }
        outgoing
    };
    let mut sent = if outgoing.is_empty() {
        Sent::default()
    } else {
        send(store, client, &server, outgoing).await?
    };
    sent.deferred |= !unreadable.is_empty();
    // Limits are optional. Never retry an accepted event because the provider is offline.
    for (active, tool) in [(codex, "codex"), (claude, "claude-code")] {
        if !active || sent.answered == 0 || std::env::var_os("TANDEM_NO_LIMITS").is_some() {
            continue;
        }
        let key = format!("limits_checked_{tool}");
        let now = crate::now_ms();
        let last = lock(store)
            .meta(&key)
            .ok()
            .flatten()
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0);
        if now.saturating_sub(last) >= 300_000 {
            let _ = lock(store).set_meta(&key, Some(&now.to_string()));
            let _ = tokio::time::timeout(Duration::from_secs(4), async {
                let read = if tool == "codex" {
                    crate::codex::limits().await
                } else {
                    claude_limits(store, now / 1000).await
                };
                if let Ok(mut snapshot) = read {
                    snapshot["tool"] = json!(tool);
                    let _ = request(client, &server, Method::PUT, "/api/v1/me/tool-limits")
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(snapshot.to_string())
                        .send()
                        .await;
                }
            })
            .await;
        }
    }
    Ok(sent)
}

/// Only these counters may leave the Claude status line. Never store its paths or transcript.
pub fn claude_windows(payload: &Value, now: i64) -> Vec<Value> {
    [("five_hour", 300), ("seven_day", 10080)]
        .into_iter()
        .filter_map(|(key, minutes)| {
            let w = &payload["rate_limits"][key];
            let used = w["used_percentage"].as_f64()?;
            let resets = w["resets_at"].as_i64()?;
            ((0.0..=100.0).contains(&used) && resets > now && resets <= now + 8 * 86400).then(
                || json!({"minutes":minutes,"used_percent":used.round() as u8,"resets_at":resets}),
            )
        })
        .collect()
}

async fn claude_limits(store: &Mutex<Store>, now: i64) -> Result<Value> {
    let raw = lock(store).meta("claude_windows")?.unwrap_or_default();
    let mut windows: Vec<Value> = serde_json::from_str(&raw).unwrap_or_default();
    windows.retain(|w| w["resets_at"].as_i64().is_some_and(|at| at > now));
    let status = tokio::process::Command::new("claude")
        .args(["auth", "status", "--json"])
        .current_dir(crate::user_home()?)
        .kill_on_drop(true)
        .output()
        .await?;
    let account: Value = serde_json::from_slice(&status.stdout)?;
    anyhow::ensure!(status.status.success() && account["loggedIn"] == true);
    let tier = account["subscriptionType"]
        .as_str()
        .filter(|s| matches!(*s, "free" | "pro" | "max" | "team" | "enterprise"));
    Ok(json!({"tier":tier,"windows":windows}))
}

/// Sends a round's events. A batch the server refuses as a whole is halved, down to a single event. Settling a
/// refusal needs the server to have accepted something in the same round. Otherwise the fault may be the server's
/// and not the event's, so nothing is settled.
async fn send(
    store: &Mutex<Store>,
    client: &Client,
    server: &Server,
    outgoing: Vec<Outgoing>,
) -> Result<Sent> {
    let mut sent = Sent::default();
    let mut refused: Vec<(i64, String)> = Vec::new();
    let mut parts = vec![outgoing];
    while let Some(mut part) = parts.pop() {
        match post(store, client, server, &part).await? {
            Reply::Answered(part) => {
                sent.answered += part.answered;
                sent.remapped |= part.remapped;
                sent.deferred |= part.deferred;
            }
            Reply::Split => {
                let second = part.split_off(part.len() / 2);
                parts.push(second);
                parts.push(part);
            }
            Reply::Refused(why) => refused.push((part[0].seq, why)),
            Reply::Wait(time) => {
                sent.wait = Some(time);
                break;
            }
        }
    }
    if !refused.is_empty() {
        if sent.answered == 0 {
            return Err(trouble(
                store,
                "the server refused the events; they will be sent again",
            ));
        }
        let store = lock(store);
        for (seq, why) in &refused {
            settle(&store.db, *seq, Some(why.as_str()))?;
        }
        sent.answered += refused.len();
    }
    if sent.answered > 0 {
        lock(store).set_meta("sent_ms", Some(&crate::now_ms().to_string()))?;
    }
    Ok(sent)
}

/// One request. The answer decides what happens to each event in it.
async fn post(
    store: &Mutex<Store>,
    client: &Client,
    server: &Server,
    chunk: &[Outgoing],
) -> Result<Reply> {
    let events: Vec<&str> = chunk.iter().map(|o| o.text.as_str()).collect();
    let body = format!("{{\"events\":[{}]}}", events.join(","));
    let response = request(client, server, Method::POST, "/api/v1/events/batch")
        .header(header::CONTENT_TYPE, "application/json")
        .body(body)
        .send()
        .await
        .map_err(|e| trouble(store, reach(&e)))?;
    let status = response.status();
    Ok(match status {
        StatusCode::ACCEPTED => {
            let answers: Answers = serde_json::from_slice(
                &response
                    .bytes()
                    .await
                    .map_err(|e| trouble(store, reach(&e)))?,
            )
            .map_err(|_| trouble(store, "the server's answer was not understood"))?;
            Reply::Answered(apply(store, chunk, answers.results)?)
        }
        StatusCode::TOO_MANY_REQUESTS => Reply::Wait(retry_after(&response)),
        StatusCode::BAD_REQUEST
        | StatusCode::PAYLOAD_TOO_LARGE
        | StatusCode::UNPROCESSABLE_ENTITY => {
            if chunk.len() > 1 {
                Reply::Split
            } else {
                Reply::Refused(format!("the server refused it (HTTP {})", status.as_u16()))
            }
        }
        _ => return Err(trouble(store, upload_detail(response).await)),
    })
}

/// Applies the server's answers. Events it didn't answer for stay waiting.
fn apply(store: &Mutex<Store>, chunk: &[Outgoing], results: Vec<Answer>) -> Result<Sent> {
    let store = lock(store);
    let tx = store.db.unchecked_transaction()?;
    let mut answered = 0;
    let mut held = 0;
    let mut remapped = false;
    for answer in results {
        let Some(item) = chunk.get(answer.index) else {
            continue;
        };
        let reason = answer.reason.filter(|r| !r.trim().is_empty());
        match answer.status {
            // Deleted on the server. Its folder is looked up again, and the event is sent then.
            Outcome::Rejected if reason.as_deref() == Some("unknown project") => {
                if let Some(local) = &item.project {
                    tx.execute(
                        "UPDATE projects SET server_id = NULL WHERE id = ?1",
                        [local],
                    )?;
                    remapped = true;
                }
            }
            Outcome::Accepted | Outcome::Duplicate => {
                settle(&tx, item.seq, None)?;
                answered += 1;
            }
            Outcome::Conflict => {
                settle(
                    &tx,
                    item.seq,
                    Some("a different copy with this ID is already stored"),
                )?;
                answered += 1;
            }
            Outcome::Rejected if reason.as_deref().is_some_and(unreadable) => {
                hold(&tx, item.seq, reason.as_deref().unwrap_or_default())?;
                held += 1;
            }
            Outcome::Rejected => {
                settle(
                    &tx,
                    item.seq,
                    Some(reason.as_deref().unwrap_or("rejected by the server")),
                )?;
                answered += 1;
            }
        }
    }
    tx.commit()?;
    if held > 0 {
        store.problem(&format!(
            "the server is older than this recorder and could not read {held} events yet. They are kept and tried again every 30 minutes, and will be sent once the server is upgraded"
        ))?;
    } else if !remapped && answered < chunk.len() {
        store.problem(&format!(
            "the server answered for {answered} of {} events; the rest will be sent again",
            chunk.len()
        ))?;
    }
    Ok(Sent {
        answered,
        remapped,
        deferred: held > 0,
        wait: None,
    })
}

#[cfg(test)]
mod tests;
