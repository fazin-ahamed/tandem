// SPDX-License-Identifier: AGPL-3.0-only
//! Source health for the member's devices (PRD 16, `GET /integrations`): when each source last reported, and the coverage
//! problems the recorder sent (`source.health`). A source that has never sent a coverage report is marked unknown.
//! Unknown is never shown as healthy.

use crate::AppState;
use crate::auth::Caller;
use crate::breakdown::os_family;
use crate::error::Result;
use axum::Json;
use axum::extract::State;
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Serialize;
use serde_json::Value;
use sqlx::Row;
use std::collections::HashMap;
use utoipa::ToSchema;
use uuid::Uuid;

/// The newest coverage problems kept per source.
const MAX_GAPS: usize = 10;

#[derive(Serialize, ToSchema)]
pub struct DeviceHealth {
    pub id: Uuid,
    pub label: String,
    /// `editor_key` for a WakaTime key, `computer` for the recorder.
    pub kind: String,
    /// The operating system the computer reported when paired, such as `linux`. Null when it didn't say.
    pub os: Option<String>,
    /// The newest report from any of its sources. Null when nothing was ever received.
    pub last_reported_at: Option<String>,
    pub sources: Vec<SourceHealth>,
}

#[derive(Serialize, ToSchema)]
pub struct SourceHealth {
    pub source_id: String,
    /// When the server last received something from this source on this device.
    pub last_reported_at: String,
    /// `ok`, `problem`, or `unknown`. Unknown when no coverage report says what the source can see: it is never shown as
    /// healthy. The recorder's coverage is judged by its screen lock report.
    pub status: String,
    /// False when this source has never sent a coverage report.
    pub coverage_reported: bool,
    /// The screen lock detection the recorder reported last. Null when no report is kept.
    pub screen_lock: Option<ScreenLock>,
    /// Coverage problems still kept, newest first.
    pub problems: Vec<Gap>,
}

#[derive(Serialize, ToSchema)]
pub struct ScreenLock {
    /// `working`, `unconfirmed` (no lock has been seen yet, so locked time may count) or `unavailable` (the desktop's
    /// lock state couldn't be read).
    pub state: String,
    pub at: String,
    /// How long locks went unseen, when the recorder said.
    pub gap_seconds: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct Gap {
    pub at: String,
    /// `dropped-age` (too old to send), `dropped-size` (over the size limit) or another code the recorder sent.
    pub code: String,
    /// The time the dropped events covered, when the recorder said.
    pub gap_seconds: Option<i64>,
}

fn status(source: &SourceHealth) -> &'static str {
    let lock_failing = matches!(
        source.screen_lock.as_ref().map(|lock| lock.state.as_str()),
        Some("unconfirmed" | "unavailable")
    );
    if lock_failing || !source.problems.is_empty() {
        "problem"
    } else if source.coverage_reported
        && (source.screen_lock.is_some() || source.source_id != "recorder")
    {
        "ok"
    } else {
        "unknown"
    }
}

fn iso(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

#[utoipa::path(get, path = "/api/v1/integrations", tag = "account",
    responses((status = 200, body = Vec<DeviceHealth>)), security(("session" = [])))]
pub async fn integrations(
    State(state): State<AppState>,
    caller: Caller,
) -> Result<Json<Vec<DeviceHealth>>> {
    let user = caller.member()?;
    let devices = sqlx::query(
        "SELECT id, label, platform FROM devices WHERE user_id = $1 AND revoked_at IS NULL ORDER BY created_at, id",
    )
    .bind(user)
    .fetch_all(&state.db)
    .await?;
    let reported = sqlx::query(
        "SELECT device_id, source_id, max(received_at) AS last FROM events WHERE user_id = $1 GROUP BY device_id, source_id",
    )
    .bind(user)
    .fetch_all(&state.db)
    .await?;
    let health = sqlx::query(
        "SELECT device_id, source_id, occurred_at_ms, envelope->'payload' AS payload FROM events
         WHERE user_id = $1 AND event_type = 'source.health' ORDER BY occurred_at_ms DESC",
    )
    .bind(user)
    .fetch_all(&state.db)
    .await?;

    let mut sources: HashMap<(Uuid, String), SourceHealth> = HashMap::new();
    for row in &reported {
        let last: DateTime<Utc> = row.get("last");
        sources.insert(
            (row.get("device_id"), row.get("source_id")),
            SourceHealth {
                source_id: row.get("source_id"),
                last_reported_at: iso(last),
                status: String::new(),
                coverage_reported: false,
                screen_lock: None,
                problems: Vec::new(),
            },
        );
    }
    // Newest first, so the first lock report seen is the current one.
    for row in &health {
        let Some(source) = sources.get_mut(&(row.get("device_id"), row.get("source_id"))) else {
            continue;
        };
        let at = DateTime::from_timestamp_millis(row.get("occurred_at_ms"))
            .map(iso)
            .unwrap_or_default();
        let payload: Value = row.get("payload");
        source.coverage_reported = true;
        let gap_seconds = payload["gap_ms"].as_i64().map(|ms| ms / 1000);
        let working = payload["capabilities"]
            .as_array()
            .is_some_and(|all| all.iter().any(|c| c == "screen_lock"));
        let code = payload["code"].as_str();
        if working {
            source.screen_lock.get_or_insert(ScreenLock {
                state: "working".into(),
                at,
                gap_seconds: None,
            });
        } else if let Some(state) = code.and_then(|c| c.strip_prefix("lock-")) {
            source.screen_lock.get_or_insert(ScreenLock {
                state: state.to_owned(),
                at,
                gap_seconds,
            });
        } else if let Some(code) = code.filter(|_| source.problems.len() < MAX_GAPS) {
            source.problems.push(Gap {
                at,
                code: code.to_owned(),
                gap_seconds,
            });
        }
    }
    let mut by_device: HashMap<Uuid, Vec<SourceHealth>> = HashMap::new();
    for ((device, _), mut source) in sources {
        source.status = status(&source).to_owned();
        by_device.entry(device).or_default().push(source);
    }

    let mut out = Vec::with_capacity(devices.len());
    for device in &devices {
        let id: Uuid = device.get("id");
        let platform: Option<String> = device.get("platform");
        let mut list = by_device.remove(&id).unwrap_or_default();
        list.sort_by(|a, b| {
            b.last_reported_at
                .cmp(&a.last_reported_at)
                .then(a.source_id.cmp(&b.source_id))
        });
        out.push(DeviceHealth {
            id,
            label: device.get("label"),
            kind: if platform.as_deref() == Some("wakatime") {
                "editor_key"
            } else {
                "computer"
            }
            .to_owned(),
            os: os_family(platform.as_deref()),
            last_reported_at: list.first().map(|s| s.last_reported_at.clone()),
            sources: list,
        });
    }
    Ok(Json(out))
}
