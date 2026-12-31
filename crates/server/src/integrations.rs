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
const HEALTH_MAX_AGE_MS: i64 = 24 * 60 * 60 * 1_000;

#[derive(Serialize, ToSchema)]
pub struct DeviceHealth {
    pub id: Uuid,
    pub label: String,
    /// `editor_key` for a WakaTime key, `agent_key` for a cloud connection, `computer` for the recorder.
    pub kind: String,
    /// The operating system the computer reported when paired, such as `linux`. Null when it didn't say.
    pub os: Option<String>,
    /// The newest report from any of its sources. Null when nothing was ever received.
    pub last_reported_at: Option<String>,
    /// Newest durable, non-conflicting project activity. Health, presence
    /// and pairing alone cannot finish setup. This is not a credit decision.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_activity_at: Option<String>,
    pub sources: Vec<SourceHealth>,
}

#[derive(Serialize, ToSchema)]
pub struct ProjectActivity {
    /// Retained device-key activity on non-archived projects, excluding conflicting IDs.
    /// Setup counts only editor.heartbeat, human.activity.span, human.prompt.submit,
    /// agent.run.start, artifact.change, terminal.run.start, test.result and build.result.
    /// Endpoints, presence and health reports alone cannot qualify.
    pub retained_events: i64,
    pub first_received_at: Option<String>,
    pub last_received_at: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct SourceHealth {
    /// Receipt evidence only. Does not imply continuous coverage or a credit.
    #[schema(required = false)]
    pub project_activity: ProjectActivity,
    pub source_id: String,
    /// When the server last received something from this source on this device.
    pub last_reported_at: String,
    /// `ok`, `problem`, or `unknown`. Unknown when no coverage report says what the source can see: it is never shown as
    /// healthy. The recorder's coverage is judged by its screen lock report.
    pub status: String,
    /// False when this source has never sent a coverage report.
    pub coverage_reported: bool,
    pub coverage_conflicted: bool,
    pub capability_report: Option<CapabilityReport>,
    pub provenance: SourceProvenance,
    /// The screen lock detection the recorder reported last. Null when no report is kept.
    pub screen_lock: Option<ScreenLock>,
    /// Coverage problems still kept, newest first.
    pub problems: Vec<Gap>,
}

#[derive(Serialize, ToSchema)]
pub struct SourceProvenance {
    /// Shared roots mean a shared authenticated key, not independent observers; different roots prove no independence.
    pub observer_root: Option<Uuid>,
    pub transports: Vec<String>,
    pub contains_unverified: bool,
    pub independence: Independence,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Independence {
    Unknown,
}

#[derive(Serialize, ToSchema)]
pub struct CapabilityReport {
    /// Client-reported flags, not an attestation that these capabilities work.
    pub capabilities: Vec<String>,
    pub source_version: String,
    pub reported_at: String,
    pub received_at: String,
    pub state: CapabilityState,
}

#[derive(Serialize, ToSchema, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityState {
    Reported,
    Stale,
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
    if source.coverage_conflicted
        || source
            .capability_report
            .as_ref()
            .is_none_or(|report| report.state == CapabilityState::Stale)
    {
        return "unknown";
    }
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
    // Device revocation, conflicting receipts and the capability report must
    // all be evaluated at the same point. No projection is requested here.
    let mut tx = state.db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let devices = sqlx::query(
        "SELECT id, label, platform, agent_project IS NOT NULL AS agent_key FROM devices WHERE user_id = $1 AND revoked_at IS NULL ORDER BY created_at, id",
    )
    .bind(user)
    .fetch_all(&mut *tx)
    .await?;
    // Keep the existence checks below the aggregate so min/max/count
    // share one decision per row, without materializing the event bodies.
    let reported = sqlx::query(
        "SELECT device_id, source_id, max(received_at) AS last,
                min(activity) AS first_activity, max(activity) AS last_activity,
                count(activity) AS retained_events,
                bool_or(ingest_channel IS NOT NULL) AS authenticated,
                bool_or(ingest_channel IS NULL) AS unverified,
                coalesce(array_agg(DISTINCT ingest_channel ORDER BY ingest_channel)
                    FILTER (WHERE ingest_channel IS NOT NULL), ARRAY[]::text[]) AS transports
         FROM (
             SELECT device_id, source_id, received_at, ingest_channel,
                CASE WHEN NOT e.retired_conflict AND project_id IS NOT NULL AND ingest_channel='device_key'
                    AND event_type IN ('editor.heartbeat','human.activity.span','human.prompt.submit','agent.run.start',
                         'artifact.change','terminal.run.start','test.result','build.result')
                    AND EXISTS (SELECT 1 FROM projects p WHERE p.id=e.project_id AND p.user_id=e.user_id AND p.archived_at IS NULL)
                    AND NOT EXISTS (SELECT 1 FROM events bad WHERE bad.device_id=e.device_id
                         AND bad.event_id=e.event_id AND bad.digest<>e.digest) THEN received_at END AS activity
             FROM events e WHERE user_id=$1 OFFSET 0
         ) observations GROUP BY device_id, source_id",
    )
    .bind(user)
    .fetch_all(&mut *tx)
    .await?;
    // Keep the newest conflict per kind as a barrier only. A lock conflict
    // needs a strictly newer lock observation, even after other reports arrive.
    let health = sqlx::query(
        "WITH reports AS (
            SELECT e.*, CASE
                WHEN envelope->'payload'->'capabilities' ? 'screen_lock'
                    OR envelope->'payload'->>'code' IN ('lock-unconfirmed', 'lock-unavailable') THEN 'lock'
                WHEN envelope->'payload'->>'code' IS NOT NULL THEN 'gap'
                ELSE 'capability' END AS kind,
                e.retired_conflict OR EXISTS (SELECT 1 FROM events conflict
                    WHERE conflict.device_id = e.device_id AND conflict.event_id = e.event_id
                        AND conflict.digest <> e.digest) AS conflicted
            FROM events e WHERE user_id = $1 AND event_type = 'source.health'
         ), ranked AS (
            SELECT *, row_number() OVER (PARTITION BY device_id, source_id, kind, conflicted
                ORDER BY occurred_at_ms DESC, event_id, digest) AS position FROM reports
         ) SELECT device_id, source_id, occurred_at_ms, received_at, conflicted,
                  coalesce(max(occurred_at_ms) FILTER (WHERE conflicted) OVER src = max(occurred_at_ms) OVER src
                    OR max(occurred_at_ms) FILTER (WHERE conflicted AND kind='lock') OVER src =
                       max(occurred_at_ms) FILTER (WHERE kind='lock') OVER src, false) AS unresolved,
                  CASE WHEN NOT conflicted THEN envelope->>'source_version' END AS source_version,
                  CASE WHEN NOT conflicted THEN envelope->'payload' END AS payload
           FROM ranked WHERE position <= CASE WHEN kind = 'gap' AND NOT conflicted THEN $2 ELSE 1 END
           WINDOW src AS (PARTITION BY device_id, source_id)
           ORDER BY occurred_at_ms DESC, event_id, digest",
    )
    .bind(user)
    .bind(MAX_GAPS as i64)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let now = Utc::now().timestamp_millis();

    let mut sources: HashMap<(Uuid, String), SourceHealth> = HashMap::new();
    let mut activity = HashMap::<Uuid, DateTime<Utc>>::new();
    for row in &reported {
        let last_activity: Option<DateTime<Utc>> = row.get("last_activity");
        if let Some(at) = last_activity {
            activity
                .entry(row.get("device_id"))
                .and_modify(|last| *last = (*last).max(at))
                .or_insert(at);
        }
        let last: DateTime<Utc> = row.get("last");
        sources.insert(
            (row.get("device_id"), row.get("source_id")),
            SourceHealth {
                source_id: row.get("source_id"),
                project_activity: ProjectActivity {
                    retained_events: row.get("retained_events"),
                    first_received_at: row
                        .get::<Option<DateTime<Utc>>, _>("first_activity")
                        .map(|at| at.to_rfc3339_opts(SecondsFormat::Millis, true)),
                    last_received_at: last_activity
                        .map(|at| at.to_rfc3339_opts(SecondsFormat::Millis, true)),
                },
                last_reported_at: iso(last),
                status: String::new(),
                coverage_reported: false,
                coverage_conflicted: false,
                capability_report: None,
                provenance: SourceProvenance {
                    observer_root: row
                        .get::<bool, _>("authenticated")
                        .then(|| row.get("device_id")),
                    transports: row.get("transports"),
                    contains_unverified: row.get("unverified"),
                    independence: Independence::Unknown,
                },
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
        source.coverage_conflicted = row.get("unresolved");
        if row.get("conflicted") {
            continue;
        }
        let occurred_at: i64 = row.get("occurred_at_ms");
        let received_at: DateTime<Utc> = row.get("received_at");
        let at = DateTime::from_timestamp_millis(occurred_at)
            .map(iso)
            .unwrap_or_default();
        let payload: Value = row.get("payload");
        let fresh = occurred_at >= now - HEALTH_MAX_AGE_MS
            && received_at.timestamp_millis() >= now - HEALTH_MAX_AGE_MS;
        source.coverage_reported = true;
        source
            .capability_report
            .get_or_insert_with(|| CapabilityReport {
                capabilities: payload["capabilities"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|value| value.as_str().map(str::to_owned))
                    .collect(),
                source_version: row.get("source_version"),
                reported_at: at.clone(),
                received_at: iso(received_at),
                state: if fresh {
                    CapabilityState::Reported
                } else {
                    CapabilityState::Stale
                },
            });
        if !fresh {
            continue;
        }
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
        } else if let Some(state) = code
            .filter(|code| matches!(*code, "lock-unconfirmed" | "lock-unavailable"))
            .and_then(|c| c.strip_prefix("lock-"))
        {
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
        if source.coverage_conflicted {
            source.screen_lock = None;
        }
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
            kind: if device.get::<bool, _>("agent_key") {
                "agent_key"
            } else if platform.as_deref() == Some("wakatime") {
                "editor_key"
            } else {
                "computer"
            }
            .to_owned(),
            os: os_family(platform.as_deref()),
            last_activity_at: activity
                .remove(&id)
                .map(|at| at.to_rfc3339_opts(SecondsFormat::Millis, true)),
            last_reported_at: list.first().map(|s| s.last_reported_at.clone()),
            sources: list,
        });
    }
    Ok(Json(out))
}
