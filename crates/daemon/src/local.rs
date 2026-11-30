// SPDX-License-Identifier: AGPL-3.0-only
//! The loopback server the VS Code extension and WakaTime plugins report to, and the daemon's upload loop.
//! Other programs on this computer are untrusted: every route needs a local key, the Host header must name this
//! server, and there is no CORS.

use crate::idle::{Monitor, Reading};
use crate::store::Store;
use crate::upload::{self, Sent, lock};
use crate::{now_ms, observe, report};
use anyhow::{Context, Result};
use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Request, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use tokio::sync::Notify;

pub const DEFAULT_PORT: u16 = 8765;
const MAX_BODY: usize = 1024 * 1024;
const UPLOAD_EVERY: Duration = Duration::from_secs(10);
const LONGEST_BACKOFF: Duration = Duration::from_secs(300);
/// The wall clock running this far ahead of the awake clock means the computer slept.
const SLEPT: Duration = Duration::from_secs(30);

pub struct App {
    pub store: Mutex<Store>,
    keys: Keys,
    hosts: [String; 2],
    stop: Notify,
    /// `None` when setup turned the idle check off, as for work over SSH.
    idle: Option<Arc<Monitor>>,
    /// Only one upload runs at a time, so a project is never created twice.
    uploading: tokio::sync::Mutex<()>,
}

/// The three local credentials, each derived from this computer's secret.
pub struct Keys {
    /// For the VS Code extension.
    pub editor: String,
    /// For WakaTime plugins, which need a UUID-shaped key.
    pub wakatime: String,
    /// For the `tandem` command itself.
    pub admin: String,
}

impl Keys {
    pub fn of(store: &Store) -> Self {
        let derived = store.key("wakatime", "v1");
        let uuid = uuid::Builder::from_random_bytes(std::array::from_fn(|i| {
            u8::from_str_radix(&derived[i * 2..i * 2 + 2], 16).expect("hex")
        }))
        .into_uuid();
        Keys {
            editor: store.key("editor", "v1"),
            wakatime: uuid.to_string(),
            admin: store.key("admin", "v1"),
        }
    }
}

/// Compares without stopping at the first difference.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0, |difference, (x, y)| difference | (x ^ y))
            == 0
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
}

/// WakaTime sends `Basic base64(key)`, with or without a trailing colon.
fn waka_key(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    if let Some(basic) = value.strip_prefix("Basic ") {
        let decoded = String::from_utf8(STANDARD.decode(basic.trim()).ok()?).ok()?;
        Some(decoded.split(':').next()?.to_owned())
    } else {
        bearer(headers).map(str::to_owned)
    }
}

fn allowed(app: &App, path: &str, headers: &HeaderMap) -> bool {
    let (expected, given) = if path.starts_with("/api/") {
        (&app.keys.wakatime, waka_key(headers))
    } else if path.starts_with("/admin/") {
        (&app.keys.admin, bearer(headers).map(str::to_owned))
    } else {
        (&app.keys.editor, bearer(headers).map(str::to_owned))
    };
    given.is_some_and(|given| same(&given, expected))
}

async fn guard(State(app): State<Arc<App>>, request: Request, next: Next) -> Response {
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or_default();
    if !app.hosts.iter().any(|h| h == host) {
        return StatusCode::MISDIRECTED_REQUEST.into_response();
    }
    if !allowed(&app, request.uri().path(), request.headers()) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    next.run(request).await
}

/// Runs journal work off the async threads.
async fn journal<T: Send + 'static>(
    app: &Arc<App>,
    work: impl FnOnce(&Store) -> Result<T> + Send + 'static,
) -> Result<T, StatusCode> {
    let app = app.clone();
    tokio::task::spawn_blocking(move || {
        let store = lock(&app.store);
        crate::atomically(&store, || work(&store))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    // The sender keeps its copy and tries again.
    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)
}

async fn editor(
    State(app): State<Arc<App>>,
    method: Method,
    Path(route): Path<String>,
    body: Bytes,
) -> Result<StatusCode, StatusCode> {
    // The extension checks a pasted code with a GET.
    if method == Method::GET {
        return Ok(StatusCode::OK);
    }
    let body: Value = serde_json::from_slice(&body).map_err(|_| StatusCode::BAD_REQUEST)?;
    // Read before waiting for the journal, so it describes this moment.
    let reading = match route.as_str() {
        "presence" | "viewport" | "check" | "task-outcome" => {
            idle_reading(&app).await.ok().map(|r| r.0)
        }
        _ => None,
    };
    journal(&app, move |store| {
        observe::editor(store, &route, &body, reading, now_ms())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The idle reading and where it came from, or why there is none.
async fn idle_reading(app: &App) -> Result<(Reading, &'static str), String> {
    let Some(monitor) = app.idle.clone() else {
        return Err("turned off by setup".into());
    };
    // Some sources run a program or wait for the display server.
    tokio::task::spawn_blocking(move || monitor.read())
        .await
        .map_err(|e| e.to_string())?
}

async fn idle(State(app): State<Arc<App>>) -> Response {
    let value = match idle_reading(&app).await {
        Ok((reading, source)) => json!({
            "idle_ms": reading.idle_ms,
            "proves_input": reading.proves_input,
            "source": source,
        }),
        Err(why) => json!({ "idle_ms": null, "unavailable": why }),
    };
    json_reply(StatusCode::OK, value)
}

async fn heartbeats(
    app: Arc<App>,
    headers: HeaderMap,
    list: Vec<Value>,
) -> Result<usize, StatusCode> {
    let agent = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    journal(&app, move |store| {
        for heartbeat in &list {
            observe::wakatime(store, heartbeat, &agent, now_ms())?;
        }
        Ok(list.len())
    })
    .await
}

fn json_reply(status: StatusCode, value: Value) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "application/json")],
        value.to_string(),
    )
        .into_response()
}

async fn heartbeat(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, StatusCode> {
    let value: Value = serde_json::from_slice(&body).map_err(|_| StatusCode::BAD_REQUEST)?;
    heartbeats(app, headers, vec![value]).await?;
    Ok(json_reply(
        StatusCode::CREATED,
        json!({ "data": { "id": uuid::Uuid::nil() } }),
    ))
}

async fn bulk(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, StatusCode> {
    let list: Vec<Value> = serde_json::from_slice(&body).map_err(|_| StatusCode::BAD_REQUEST)?;
    let count = heartbeats(app, headers, list).await?;
    let one = json!([{ "data": { "id": uuid::Uuid::nil() } }, 201]);
    Ok(json_reply(
        StatusCode::CREATED,
        json!({ "responses": vec![one; count] }),
    ))
}

/// The figure a WakaTime plugin shows in the editor's status bar.
async fn today(State(app): State<Arc<App>>) -> Result<Response, StatusCode> {
    let seconds = journal(&app, |store| report::today_seconds(store, now_ms())).await?;
    Ok(json_reply(
        StatusCode::OK,
        json!({ "data": { "grand_total": {
            "total_seconds": seconds,
            "text": report::hours(seconds * 1000),
        }, "categories": [] } }),
    ))
}

async fn health() -> Response {
    json_reply(
        StatusCode::OK,
        json!({ "recorder": env!("CARGO_PKG_VERSION") }),
    )
}

async fn stop(State(app): State<Arc<App>>) -> StatusCode {
    app.stop.notify_one();
    StatusCode::ACCEPTED
}

/// Sends everything waiting, and reports how many events the server answered for.
async fn drain(app: &App, client: &reqwest::Client) -> Result<(usize, Option<Duration>)> {
    let _only = app.uploading.lock().await;
    let mut total = 0;
    loop {
        match upload::once(&app.store, client).await? {
            Sent::Idle | Sent::Events(0) => return Ok((total, None)),
            Sent::Events(count) => total += count,
            Sent::Wait(time) => return Ok((total, Some(time))),
        }
    }
}

async fn sync(State(app): State<Arc<App>>) -> Response {
    let client = match upload::client() {
        Ok(client) => client,
        Err(error) => {
            return json_reply(
                StatusCode::INTERNAL_SERVER_ERROR,
                json!({ "error": error.to_string() }),
            );
        }
    };
    match drain(&app, &client).await {
        Ok((sent, _)) => json_reply(StatusCode::OK, json!({ "sent": sent })),
        Err(error) => json_reply(
            StatusCode::BAD_GATEWAY,
            json!({ "error": error.to_string() }),
        ),
    }
}

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/v1/{route}", get(editor).post(editor))
        .route("/api/v1/users/current/heartbeats", post(heartbeat))
        .route("/api/v1/users/current/heartbeats.bulk", post(bulk))
        .route("/api/v1/users/current/statusbar/today", get(today))
        .route("/admin/health", get(health))
        .route("/admin/idle", get(idle))
        .route("/admin/sync", post(sync))
        .route("/admin/stop", post(stop))
        .layer(middleware::from_fn_with_state(app.clone(), guard))
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .with_state(app)
}

impl App {
    pub fn new(store: Store, port: u16) -> Arc<Self> {
        // Unreadable settings leave the check on, its stricter side.
        let off = matches!(store.meta("presence_check"), Ok(Some(v)) if v == "off");
        Arc::new(App {
            idle: (!off).then(Arc::default),
            keys: Keys::of(&store),
            hosts: [format!("127.0.0.1:{port}"), format!("localhost:{port}")],
            store: Mutex::new(store),
            stop: Notify::new(),
            uploading: Default::default(),
        })
    }
}

/// Uploads, notes when the computer slept, and prunes the journal, until the daemon stops.
async fn background(app: Arc<App>) -> Result<()> {
    let client = upload::client()?;
    let mut wall = SystemTime::now();
    let mut awake = Instant::now();
    let mut upload_at = Instant::now();
    let mut backoff = UPLOAD_EVERY;
    let mut prune_at = Instant::now();
    loop {
        tokio::time::sleep(Duration::from_secs(5)).await;
        let (before, slept_for) = (wall, awake.elapsed());
        wall = SystemTime::now();
        awake = Instant::now();
        if wall
            .duration_since(before)
            .is_ok_and(|passed| passed > slept_for + SLEPT)
        {
            let at = |time: SystemTime| {
                time.duration_since(SystemTime::UNIX_EPOCH)
                    .map_or(0, |d| d.as_millis() as i64)
            };
            let (from, to) = (at(before), at(wall));
            let _ = journal(&app, move |store| {
                crate::presence(store, "suspend", from)?;
                crate::presence(store, "resume", to)
            })
            .await;
        }
        if Instant::now() >= prune_at {
            prune_at = Instant::now() + Duration::from_secs(3600);
            let _ = journal(&app, |store| Ok(store.prune(now_ms())?)).await;
        }
        if Instant::now() >= upload_at {
            let wait = match drain(&app, &client).await {
                Ok((_, wait)) => {
                    backoff = UPLOAD_EVERY;
                    wait.unwrap_or(UPLOAD_EVERY)
                }
                Err(_) => {
                    backoff = (backoff * 2).min(LONGEST_BACKOFF);
                    backoff
                }
            };
            upload_at = Instant::now() + wait;
        }
    }
}

/// Runs the daemon until asked to stop.
pub async fn serve(store: Store) -> Result<()> {
    let wanted = store
        .meta("port")?
        .and_then(|p| p.parse().ok())
        .unwrap_or(DEFAULT_PORT);
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", wanted))
        .await
        .with_context(|| format!("port {wanted} is in use. Is a recorder already running?"))?;
    let port = listener.local_addr()?.port();
    let state = store.state.clone();
    let app = App::new(store, port);
    // The VS Code extension reads this, so there's no code to copy.
    crate::write_private(
        &state.join("editor.code"),
        &format!("{port}:{}", app.keys.editor),
    )?;
    // Start watching now: some sources only report changes, so they learn nothing until they have run a while.
    let _ = idle_reading(&app).await;
    let worker = tokio::spawn(background(app.clone()));
    let stopping = app.clone();
    axum::serve(listener, router(app))
        .with_graceful_shutdown(async move {
            tokio::select! {
                _ = stopping.stop.notified() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
        })
        .await?;
    worker.abort();
    Ok(())
}
