// SPDX-License-Identifier: AGPL-3.0-only
//! The loopback server the VS Code extension and WakaTime plugins report to, and the daemon's upload loop.
//! Other programs on this computer are untrusted: every route needs a local key, the Host header must name this
//! server. Only the dedicated opt-in T3 route replies to the exact desktop origin.

use crate::idle::{Monitor, Reading};
use crate::lock;
use crate::secrets;
use crate::setup;
use crate::store::Store;
use crate::upload::{self, lock};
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
/// How often tools that appeared since setup are looked for, when the person agreed to that.
const AUTO_CONNECT_EVERY: Duration = Duration::from_secs(300);
/// How often the desktop is asked whether the screen is locked.
const LOCK_EVERY: Duration = Duration::from_secs(2);

pub struct App {
    pub store: Mutex<Store>,
    keys: Keys,
    desktop: Mutex<crate::desktop::Tracker>,
    review_session: uuid::Uuid,
    hosts: [String; 2],
    stop: Notify,
    /// `None` when setup turned the idle check off, as for work over SSH.
    idle: Option<Arc<Monitor>>,
    tmux: Option<Arc<crate::tmux::Monitor>>,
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
pub fn same(a: &str, b: &str) -> bool {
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

const DESKTOP_ROUTE: &str = "/t3/recovery";
const DESKTOP_ORIGIN: &str = "t3code://app";
// A scoped finish with a 240-byte thread ID and delayed submission exceeds 512 bytes.
const MAX_DESKTOP_BODY: usize = 1024;

// T3's production main window strips Origin and Sec-Fetch-* from requests
// to loopback. Recognize only the simple, referrer-free POST our client sends.
// Neither form authenticates the client. Both need the revocable desktop key.
fn desktop_headers(headers: &HeaderMap) -> bool {
    let mut origins = headers.get_all(header::ORIGIN).into_iter();
    if let Some(origin) = origins.next() {
        return origin == DESKTOP_ORIGIN && origins.next().is_none();
    }
    !headers.contains_key(header::REFERER)
        && !headers
            .keys()
            .any(|name| name.as_str().starts_with("sec-fetch-"))
        && headers.get(header::CONTENT_TYPE).is_some_and(|value| {
            value
                .as_bytes()
                .eq_ignore_ascii_case(b"text/plain;charset=UTF-8")
        })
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
    if request.uri().path() == DESKTOP_ROUTE {
        if host != app.hosts[0] || !desktop_headers(request.headers()) {
            return StatusCode::FORBIDDEN.into_response();
        }
    } else if !allowed(&app, request.uri().path(), request.headers()) {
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

async fn desktop(State(app): State<Arc<App>>, body: Bytes) -> Result<Response, StatusCode> {
    // text/plain avoids granting a browser preflight for Authorization or any other route.
    let (key, bytes) = body.split_at_checked(36).ok_or(StatusCode::BAD_REQUEST)?;
    let key = std::str::from_utf8(key)
        .map_err(|_| StatusCode::BAD_REQUEST)?
        .to_owned();
    // A key alone checks consent before the frontend sends any interaction details.
    // Check again in the write transaction in case consent changes in between.
    let headers = [
        (header::ACCESS_CONTROL_ALLOW_ORIGIN, DESKTOP_ORIGIN),
        (header::CACHE_CONTROL, "no-store"),
    ];
    {
        let store = app
            .store
            .try_lock()
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        if !store
            .meta("t3_desktop")
            .ok()
            .flatten()
            .is_some_and(|k| same(&key, &k))
        {
            return Err(StatusCode::UNAUTHORIZED);
        }
        if bytes.is_empty() {
            if crate::desktop::epoch(&store).ok().flatten().is_none() {
                return Err(StatusCode::FORBIDDEN);
            }
            app.desktop
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .pane_seen = Some(Instant::now());
            let mut response = (StatusCode::NO_CONTENT, headers).into_response();
            let headers = response.headers_mut();
            if store.meta("t3_scope").ok().flatten().is_some() {
                headers.insert("x-tandem-scope", "1".parse().unwrap());
                headers.insert(
                    "access-control-expose-headers",
                    "x-tandem-scope".parse().unwrap(),
                );
            }
            return Ok(response);
        }
    }
    let probe = crate::recovery::Probe::parse(bytes).ok_or(StatusCode::BAD_REQUEST)?;
    let reading = idle_reading(&app).await.ok().map(|r| r.0);
    let receiver = app.clone();
    let result = journal(&app, move |store| {
        if !store.meta("t3_desktop")?.is_some_and(|k| same(&key, &k)) {
            return Ok(None);
        }
        let Some(focus) = receiver
            .desktop
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .focus()
        else {
            return Ok(Some(crate::native::Reply::Skipped("foreground")));
        };
        probe
            .record_at(store, reading, now_ms(), Some(focus))
            .map(Some)
    })
    .await?
    .ok_or(StatusCode::UNAUTHORIZED)?;
    app.desktop
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .note(&result);
    Ok((headers, axum::Json(result.json())).into_response())
}

/// Local preflight only. Do not discover projects or journal the path.
async fn review_binding(State(app): State<Arc<App>>, body: Bytes) -> Result<Response, StatusCode> {
    let body: Value = serde_json::from_slice(&body).map_err(|_| StatusCode::BAD_REQUEST)?;
    let path = |k: &str| {
        body[k]
            .as_str()
            .and_then(crate::projects::resolve)
            .ok_or(StatusCode::UNPROCESSABLE_ENTITY)
    };
    let file = path("file")?;
    let folder = path("folder")?;
    if !file.is_file() || !file.starts_with(&folder) {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let session = app.review_session;
    journal(&app, move |store| {
        if store.paused()? || crate::lock::open_since(store)?.is_some() {
            return Ok(StatusCode::CONFLICT.into_response());
        }
        let known = store.projects()?;
        let project = known.iter().find(|p| file.starts_with(&p.root));
        let Some(project) = project.filter(|p| p.root == folder) else {
            return Ok(StatusCode::UNPROCESSABLE_ENTITY.into_response());
        };
        if crate::projects::excluded(file.strip_prefix(&folder)?)
            || crate::projects::git_root(&file, &store.home).is_some_and(|root| root != folder)
        {
            return Ok(StatusCode::UNPROCESSABLE_ENTITY.into_response());
        }
        let epoch = store
            .meta("review_epoch")?
            .context("review epoch missing")?;
        let binding = store.hash(
            "review-binding",
            &format!("{session}:{}:{epoch}", project.id),
        );
        Ok(([("x-tandem-binding", binding)], ()).into_response())
    })
    .await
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
    if route == "roo" {
        journal(&app, move |store| {
            observe::hook(store, "roo", &body, None, now_ms())
        })
        .await?;
        return Ok(StatusCode::NO_CONTENT);
    }
    // Read before waiting for the journal, so it describes this moment.
    let reading = match route.as_str() {
        "hand-edit" => None,
        _ => idle_reading(&app).await.ok().map(|r| r.0),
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

async fn idle(State(app): State<Arc<App>>, method: Method, headers: HeaderMap) -> Response {
    let reading = if let Some(monitor) = &app.tmux {
        match headers
            .get(crate::tmux::HEADER)
            .and_then(|v| v.to_str().ok())
        {
            Some(id) => monitor
                .read(id, method == Method::POST)
                .await
                .map(|r| (r, "tmux")),
            None => None,
        }
        .ok_or_else(|| "no matching active tmux pane".to_owned())
    } else {
        idle_reading(&app).await
    };
    let value = match reading {
        Ok((reading, source)) => json!({
            "idle_ms": reading.idle_ms,
            "proves_input": reading.proves_input,
            "lately": reading.lately,
            "source": source,
            "t3": app.desktop.lock().unwrap_or_else(|e| e.into_inner()).status(),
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
    let reading = idle_reading(&app).await.ok().map(|r| r.0);
    journal(&app, move |store| {
        for heartbeat in &list {
            observe::wakatime(store, heartbeat, &agent, reading, now_ms())?;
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
        json!({ "recorder": crate::release_version() }),
    )
}

async fn stop(State(app): State<Arc<App>>) -> StatusCode {
    app.stop.notify_one();
    StatusCode::ACCEPTED
}

/// Sends everything waiting. Only one drain runs at a time.
async fn drain(app: &App, client: &reqwest::Client) -> Result<(usize, Option<Duration>)> {
    let _only = app.uploading.lock().await;
    upload::drain(&app.store, client).await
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
        .route(
            DESKTOP_ROUTE,
            post(desktop).layer(DefaultBodyLimit::max(MAX_DESKTOP_BODY)),
        )
        .route("/v1/review-binding", post(review_binding))
        .route("/v1/{route}", get(editor).post(editor))
        .route("/api/v1/users/current/heartbeats", post(heartbeat))
        .route("/api/v1/users/current/heartbeats.bulk", post(bulk))
        .route("/api/v1/users/current/statusbar/today", get(today))
        .route("/admin/health", get(health))
        .route("/admin/idle", get(idle).post(idle))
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
            tmux: (cfg!(unix)
                && off
                && matches!(store.meta("tmux_timing"), Ok(Some(v)) if v == "on"))
            .then(Arc::default),
            keys: Keys::of(&store),
            desktop: Default::default(),
            review_session: uuid::Uuid::new_v4(),
            hosts: [format!("127.0.0.1:{port}"), format!("localhost:{port}")],
            store: Mutex::new(store),
            stop: Notify::new(),
            uploading: Default::default(),
        })
    }
}

/// Uploads, notes when the computer slept, and prunes the journal, until the daemon stops.
async fn background(app: Arc<App>, context: setup::Context) -> Result<()> {
    // A key from before the system credential store moves into it now, not on the first upload. Not inside
    // `journal`, because moving the key clears the journal's free pages, which SQLite won't do in a transaction.
    let keyed = app.clone();
    let _ =
        tokio::task::spawn_blocking(move || secrets::load(&upload::lock(&keyed.store)).map(drop))
            .await;
    let client = upload::client()?;
    connect_new_tools(&app, &context).await;
    let mut auto_at = Instant::now() + AUTO_CONNECT_EVERY;
    let mut wall = SystemTime::now();
    let mut awake = Instant::now();
    let mut upload_at = Instant::now();
    let mut backoff = UPLOAD_EVERY;
    let mut prune_at = Instant::now();
    let mut scanner = crate::feeds::Scanner::default();
    loop {
        let scan_ctx = context.clone();
        let scan_app = app.clone();
        scanner = tokio::task::spawn_blocking(move || {
            let epoch = {
                let store = lock(&scan_app.store);
                if store.paused().unwrap_or(true) {
                    None
                } else {
                    store.meta("review_epoch").ok().flatten()
                }
            };
            scanner.scan(&scan_ctx, epoch, now_ms());
            if scanner.has_reports() {
                let store = lock(&scan_app.store);
                let _ = crate::atomically(&store, || scanner.save(&scan_ctx, &store, now_ms()));
            }
            scanner
        })
        .await
        .unwrap_or_default();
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
                crate::recovery::invalidate(store)?;
                crate::presence(store, "suspend", from)?;
                crate::presence(store, "resume", to)
            })
            .await;
        }
        // A pause set to last a while ends by itself.
        let _ = journal(&app, |store| crate::pause::tick(store, now_ms())).await;
        if Instant::now() >= auto_at {
            auto_at = Instant::now() + AUTO_CONNECT_EVERY;
            connect_new_tools(&app, &context).await;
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

/// Connects tools that turned up since setup, if the person agreed. Journal reads and writes happen in short steps, so
/// an install that takes a while never holds up a hook.
async fn connect_new_tools(app: &Arc<App>, context: &setup::Context) {
    let ask = context.clone();
    let Ok(due) = journal(app, move |store| setup::due(store, &ask)).await else {
        return;
    };
    for tool in due {
        let mut work = context.clone();
        let decision =
            tokio::task::spawn_blocking(move || setup::connect_by_itself(&mut work, tool))
                .await
                .unwrap_or_else(|_| "left".to_owned());
        let _ = journal(app, move |store| {
            setup::record(store, tool, &decision)?;
            Ok(())
        })
        .await;
    }
}

/// Asks the desktop whether the screen is locked, every two seconds, and records each change. A missed change is
/// corrected by the next answer, and a person's activity ends a lock that was never seen to end.
async fn watch_lock(app: Arc<App>) {
    let mut session: Option<lock::Session> = None;
    let mut every = tokio::time::interval(LOCK_EVERY);
    loop {
        every.tick().await;
        let taken = session.take();
        let (kept, reading) = tokio::task::spawn_blocking(move || {
            let mut session = match taken {
                Some(session) => session,
                None => match lock::Session::open() {
                    Ok(session) => session,
                    Err(why) => return (None, Err(why)),
                },
            };
            let reading = session.locked();
            // A failed session is opened again next time, so a bus that comes back is used.
            (reading.is_ok().then_some(session), reading)
        })
        .await
        .unwrap_or((None, Err("the lock check stopped".into())));
        session = kept;
        let at = now_ms();
        let _ = journal(&app, move |store| lock::observe(store, reading, at)).await;
    }
}

/// Returns true only for a handover to a newly installed release.
pub async fn serve(store: Store, mut context: setup::Context) -> Result<bool> {
    let wanted = store
        .meta("port")?
        .and_then(|p| p.parse().ok())
        .unwrap_or(DEFAULT_PORT);
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", wanted))
        .await
        .with_context(|| format!("port {wanted} is in use. Is a recorder already running?"))?;
    let port = listener.local_addr()?.port();
    context.port = port;
    let state = store.state.clone();
    crate::recovery::invalidate(&store)?;
    let app = App::new(store, port);
    context.remote = app.idle.is_none();
    // The VS Code extension reads this, so there's no code to copy.
    crate::write_private(
        &state.join("editor.code"),
        &format!("{port}:{}", app.keys.editor),
    )?;
    // Start watching now: some sources only report changes, so they learn nothing until they have run a while.
    let _ = idle_reading(&app).await;
    if let Some(monitor) = &app.idle {
        let (asking, telling, observing) = (app.clone(), app.clone(), app.clone());
        monitor.watch(
            move || matches!(lock(&asking.store).meta("window_check"), Ok(Some(v)) if v == "on"),
            move |report| {
                let store = lock(&telling.store);
                let _ = crate::atomically(&store, || observe::stay(&store, report));
            },
            move |input| {
                if let Ok(store) = observing.store.try_lock() {
                    let mut tracker = observing.desktop.lock().unwrap_or_else(|e| e.into_inner());
                    if tracker.tick(&store, input, now_ms()).is_err() {
                        *tracker = Default::default();
                    }
                }
            },
        );
    }
    let remote = app
        .tmux
        .as_ref()
        .map(|tmux| tokio::spawn(tmux.clone().watch()));
    let worker = tokio::spawn(background(app.clone(), context.clone()));
    let locks = tokio::spawn(watch_lock(app.clone()));
    let stopping = app.clone();
    let (restart, mut updated) = tokio::sync::oneshot::channel();
    axum::serve(listener, router(app))
        .with_graceful_shutdown(async move {
            tokio::select! {
                _ = stopping.stop.notified() => {}
                _ = crate::update::watch(&stopping, &context) => { let _ = restart.send(()); }
                _ = tokio::signal::ctrl_c() => {}
            }
        })
        .await?;
    worker.abort();
    locks.abort();
    if let Some(remote) = remote {
        remote.abort();
    }
    Ok(updated.try_recv().is_ok())
}

#[tokio::test]
async fn review_binding_expires_after_pause_remap_and_daemon_restart() {
    let root = std::env::temp_dir().join(format!("tandem-binding-{}", uuid::Uuid::new_v4()));
    let workspace = root.join("home/project");
    std::fs::create_dir_all(&workspace).unwrap();
    let workspace = workspace.canonicalize().unwrap();
    let file = workspace.join("file.rs");
    std::fs::write(&file, "").unwrap();
    let open = || Store::open(&root.join("state"), &root.join("home")).unwrap();
    let store = open();
    store.add_project(&workspace).unwrap();
    let app = App::new(store, 8765);
    let body = Bytes::from(json!({"file":file,"folder":workspace}).to_string());
    let get = |app: Arc<App>| review_binding(State(app), body.clone());
    let id = |response: Response| response.headers()["x-tandem-binding"].clone();
    let first = id(get(app.clone()).await.unwrap());
    assert_eq!(first, id(get(app.clone()).await.unwrap()));
    open().set_meta("paused", Some("1")).unwrap();
    assert_eq!(
        get(app.clone()).await.unwrap().status(),
        StatusCode::CONFLICT
    );
    open().set_meta("paused", None).unwrap();
    let resumed = id(get(app.clone()).await.unwrap());
    assert_ne!(first, resumed);
    crate::lock::set(&open(), true, 10).unwrap();
    assert_eq!(
        get(app.clone()).await.unwrap().status(),
        StatusCode::CONFLICT
    );
    crate::lock::set(&open(), false, 20).unwrap();
    let unlocked = id(get(app.clone()).await.unwrap());
    assert_ne!(resumed, unlocked);
    open()
        .db
        .execute_batch(
            "UPDATE projects SET server_id='different'; UPDATE projects SET server_id=NULL;",
        )
        .unwrap();
    let remapped = id(get(app.clone()).await.unwrap());
    assert_ne!(unlocked, remapped);
    drop(app);
    assert_ne!(remapped, id(get(App::new(open(), 8765)).await.unwrap()));
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn desktop_accepts_t3_production_headers_and_requires_its_own_grant() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), dir.path()).unwrap();
    crate::recovery::consent(&store, true).unwrap();
    crate::desktop::allow(&store).unwrap();
    let key = store.meta("t3_desktop").unwrap().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = App::new(store, port);
    let routes = router(app.clone());
    let task = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
    let _ = rustls::crypto::ring::default_provider().install_default();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let send = |origin: &str, key: &str, path: &str| {
        client
            .post(format!("http://127.0.0.1:{port}{path}"))
            .header("origin", origin)
            .body(format!(
                r#"{key}{{"v":1,"type":"recovery","kind":"reply","at":1}}"#
            ))
            .send()
    };
    for origin in [
        "null",
        "https://t3code",
        "t3code://app.evil",
        "http://localhost",
    ] {
        let r = send(origin, &key, DESKTOP_ROUTE).await.unwrap();
        assert_eq!(r.status(), StatusCode::FORBIDDEN);
        assert!(
            !r.headers()
                .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN)
        );
    }
    assert_eq!(
        send(
            DESKTOP_ORIGIN,
            &uuid::Uuid::new_v4().to_string(),
            DESKTOP_ROUTE
        )
        .await
        .unwrap()
        .status(),
        StatusCode::UNAUTHORIZED
    );
    // The production T3 main window removes Origin and Sec-Fetch-* on loopback.
    let production = || {
        client
            .post(format!("http://127.0.0.1:{port}{DESKTOP_ROUTE}"))
            .header("content-type", "text/plain;charset=UTF-8")
            .body(key.clone())
    };
    let r = production().send().await.unwrap();
    assert_eq!(r.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        r.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
        DESKTOP_ORIGIN
    );
    for (name, value) in [
        ("origin", "null"),
        ("origin", "https://example.org"),
        ("sec-fetch-site", "cross-site"),
        ("referer", "https://example.org/"),
    ] {
        assert_eq!(
            production()
                .header(name, value)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
    }
    assert_eq!(
        production()
            .body(uuid::Uuid::new_v4().to_string())
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let check = || {
        client
            .post(format!("http://127.0.0.1:{port}{DESKTOP_ROUTE}"))
            .header("origin", DESKTOP_ORIGIN)
            .body(key.clone())
            .send()
    };
    assert_eq!(check().await.unwrap().status(), StatusCode::NO_CONTENT);
    let r = send(DESKTOP_ORIGIN, &key, DESKTOP_ROUTE).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(
        r.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
        DESKTOP_ORIGIN
    );
    assert!(r.text().await.unwrap().contains("foreground"));
    // A scoped receipt carries the capability, a full-length thread ID and a
    // binding. With no foreground fixture it should reach the same guard.
    let receipt = json!({
        "v":1, "type":"recovery", "kind":"compose", "at":1_800_000_000_000_i64,
        "target":{"thread":format!("thread:{}", "a".repeat(233)),
            "subject":uuid::Uuid::new_v4(), "environment":uuid::Uuid::new_v4()},
        "finish":{"token":"a".repeat(64), "elapsed_ms":15000, "active_ms":10000,
            "submitted_ms":1_800_000_020_000_i64, "link_only":true}
    });
    let mut body = format!("{key}{receipt}").into_bytes();
    let r = production().body(body.clone()).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert!(r.text().await.unwrap().contains("foreground"));
    body.resize(MAX_DESKTOP_BODY + 1, b' ');
    assert_eq!(
        production().body(body).send().await.unwrap().status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );
    assert_eq!(
        client
            .post(format!("http://127.0.0.1:{port}/admin/stop"))
            .bearer_auth(&key)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    crate::recovery::consent(&lock(&app.store), false).unwrap();
    assert_eq!(check().await.unwrap().status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        production().send().await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        send(DESKTOP_ORIGIN, &key, DESKTOP_ROUTE)
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    task.abort();
}
