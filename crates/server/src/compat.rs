// SPDX-License-Identifier: AGPL-3.0-only
//! A WakaTime-compatible endpoint, so any editor with a WakaTime plugin works by pointing `api_url` here, the same
//! way Hackatime is set up. Heartbeats become Tandem's weakest evidence ("an editor heartbeat doesn't say who
//! typed"). File paths, branches, line numbers and cursor positions are dropped before anything is stored. The
//! status bar shows Tandem's own published figure, never a heartbeat sum.

use crate::AppState;
use crate::auth::{self, Caller};
use crate::error::{Problem, Result};
use crate::{ingest, reconcile, time};
use axum::Json;
use axum::extract::{FromRequestParts, Path, Query, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode, header};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{Postgres, Row, Transaction};
use std::collections::BTreeMap;
use tandem_engine::{DAY_MS, Span};
use tandem_events::Event;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

pub const BASE: &str = "/api/compat/wakatime/v1";
const MAX_HEARTBEATS: usize = 200;
/// How far back a read reaches when the client sends no start date.
const DEFAULT_DAYS: i64 = 7;

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct KeyRequest {
    /// Such as "Laptop editors".
    pub label: String,
}

#[derive(Serialize, ToSchema)]
pub struct Key {
    pub device_id: Uuid,
    /// Shown once. WakaTime plugins require this UUID shape. It can only send heartbeats and read today's total.
    pub api_key: String,
    pub api_url: String,
}

/// The same routes under the addresses people already have in their settings: Hackatime's
/// `/api/hackatime/v1` and WakaTime's own `/api/v1` shape under `/api/wakatime/v1`, so moving over from either is
/// one `api_url` line. They are not listed in the OpenAPI document, which names the one canonical base.
pub fn aliases() -> axum::Router<AppState> {
    use axum::routing::{get, post};
    let mut router = axum::Router::new();
    for base in ["/api/hackatime/v1", "/api/wakatime/v1"] {
        let at = |rest: &str| format!("{base}/users/current{rest}");
        router = router
            .route(&at("/heartbeats"), post(heartbeat).get(day_heartbeats))
            .route(&at("/heartbeats.bulk"), post(bulk))
            .route(&at("/statusbar/today"), get(today))
            .route(&at(""), get(this_user))
            .route(&at("/summaries"), get(day_summaries))
            .route(&at("/projects"), get(project_totals))
            .route(&at("/stats/{category}"), get(category_stats))
            .route(&at("/durations"), get(day_durations))
            .route(&at("/all_time_since_today"), get(lifetime_total));
    }
    router
}

/// Creates a key for WakaTime plugins. It appears with your devices and is revoked the same way.
#[utoipa::path(post, path = "/api/v1/devices/wakatime-keys", tag = "devices", request_body = KeyRequest,
    responses((status = 201, body = Key)), security(("session" = [])))]
pub async fn create_key(
    State(state): State<AppState>,
    caller: Caller,
    Json(request): Json<KeyRequest>,
) -> Result<(StatusCode, Json<Key>)> {
    let user = caller.member()?;
    let label = crate::accounts::name(&request.label, "key name")?;
    let (device_id, api_key) = (Uuid::new_v4(), Uuid::new_v4().to_string());
    sqlx::query("INSERT INTO devices (id, user_id, label, platform, token_digest) VALUES ($1, $2, $3, 'wakatime', $4)")
        .bind(device_id)
        .bind(user)
        .bind(label)
        .bind(auth::digest(&api_key))
        .execute(&state.db)
        .await?;
    let api_url = format!("{}{BASE}", state.config.public_origin());
    Ok((
        StatusCode::CREATED,
        Json(Key {
            device_id,
            api_key,
            api_url,
        }),
    ))
}

/// A WakaTime key, sent as `Basic base64(key)` (WakaTime) or `Bearer key`.
pub struct WakaKey {
    user: Uuid,
    device: Uuid,
}

fn key_from(headers: &HeaderMap) -> Option<Uuid> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let key = if let Some(basic) = value.strip_prefix("Basic ") {
        let decoded = String::from_utf8(STANDARD.decode(basic.trim()).ok()?).ok()?;
        decoded.split(':').next()?.to_owned()
    } else {
        value.strip_prefix("Bearer ")?.to_owned()
    };
    Uuid::parse_str(key.trim().trim_start_matches("waka_")).ok()
}

impl FromRequestParts<AppState> for WakaKey {
    type Rejection = Problem;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self> {
        let key = key_from(&parts.headers).ok_or_else(Problem::unauthorized)?;
        let row = sqlx::query(
            "UPDATE devices SET last_seen_at = now() WHERE token_digest = $1 AND platform = 'wakatime' AND revoked_at IS NULL
             RETURNING id, user_id",
        )
        .bind(auth::digest(&key.to_string()))
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(Problem::unauthorized)?;
        Ok(WakaKey {
            user: row.get("user_id"),
            device: row.get("id"),
        })
    }
}

/// The fields Tandem reads. Everything else, including `entity` (a file path), is ignored and never stored.
#[derive(Deserialize, Default)]
pub struct Heartbeat {
    time: f64,
    project: Option<String>,
    alternate_project: Option<String>,
    language: Option<String>,
    category: Option<String>,
    is_write: Option<bool>,
}

/// The editor name from a WakaTime user agent such as `wakatime/v1.90 (linux) go1.22 vscode/1.99 vscode-wakatime/25`.
fn editor(headers: &HeaderMap) -> Option<String> {
    let agent = headers.get(header::USER_AGENT)?.to_str().ok()?;
    let name = agent
        .split_whitespace()
        .rev()
        .find_map(|part| part.split('/').next()?.strip_suffix("-wakatime"))?
        .to_ascii_lowercase();
    (!name.is_empty()
        && name.len() <= 48
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
    .then_some(name)
}

/// The last segment, so a plugin that sends a folder path as the project name doesn't store the path.
fn project_name(heartbeat: &Heartbeat) -> Option<String> {
    let raw = [&heartbeat.project, &heartbeat.alternate_project]
        .into_iter()
        .flatten()
        .find(|n| !n.trim().is_empty())?;
    let last = raw
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()?
        .trim();
    let name: String = last.chars().filter(|c| !c.is_control()).take(80).collect();
    (!name.is_empty() && name != "." && name != "..").then_some(name)
}

async fn project_id(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    name: &str,
) -> Result<std::result::Result<Uuid, &'static str>> {
    let found: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM projects WHERE user_id = $1 AND lower(name) = lower($2)
         ORDER BY archived_at IS NOT NULL, created_at LIMIT 1",
    )
    .bind(user)
    .bind(name)
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(id) = found {
        return Ok(Ok(id));
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM projects WHERE user_id = $1")
        .bind(user)
        .fetch_one(&mut **tx)
        .await?;
    if count >= crate::accounts::MAX_PROJECTS {
        return Ok(Err("the account already has 500 projects"));
    }
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO projects (id, user_id, name) VALUES ($1, $2, $3)")
        .bind(id)
        .bind(user)
        .bind(name)
        .execute(&mut **tx)
        .await?;
    Ok(Ok(id))
}

/// A content-derived ID, so a plugin resending its offline queue adds nothing twice. Only stored fields feed it.
fn event_id(device: Uuid, parts: &Value) -> Uuid {
    let mut hash = Sha256::new();
    hash.update(device.as_bytes());
    hash.update(parts.to_string().as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&hash.finalize()[..16]);
    uuid::Builder::from_custom_bytes(bytes).into_uuid()
}

fn envelope(device: Uuid, project: Uuid, at: i64, payload: Value, version: &str) -> Value {
    let id = event_id(device, &json!([project, at, payload]));
    json!({
        "schema_version": 1, "event_id": id, "device_id": device, "boot_id": Uuid::nil(),
        "source_id": "wakatime", "source_version": version, "sequence": at.max(0), "event_type": "editor.heartbeat",
        "actor": "unknown", "actor_basis": "unknown", "project_id": project, "project_basis": "workspace",
        "occurred_at_ms": at, "payload": payload,
    })
}

enum Fate {
    Stored(Uuid),
    /// Recognised, and deliberately not stored.
    Skipped(&'static str),
    Rejected(String),
}

async fn accept(
    state: &AppState,
    key: &WakaKey,
    headers: &HeaderMap,
    heartbeats: Vec<Value>,
) -> Result<Vec<Fate>> {
    let now = chrono::Utc::now().timestamp_millis();
    let tolerance = state.config.policy.evidence.clock_tolerance_ms;
    let editor = editor(headers);
    let mut tx = state.db.begin().await?;
    // One batch per member at a time, so two plugins can't each create the same new project.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('wakatime:' || $1, 0))")
        .bind(key.user.to_string())
        .execute(&mut *tx)
        .await?;
    ingest::lock_device(&mut tx, key.user, key.device).await?;
    let mut fates = Vec::with_capacity(heartbeats.len());
    let mut events = Vec::new();
    for value in heartbeats {
        let Ok(heartbeat) = serde_json::from_value::<Heartbeat>(value) else {
            fates.push(Fate::Rejected("a heartbeat needs a numeric time".into()));
            continue;
        };
        // WakaTime marks an assistant's writes this way. They aren't the member's activity.
        if heartbeat.category.as_deref() == Some("ai coding") {
            fates.push(Fate::Skipped("AI coding isn't your own activity"));
            continue;
        }
        let at = (heartbeat.time * 1000.0) as i64;
        if !heartbeat.time.is_finite() || at > now + tolerance || at < now - ingest::BACKFILL_MS {
            fates.push(Fate::Rejected("outside the 30-day window".into()));
            continue;
        }
        let Some(name) = project_name(&heartbeat) else {
            fates.push(Fate::Skipped("no project"));
            continue;
        };
        let project = match project_id(&mut tx, key.user, &name).await? {
            Ok(id) => id,
            Err(reason) => {
                fates.push(Fate::Rejected(reason.into()));
                continue;
            }
        };
        let mut payload = json!({"write": heartbeat.is_write.unwrap_or(false)});
        if let Some(editor) = &editor {
            payload["editor"] = json!(editor);
        }
        let category = match heartbeat.category.as_deref() {
            Some("coding") => Some("coding"),
            Some("debugging") => Some("debugging"),
            Some("building") => Some("building"),
            Some("designing") => Some("designing"),
            Some("browsing" | "researching") => Some("browsing"),
            Some("writing docs" | "writing tests") => Some("writing"),
            Some("code reviewing") => Some("reviewing"),
            Some(_) => Some("other"),
            None => None,
        };
        if let Some(category) = category {
            payload["category"] = json!(category);
        }
        let plain = envelope(key.device, project, at, payload.clone(), "wakatime-compat");
        let mut parsed = Event::parse(&plain);
        if let Some(language) = heartbeat.language.as_deref().filter(|l| !l.is_empty()) {
            let mut with = payload;
            with["language"] = json!(language);
            // A language name that isn't a plain label is dropped rather than failing the heartbeat.
            if let Ok(event) =
                Event::parse(&envelope(key.device, project, at, with, "wakatime-compat"))
            {
                parsed = Ok(event);
            }
        }
        let event = match parsed {
            Ok(event) => event,
            Err(reason) => {
                fates.push(Fate::Rejected(reason.to_string()));
                continue;
            }
        };
        fates.push(Fate::Stored(event.envelope.event_id));
        events.push(event);
    }
    let stored = ingest::store(
        &mut tx,
        key.user,
        key.device,
        &events.iter().collect::<Vec<_>>(),
        ingest::Channel::WakatimeCompat,
    )
    .await?
    .contains(&ingest::Stored::New);
    if stored {
        reconcile::mark_dirty(state, &mut tx, key.user).await?;
    }
    tx.commit().await?;
    Ok(fates)
}

fn reply(fate: &Fate) -> (Value, u16) {
    match fate {
        Fate::Stored(id) => (json!({"data": {"id": id}}), 201),
        // Accepted as far as the plugin is concerned, so it doesn't retry forever.
        Fate::Skipped(why) => (json!({"data": {"id": Uuid::nil()}, "note": why}), 202),
        Fate::Rejected(why) => (json!({"error": why}), 400),
    }
}

#[utoipa::path(post, path = "/api/compat/wakatime/v1/users/current/heartbeats", tag = "compat",
    request_body = Object, responses((status = 201)), security(("wakatime" = [])))]
pub async fn heartbeat(
    State(state): State<AppState>,
    key: WakaKey,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>)> {
    let fates = accept(&state, &key, &headers, vec![body]).await?;
    let (value, status) = reply(&fates[0]);
    Ok((
        StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST),
        Json(value),
    ))
}

#[utoipa::path(post, path = "/api/compat/wakatime/v1/users/current/heartbeats.bulk", tag = "compat",
    request_body = Vec<Object>, responses((status = 201)), security(("wakatime" = [])))]
pub async fn bulk(
    State(state): State<AppState>,
    key: WakaKey,
    headers: HeaderMap,
    Json(body): Json<Vec<Value>>,
) -> Result<(StatusCode, Json<Value>)> {
    if body.is_empty() || body.len() > MAX_HEARTBEATS {
        return Err(Problem::bad_request(format!(
            "Send 1 to {MAX_HEARTBEATS} heartbeats."
        )));
    }
    let fates = accept(&state, &key, &headers, body).await?;
    let responses: Vec<(Value, u16)> = fates.iter().map(reply).collect();
    Ok((StatusCode::CREATED, Json(json!({ "responses": responses }))))
}

fn spoken(seconds: i64) -> String {
    let (hours, minutes) = (seconds / 3600, seconds % 3600 / 60);
    let unit = |n: i64, word: &str| format!("{n} {word}{}", if n == 1 { "" } else { "s" });
    match hours {
        0 => unit(minutes, "min"),
        _ => format!("{} {}", unit(hours, "hr"), unit(minutes, "min")),
    }
}

/// A lifetime total is read in days, which one day's figure never is.
fn spoken_lifetime(seconds: i64) -> String {
    let unit = |n: i64, word: &str| format!("{n} {word}{}", if n == 1 { "" } else { "s" });
    match seconds / 86_400 {
        0 => spoken(seconds),
        days => format!("{} {}", unit(days, "day"), spoken(seconds % 86_400)),
    }
}

/// Today's published total (UTC day), in the shape `wakatime-cli --today` reads.
#[utoipa::path(get, path = "/api/compat/wakatime/v1/users/current/statusbar/today", tag = "compat",
    responses((status = 200, body = Object)), security(("wakatime" = [])))]
pub async fn today(State(state): State<AppState>, key: WakaKey) -> Result<Json<Value>> {
    let start = chrono::Utc::now().timestamp_millis().div_euclid(86_400_000) * 86_400_000;
    let ledger = time::current(&state, key.user, &state.config.policy.id, None).await?;
    let seconds: i64 = time::credit(
        &state,
        key.user,
        &ledger,
        None,
        tandem_engine::Span::new(start, start + 86_400_000),
    )
    .await?
    .values()
    .sum::<i64>()
        / 1000;
    Ok(Json(json!({
        "data": {
            "grand_total": {"total_seconds": seconds, "hours": seconds / 3600, "minutes": seconds % 3600 / 60, "text": spoken(seconds)},
            "categories": [],
        },
        "cached_at": chrono::Utc::now(),
    })))
}

/// A WakaTime read window: whole UTC days, with the last one counted.
struct DayRange {
    /// UTC midnight before the first day counted.
    start: i64,
    /// UTC midnight after the last day counted.
    end: i64,
}

impl DayRange {
    fn span(&self) -> Span {
        Span::new(self.start, self.end)
    }

    fn days(&self) -> i64 {
        (self.end - self.start) / DAY_MS
    }

    fn date(&self, at: i64) -> String {
        time::rfc3339(at)[..10].to_owned()
    }

    /// The range as a client reads it back: first day counted, then last day counted.
    fn bounds(&self) -> (String, String) {
        (self.date(self.start), self.date(self.end - DAY_MS))
    }
}

/// One day's counted seconds for one project, named the way the member named it.
struct Slice {
    date: String,
    project: Uuid,
    name: String,
    seconds: i64,
}

/// WakaTime's date parameters are `YYYY-MM-DD`, and clients that send timestamps are truncated to their UTC day.
fn day_ms(value: &str, param: &str) -> Result<i64> {
    let text = value.trim();
    let date = chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d")
        .ok()
        .or_else(|| {
            text.get(..10)
                .and_then(|head| chrono::NaiveDate::parse_from_str(head, "%Y-%m-%d").ok())
        });
    date.and_then(|date| date.and_hms_opt(0, 0, 0))
        .map(|midnight| midnight.and_utc().timestamp_millis())
        .ok_or_else(|| {
            Problem::bad_request(format!("`{param}` must be a UTC date such as 2026-12-01."))
        })
}

/// `[from, to + one day)`. Neither end is required, and a missing end means today, the way these endpoints default to
/// the last week.
fn day_range(from: Option<&str>, to: Option<&str>, now_ms: i64) -> Result<DayRange> {
    let today = now_ms.div_euclid(DAY_MS) * DAY_MS;
    let end = match to {
        Some(value) => day_ms(value, "to")?
            .checked_add(DAY_MS)
            .ok_or_else(|| Problem::bad_request("That range runs past the last computable day."))?,
        None => today + DAY_MS,
    };
    let start = match from {
        Some(value) => day_ms(value, "from")?,
        None => end - DEFAULT_DAYS * DAY_MS,
    };
    if end <= start {
        return Err(Problem::bad_request(
            "`to` is the last day counted, so it can't be before `from`.",
        ));
    }
    if end - start > time::MAX_WINDOW_MS {
        return Err(Problem::bad_request(format!(
            "A read covers at most {} days.",
            time::MAX_WINDOW_MS / DAY_MS
        )));
    }
    Ok(DayRange { start, end })
}

/// Share of a total, to two decimals, so a client's bars add up without claiming more precision than whole seconds
/// carry.
fn percent(part: i64, whole: i64) -> f64 {
    if whole <= 0 {
        0.0
    } else {
        ((part as f64) * 10_000.0 / (whole as f64)).round() / 100.0
    }
}

/// The member's projects by id, in the order a client reads them.
async fn project_names(state: &AppState, user: Uuid) -> Result<BTreeMap<Uuid, String>> {
    let rows: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT id, name FROM projects WHERE user_id = $1 ORDER BY name, id")
            .bind(user)
            .fetch_all(&state.db)
            .await?;
    Ok(rows.into_iter().collect())
}

/// The ids whose project name is `only`, ignoring case, or every project when no name was sent.
fn matching(names: &BTreeMap<Uuid, String>, only: Option<&str>) -> Vec<Uuid> {
    match only.map(str::trim).filter(|p| !p.is_empty()) {
        Some(wanted) => names
            .iter()
            .filter(|(_, name)| name.eq_ignore_ascii_case(wanted))
            .map(|(id, _)| *id)
            .collect(),
        None => names.keys().copied().collect(),
    }
}

/// The published ledger for a window, split by UTC day and project. Every read shape below comes from this, so a
/// dashboard's numbers match the status bar and `GET /api/v1/time` for the same days.
async fn counted(
    state: &AppState,
    user: Uuid,
    range: &DayRange,
    project: Option<&str>,
) -> Result<Vec<Slice>> {
    let names = project_names(state, user).await?;
    let wanted = matching(&names, project);
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    let ledger = time::current(state, user, &state.config.policy.id, None).await?;
    let mut slices = time::daily(state, user, &ledger, &wanted, range.span())
        .await?
        .into_iter()
        .filter_map(|day| {
            let name = names.get(&day.project_id)?.clone();
            Some(Slice {
                date: day.date,
                project: day.project_id,
                name,
                seconds: day.total_seconds,
            })
        })
        .collect::<Vec<_>>();
    slices.sort_by(|a, b| (&a.date, &a.name).cmp(&(&b.date, &b.name)));
    Ok(slices)
}

fn project_entry(slice: &Slice, whole: i64) -> Value {
    json!({
        "id": slice.project, "name": slice.name, "total_seconds": slice.seconds,
        "percent": percent(slice.seconds, whole), "url": null, "repository": null,
    })
}

/// Totals per project, biggest first, then by name so the order never depends on the database.
fn totals(slices: &[Slice]) -> Vec<(String, i64)> {
    let mut sums: BTreeMap<&str, i64> = BTreeMap::new();
    for slice in slices {
        *sums.entry(&slice.name).or_default() += slice.seconds;
    }
    let mut out: Vec<(String, i64)> = sums
        .into_iter()
        .map(|(name, seconds)| (name.to_owned(), seconds))
        .collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SummaryParams {
    /// UTC date such as `2026-12-01`, included. Defaults to seven days before `to`.
    pub from: Option<String>,
    /// UTC date such as `2026-12-06`, included. Defaults to today.
    pub to: Option<String>,
    /// Only this project's days.
    pub project: Option<String>,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RangeParams {
    /// UTC date such as `2026-12-01`, included. Defaults to seven days before `end`.
    pub start: Option<String>,
    /// UTC date such as `2026-12-06`, included. Defaults to today.
    pub end: Option<String>,
    /// Only this project.
    pub project: Option<String>,
}

/// Who the key belongs to. A compat key never reads an email address, and `id` is your Tandem member id.
#[utoipa::path(get, path = "/api/compat/wakatime/v1/users/current", tag = "compat",
    responses((status = 200, body = Object)), security(("wakatime" = [])))]
pub async fn this_user(State(state): State<AppState>, key: WakaKey) -> Result<Json<Value>> {
    let row = sqlx::query("SELECT handle, created_at FROM users WHERE id = $1")
        .bind(key.user)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(Problem::unauthorized)?;
    let created: DateTime<Utc> = row.get("created_at");
    Ok(Json(json!({
        "data": {
            "id": key.user,
            "username": row.get::<String, _>("handle"),
            "displayName": row.get::<String, _>("handle"),
            "email": null,
            "created_at": created.to_rfc3339_opts(SecondsFormat::Secs, true),
        },
    })))
}

/// One entry per UTC day, each with that day's projects. `languages`, `editors`, `machines`, `branches` and
/// `dependencies` are empty: heartbeats keep no file paths or branches, and an editor or language split lives on the
/// native `GET /api/v1/breakdown`, which attributes the same published seconds.
#[utoipa::path(get, path = "/api/compat/wakatime/v1/users/current/summaries", tag = "compat",
    params(SummaryParams), responses((status = 200, body = Object)), security(("wakatime" = [])))]
pub async fn day_summaries(
    State(state): State<AppState>,
    key: WakaKey,
    Query(params): Query<SummaryParams>,
) -> Result<Json<Value>> {
    let range = day_range(
        params.from.as_deref(),
        params.to.as_deref(),
        chrono::Utc::now().timestamp_millis(),
    )?;
    let slices = counted(&state, key.user, &range, params.project.as_deref()).await?;
    let mut days: Vec<(&str, Vec<&Slice>)> = Vec::new();
    for slice in &slices {
        match days.last_mut() {
            Some((date, list)) if *date == slice.date => list.push(slice),
            _ => days.push((&slice.date, vec![slice])),
        }
    }
    let data: Vec<Value> = days
        .iter()
        .map(|(date, list)| {
            // Each day is scaled to its own total, so a day's projects add up to 100%.
            let whole: i64 = list.iter().map(|s| s.seconds).sum();
            json!({
                "time": format!("{date}T00:00:00Z"),
                "projects": list.iter().map(|s| project_entry(s, whole)).collect::<Vec<_>>(),
                "categories": [], "languages": [], "editors": [], "machines": [], "branches": [],
                "dependencies": [],
            })
        })
        .collect();
    Ok(Json(json!({
        "data": data,
        "total_seconds": slices.iter().map(|s| s.seconds).sum::<i64>(),
    })))
}

/// Projects with counted time in the range, each with its share.
#[utoipa::path(get, path = "/api/compat/wakatime/v1/users/current/projects", tag = "compat",
    params(RangeParams), responses((status = 200, body = Object)), security(("wakatime" = [])))]
pub async fn project_totals(
    State(state): State<AppState>,
    key: WakaKey,
    Query(params): Query<RangeParams>,
) -> Result<Json<Value>> {
    let range = day_range(
        params.start.as_deref(),
        params.end.as_deref(),
        chrono::Utc::now().timestamp_millis(),
    )?;
    let slices = counted(&state, key.user, &range, params.project.as_deref()).await?;
    let whole: i64 = slices.iter().map(|s| s.seconds).sum();
    let (start, end) = range.bounds();
    Ok(Json(json!({
        "data": totals(&slices).into_iter().map(|(name, seconds)| json!({
            "name": name, "total_seconds": seconds, "percent": percent(seconds, whole),
        })).collect::<Vec<_>>(),
        "start": start,
        "end": end,
    })))
}

/// What WakaTime's stats page asks for. Only `projects` is answered: Tandem has no file paths, branches or dependency
/// lists to group by, and it won't publish a language or editor split here as if it were the same measurement.
#[utoipa::path(get, path = "/api/compat/wakatime/v1/users/current/stats/{category}", tag = "compat",
    params(("category" = String, Path, description = "Only `projects`."), RangeParams),
    responses((status = 200, body = Object)), security(("wakatime" = [])))]
pub async fn category_stats(
    State(state): State<AppState>,
    key: WakaKey,
    Path(category): Path<String>,
    Query(params): Query<RangeParams>,
) -> Result<Json<Value>> {
    if !category.eq_ignore_ascii_case("projects") {
        return Err(Problem::bad_request(format!(
            "Tandem answers `/stats/{category}` for `projects` only. Time by editor and language is on \
             GET /api/v1/breakdown, which needs a session or an OAuth grant."
        )));
    }
    let range = day_range(
        params.start.as_deref(),
        params.end.as_deref(),
        chrono::Utc::now().timestamp_millis(),
    )?;
    let slices = counted(&state, key.user, &range, params.project.as_deref()).await?;
    let whole: i64 = slices.iter().map(|s| s.seconds).sum();
    let mut per_day: BTreeMap<&str, i64> = BTreeMap::new();
    for slice in &slices {
        *per_day.entry(&slice.date).or_default() += slice.seconds;
    }
    let best = per_day
        .iter()
        .max_by_key(|(date, seconds)| (*seconds, *date))
        .map(|(date, seconds)| {
            json!({"date": date, "start": format!("{date}T00:00:00Z"), "end": format!("{date}T23:59:59Z"),
                   "total_seconds": seconds})
        });
    let (start, end) = range.bounds();
    Ok(Json(json!({
        "data": {
            "start": start,
            "end": end,
            "range": format!("{} days", range.days()),
            "best_day": best,
            "daily_average": whole / range.days().max(1),
            "daily_average_from_time": true,
            "grand_total_seconds": whole,
            "total_seconds": whole,
            "projects": totals(&slices).into_iter().map(|(name, seconds)| json!({
                "key": &name, "name": name, "total_seconds": seconds, "percent": percent(seconds, whole),
                "color": null, "dark_color": null, "url": null, "repository": null,
            })).collect::<Vec<_>>(),
        },
    })))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DurationParams {
    /// UTC date such as `2026-12-06`. Defaults to today.
    pub date: Option<String>,
    /// Only this project.
    pub project: Option<String>,
}

/// The credited stretches of one UTC day, earliest first, with the names they belong to. Both day reads below use
/// this, so the same day cannot answer with two different lists.
async fn credited_day(
    state: &AppState,
    user: Uuid,
    date: Option<&str>,
    project: Option<&str>,
) -> Result<(String, BTreeMap<Uuid, String>, Vec<time::Interval>)> {
    let day = match date {
        Some(value) => day_ms(value, "date")?,
        None => chrono::Utc::now().timestamp_millis().div_euclid(DAY_MS) * DAY_MS,
    };
    let range = DayRange {
        start: day,
        end: day + DAY_MS,
    };
    let names = project_names(state, user).await?;
    let wanted = matching(&names, project);
    let ledger = time::current(state, user, &state.config.policy.id, None).await?;
    let stretches = time::intervals(state, user, &ledger, None, range.span())
        .await?
        .into_iter()
        .filter(|interval| wanted.contains(&interval.project_id))
        .collect();
    Ok((range.date(day), names, stretches))
}

/// The credited stretches of one UTC day, earliest first. A WakaTime duration names a file; Tandem stores no paths,
/// so an entry names its project and the stretch itself, and the fields there is no value for are absent rather than
/// filled in. `kind` and `reason` say how each stretch was counted, the same words the native evidence read uses.
#[utoipa::path(get, path = "/api/compat/wakatime/v1/users/current/durations", tag = "compat",
    params(DurationParams), responses((status = 200, body = Object)), security(("wakatime" = [])))]
pub async fn day_durations(
    State(state): State<AppState>,
    key: WakaKey,
    Query(params): Query<DurationParams>,
) -> Result<Json<Value>> {
    let (date, names, stretches) = credited_day(
        &state,
        key.user,
        params.date.as_deref(),
        params.project.as_deref(),
    )
    .await?;
    let data: Vec<Value> = stretches
        .iter()
        .map(|interval| {
            json!({
                "time": interval.start, "start": interval.start, "end": interval.end,
                "project": names.get(&interval.project_id),
                "seconds": interval.seconds, "total_seconds": interval.seconds,
                "kind": interval.kind, "reason": interval.reason,
            })
        })
        .collect();
    Ok(Json(json!({
        "data": data,
        "date": date,
        // Each stretch is floored to a second on its own, so this can sit a second or two under the day's total.
        "total_seconds": data
            .iter()
            .map(|entry| entry["seconds"].as_i64().unwrap_or_default())
            .sum::<i64>(),
    })))
}

/// The same day read as a heartbeat list. A WakaTime heartbeat names a file and a line; Tandem keeps neither, so an
/// entry names the project and the credited stretch it came from, and a heartbeat that was never credited is absent
/// rather than made up. Raw events are not exposed through a compat key: retention can drop them while the credit
/// stays, and one key must not answer with two different histories for the same day.
#[utoipa::path(get, path = "/api/compat/wakatime/v1/users/current/heartbeats", tag = "compat",
    params(DurationParams), responses((status = 200, body = Object)), security(("wakatime" = [])))]
pub async fn day_heartbeats(
    State(state): State<AppState>,
    key: WakaKey,
    Query(params): Query<DurationParams>,
) -> Result<Json<Value>> {
    let (date, names, stretches) = credited_day(
        &state,
        key.user,
        params.date.as_deref(),
        params.project.as_deref(),
    )
    .await?;
    let data: Vec<Value> = stretches
        .iter()
        .map(|interval| {
            json!({
                "time": interval.start, "project": names.get(&interval.project_id),
                "seconds": interval.seconds, "start": interval.start, "end": interval.end,
                "kind": interval.kind, "reason": interval.reason,
            })
        })
        .collect();
    Ok(Json(json!({
        "data": data,
        "date": date,
        "total_seconds": data
            .iter()
            .map(|entry| entry["seconds"].as_i64().unwrap_or_default())
            .sum::<i64>(),
    })))
}

/// Everything counted so far, from the first credited moment to the last. The sum is the native routes' own
/// `credit` over the published ledger, so a lifetime figure cannot drift from the day figures that add up to it.
#[utoipa::path(get, path = "/api/compat/wakatime/v1/users/current/all_time_since_today", tag = "compat",
    responses((status = 200, body = Object)), security(("wakatime" = [])))]
pub async fn lifetime_total(State(state): State<AppState>, key: WakaKey) -> Result<Json<Value>> {
    let ledger = time::current(&state, key.user, &state.config.policy.id, None).await?;
    let bounds: Option<(Option<i64>, Option<i64>)> = sqlx::query_as(
        "SELECT min(lower(span)), max(upper(span)) FROM credit_spans
         WHERE user_id = $1 AND policy_id = $2 AND revision = $3",
    )
    .bind(key.user)
    .bind(&ledger.policy_id)
    .bind(ledger.revision)
    .fetch_optional(&state.db)
    .await?;
    let Some((first, last)) = bounds.and_then(|(first, last)| Some((first?, last?))) else {
        return Ok(Json(
            json!({"data": {"total_seconds": 0, "text": spoken(0), "range": null}}),
        ));
    };
    let seconds: i64 = time::credit(&state, key.user, &ledger, None, Span::new(first, last))
        .await?
        .values()
        .sum::<i64>()
        / 1000;
    Ok(Json(json!({
        "data": {
            "total_seconds": seconds,
            "text": spoken_lifetime(seconds),
            "range": {
                "start_date": time::rfc3339(first)[..10].to_owned(),
                "end_date": time::rfc3339(last - 1)[..10].to_owned(),
                "first_timestamp": first / 1000,
                "last_timestamp": (last - 1) / 1000,
                "seconds": seconds,
            },
        },
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_folder_name_and_an_editor_name_survive() {
        let beat = Heartbeat {
            project: Some("/home/me/secret/orchard/".into()),
            ..Default::default()
        };
        assert_eq!(project_name(&beat).as_deref(), Some("orchard"));
        let mut headers = HeaderMap::new();
        headers.insert(
            header::USER_AGENT,
            "wakatime/v1.90.0 (linux-6.8) go1.22.1 vscode/1.99.0 vscode-wakatime/25.0.0"
                .parse()
                .unwrap(),
        );
        assert_eq!(editor(&headers).as_deref(), Some("vscode"));
        assert_eq!(spoken(3_660), "1 hr 1 min");
        assert_eq!(spoken(120), "2 mins");
    }

    #[test]
    fn a_lifetime_total_is_spoken_in_days() {
        assert_eq!(spoken_lifetime(90_060), "1 day 1 hr 1 min");
        assert_eq!(
            spoken_lifetime(86_400 * 17 + 5 * 3600 + 60),
            "17 days 5 hrs 1 min"
        );
        assert_eq!(spoken_lifetime(3_660), "1 hr 1 min");
        assert_eq!(spoken_lifetime(0), "0 mins");
    }

    #[test]
    fn a_wakatime_range_counts_whole_days_and_defaults_to_a_week() {
        let now = chrono::Utc::now().timestamp_millis();
        let week = day_range(None, None, now).unwrap();
        assert_eq!(week.days(), 7);
        assert_eq!(
            week.bounds(),
            (spoken_date(week.start), spoken_date(week.end - DAY_MS))
        );
        let six = midnight(2026, 12, 6);
        // `to` names the last day counted, so a one day range spans exactly a day.
        let one = day_range(Some("2026-12-06"), Some("2026-12-06"), now).unwrap();
        assert_eq!((one.start, one.end), (six, six + DAY_MS));
        assert_eq!(one.days(), 1);
        assert_eq!(one.bounds(), ("2026-12-06".into(), "2026-12-06".into()));
        // A timestamp is read as its UTC day, and a range with no start runs a week back from the end.
        let stamp = day_range(None, Some("2026-12-06T18:00:00Z"), now).unwrap();
        assert_eq!(stamp.end, six + DAY_MS);
        assert_eq!(stamp.days(), 7);
        let today = now - now.rem_euclid(DAY_MS);
        let from = spoken_date(today - 6 * DAY_MS);
        let back = day_range(Some(&from), None, now).unwrap();
        assert_eq!(back.start, today - 6 * DAY_MS);
        assert_eq!(back.end, today + DAY_MS);
        assert!(day_range(Some("2026-12-06"), Some("2026-12-01"), now).is_err());
        assert!(day_range(Some("soon"), None, now).is_err());
        assert!(day_range(Some("2026-13-01"), None, now).is_err());
        // 400 days is the longest read the native API allows too.
        assert!(day_range(Some("2025-06-01"), Some("2026-12-06"), now).is_err());
        assert_eq!(
            day_range(Some("2026-01-01"), Some("2026-02-04"), now)
                .unwrap()
                .days(),
            35
        );
    }

    fn midnight(year: i32, month: u32, day: u32) -> i64 {
        chrono::NaiveDate::from_ymd_opt(year, month, day)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap()
            .and_utc()
            .timestamp_millis()
    }

    fn spoken_date(at: i64) -> String {
        time::rfc3339(at)[..10].to_owned()
    }

    #[test]
    fn a_share_is_a_percent_and_says_nothing_about_zero() {
        assert_eq!(percent(120, 180), 66.67);
        assert_eq!(percent(60, 180), 33.33);
        assert_eq!(percent(0, 0), 0.0);
        assert_eq!(percent(1, 0), 0.0);
        assert_eq!(percent(1, 3), 33.33);
    }
}
