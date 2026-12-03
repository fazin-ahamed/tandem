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
use axum::extract::{FromRequestParts, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode, header};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{Postgres, Row, Transaction};
use tandem_events::Event;
use utoipa::ToSchema;
use uuid::Uuid;

pub const BASE: &str = "/api/compat/wakatime/v1";
const MAX_HEARTBEATS: usize = 200;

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
    let api_url = format!("{}{BASE}", state.config.origin);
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
    let mut stored = false;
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
        let id = event.envelope.event_id;
        if ingest::store(
            &mut tx,
            key.user,
            key.device,
            &event,
            ingest::Channel::WakatimeCompat,
        )
        .await?
            == ingest::Stored::New
        {
            stored = true;
        }
        fates.push(Fate::Stored(id));
    }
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
}
