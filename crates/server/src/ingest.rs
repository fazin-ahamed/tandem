// SPDX-License-Identifier: AGPL-3.0-only
//! Event intake (PRD §14.3): idempotent batches from a paired device, checked field by field. The member comes
//! from the device key, never from the payload.

use crate::AppState;
use crate::auth::{Caller, Credential, UploadCaller};
use crate::error::{Problem, Result};
use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{Acquire, Postgres, Transaction};
use std::collections::{BTreeSet, HashMap};
use std::time::Instant;
use tandem_events::Event;
use utoipa::ToSchema;
use uuid::Uuid;

pub const MAX_BATCH: usize = 200;
/// Offline work can be sent this long after it happened.
pub const BACKFILL_MS: i64 = 30 * 86_400_000;

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Batch {
    /// Event envelope v1 objects.
    #[schema(value_type = Vec<Object>)]
    pub events: Vec<Value>,
}

#[derive(Serialize, ToSchema, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Accepted,
    Duplicate,
    /// Stored, but its ID already arrived with other contents, so the engine will trust neither.
    Conflict,
    Rejected,
}

#[derive(Serialize, ToSchema)]
pub struct EventResult {
    pub index: usize,
    pub status: Outcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct BatchResult {
    pub results: Vec<EventResult>,
}

#[derive(PartialEq, Eq, Debug)]
pub(crate) enum Stored {
    New,
    Duplicate,
    Conflict,
    /// Two different copies are enough to prove a conflict; more are dropped.
    Refused,
}

#[derive(Clone, Copy)]
pub(crate) enum Channel {
    DeviceKey,
    WakatimeCompat,
}

impl Channel {
    // Native uploads wake on a new or conflicting identity. The compatibility
    // route has always woken only when an upload contains a new identity.
    fn queues(self, fate: &Stored) -> bool {
        matches!(fate, Stored::New)
            || (matches!(self, Self::DeviceKey) && matches!(fate, Stored::Conflict))
    }

    fn code(self) -> &'static str {
        match self {
            Self::DeviceKey => "device_key",
            Self::WakatimeCompat => "wakatime_compat",
        }
    }
}

pub(crate) async fn lock_device(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    device: Uuid,
) -> Result<()> {
    // Lock even before an identity exists, so concurrent retries cannot race the insert or conflict cap.
    sqlx::query_scalar::<_, Uuid>(
        "WITH locked AS MATERIALIZED (
             SELECT id,last_seen_at FROM devices
             WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL FOR UPDATE
         ), seen AS (
             UPDATE devices d SET last_seen_at = now() FROM locked l
             WHERE d.id = l.id AND (l.last_seen_at IS NULL OR l.last_seen_at < now() - interval '1 minute')
         )
         SELECT id FROM locked",
    )
    .bind(device)
    .bind(user)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(Problem::unauthorized)?;
    Ok(())
}

/// One lookup for prior identities; one write round trip for inserted events and their optional recount wake.
/// Judgments follow input order, including multiple variants of the same identity in a batch.
/// The transaction holds the device lock; the channel authenticates key possession, not the reported activity.
pub(crate) async fn store(
    state: &AppState,
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    device: Uuid,
    events: &[&Event],
    channel: Channel,
) -> sqlx::Result<Vec<Stored>> {
    if events.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<Uuid> = events.iter().map(|e| e.envelope.event_id).collect();
    let mut known: HashMap<Uuid, Vec<Vec<u8>>> = HashMap::new();
    let mut disputed = BTreeSet::new();
    let rows: Vec<(Uuid, Vec<u8>,bool)> = sqlx::query_as(
        "SELECT event_id, digest, retired_conflict FROM events WHERE device_id = $1 AND event_id = ANY($2)",
    )
    .bind(device)
    .bind(&ids)
    .fetch_all(&mut **tx)
    .await?;
    for (id, digest, contested) in rows {
        if contested {
            disputed.insert(id);
        }
        known.entry(id).or_default().push(digest);
    }

    let mut verify = Vec::new();
    let mut fates = Vec::with_capacity(events.len());
    let (mut id, mut digest, mut at, mut project) = (vec![], vec![], vec![], vec![]);
    let (mut source, mut kind, mut envelope) = (vec![], vec![], vec![]);
    for event in events {
        let env = &event.envelope;
        let hash = event.digest().to_vec();
        let copies = known.entry(env.event_id).or_default();
        let fate = if copies.contains(&hash) {
            Stored::Duplicate
        } else if copies.len() >= 2 || disputed.contains(&env.event_id) {
            Stored::Refused
        } else if copies.is_empty() {
            Stored::New
        } else {
            // A conflict with an earlier batch, unlike two new variants,
            // may race retention. Recheck only those identities under lock.
            if !id.contains(&env.event_id) {
                verify.push(env.event_id);
            }
            Stored::Conflict
        };
        if matches!(fate, Stored::New | Stored::Conflict) {
            copies.push(hash.clone());
            id.push(env.event_id);
            digest.push(hash);
            at.push(env.occurred_at_ms);
            project.push(env.project_id);
            source.push(env.source_id.as_str().to_owned());
            kind.push(env.event_type.clone());
            envelope.push(serde_json::to_value(env).expect("envelopes serialize"));
        }
        fates.push(fate);
    }
    if !verify.is_empty() {
        let present: Vec<Uuid> = sqlx::query_scalar(
            "SELECT event_id FROM events WHERE device_id=$1 AND event_id=ANY($2)
             AND NOT retired_conflict ORDER BY event_id FOR KEY SHARE",
        )
        .bind(device)
        .bind(&verify)
        .fetch_all(&mut **tx)
        .await?;
        if present.len() != verify.len() {
            return Err(sqlx::Error::Protocol(
                "event history changed during upload, retry".into(),
            ));
        }
    }
    if !id.is_empty() {
        let queue_after = fates
            .iter()
            .any(|fate| channel.queues(fate))
            .then_some(state.config.recount_after.as_millis() as i64);
        sqlx::query("SELECT tandem_append_event_batch($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)")
            .bind(user)
            .bind(device)
            .bind(channel.code())
            .bind(id)
            .bind(digest)
            .bind(at)
            .bind(project)
            .bind(source)
            .bind(kind)
            .bind(envelope)
            .bind(queue_after)
            .bind(state.config.recompute_on_read)
            .execute(&mut **tx)
            .await?;
    }
    Ok(fates)
}

/// Only load projects actually referenced by this batch. Never use the supplied
/// UUIDs as proof of ownership; the database still intersects them with the caller.
async fn owned_batch_projects(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    requested: impl IntoIterator<Item = Uuid>,
) -> sqlx::Result<BTreeSet<Uuid>> {
    let mut ids: Vec<Uuid> = requested.into_iter().collect();
    if ids.is_empty() {
        return Ok(BTreeSet::new());
    }
    ids.sort_unstable();
    ids.dedup();
    Ok(
        sqlx::query_scalar("SELECT id FROM projects WHERE user_id = $1 AND id = ANY($2::uuid[])")
            .bind(user)
            .bind(ids)
            .fetch_all(&mut **tx)
            .await?
            .into_iter()
            .collect(),
    )
}

#[utoipa::path(post, path = "/api/v1/events/batch", tag = "devices", request_body = Batch,
    responses((status = 202, body = BatchResult)), security(("device" = [])))]
pub async fn batch(
    State(state): State<AppState>,
    UploadCaller(caller): UploadCaller,
    Json(batch): Json<Batch>,
) -> Result<(StatusCode, Json<BatchResult>)> {
    let Credential::Device { id: device } = caller.credential else {
        return Err(Problem::forbidden("Only a paired device can send events."));
    };
    if batch.events.is_empty() || batch.events.len() > MAX_BATCH {
        return Err(Problem::bad_request(format!(
            "Send 1 to {MAX_BATCH} events."
        )));
    }
    let now = chrono::Utc::now().timestamp_millis();
    let tolerance = state.config.policy.evidence.clock_tolerance_ms;
    let waiting = Instant::now();
    let mut conn = state.db.acquire().await?;
    let acquired = Instant::now();
    let mut tx = conn.begin().await?;
    let locking = Instant::now();
    lock_device(&mut tx, caller.user, device).await?;
    let locked = Instant::now();
    // Parse once, before selection but still after the device lock/authorization.
    let parsed: Vec<_> = batch
        .events
        .iter()
        .map(|value| Event::parse(value).map_err(|reason| reason.to_string()))
        .collect();
    let owned = owned_batch_projects(
        &mut tx,
        caller.user,
        parsed
            .iter()
            .filter_map(|event| event.as_ref().ok()?.envelope.project_id),
    )
    .await?;
    // Keep per-event check order: device, source, project, then timestamps.
    let checked: Vec<std::result::Result<Event, String>> = parsed
        .into_iter()
        .map(|event| {
            let event = event?;
            let env = &event.envelope;
            let problem = if env.device_id != device {
                Some("the device ID doesn't match this key")
            } else if tandem_events::generated_source(env.source_id.as_str()).is_some() {
                // A trace from a generator namespace is research evidence, not a measured hour (M62, I16).
                Some("the source id is reserved for research generation")
            } else if env.project_id.is_some_and(|p| !owned.contains(&p)) {
                Some("unknown project")
            } else if env.occurred_at_ms > now + tolerance {
                Some("the time is in the future")
            } else if env.occurred_at_ms < now - BACKFILL_MS {
                Some("older than the 30-day backfill window")
            } else {
                None
            };
            match problem {
                Some(problem) => Err(problem.to_owned()),
                None => Ok(event),
            }
        })
        .collect();
    let good: Vec<&Event> = checked.iter().filter_map(|c| c.as_ref().ok()).collect();
    let mut fates = store(
        &state,
        &mut tx,
        caller.user,
        device,
        &good,
        Channel::DeviceKey,
    )
    .await?
    .into_iter();
    let results = checked
        .iter()
        .enumerate()
        .map(|(index, check)| {
            let (status, reason) = match check {
                Err(reason) => (Outcome::Rejected, Some(reason.clone())),
                Ok(_) => match fates.next().expect("one fate per stored event") {
                    Stored::New => (Outcome::Accepted, None),
                    Stored::Conflict => (Outcome::Conflict, None),
                    Stored::Duplicate => (Outcome::Duplicate, None),
                    Stored::Refused => (
                        Outcome::Rejected,
                        Some("this event ID already conflicts".to_owned()),
                    ),
                },
            };
            EventResult {
                index,
                status,
                reason,
            }
        })
        .collect();
    let committing = Instant::now();
    tx.commit().await?;
    let committed = Instant::now();
    drop(conn);
    // Opt-in, content-free timings. The device statement includes any row-lock wait.
    tracing::debug!(target: "tandem_upload_profile",
        pool_us = (acquired - waiting).as_micros() as u64,
        begin_us = (locking - acquired).as_micros() as u64,
        device_us = (locked - locking).as_micros() as u64,
        batch_us = (committing - locked).as_micros() as u64,
        commit_us = (committed - committing).as_micros() as u64,
        "upload");
    Ok((StatusCode::ACCEPTED, Json(BatchResult { results })))
}

#[derive(Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UsageWindow {
    pub minutes: u32,
    pub used_percent: u8,
    pub resets_at: i64,
}

#[derive(Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ToolLimits {
    pub tool: String,
    pub tier: Option<String>,
    pub windows: Vec<UsageWindow>,
}

#[utoipa::path(put, path = "/api/v1/me/tool-limits", tag = "devices", request_body = ToolLimits,
    responses((status = 204)), security(("device" = [])))]
pub async fn set_limits(
    State(state): State<AppState>,
    caller: Caller,
    Json(limits): Json<ToolLimits>,
) -> Result<StatusCode> {
    let Credential::Device { id } = caller.credential else {
        return Err(Problem::forbidden("Requires a paired recorder."));
    };
    let now = chrono::Utc::now().timestamp();
    if !matches!(limits.tool.as_str(), "codex" | "claude-code")
        || limits.tier.as_ref().is_some_and(|s| {
            !matches!(
                s.as_str(),
                "free"
                    | "go"
                    | "plus"
                    | "pro"
                    | "prolite"
                    | "max"
                    | "team"
                    | "business"
                    | "enterprise"
                    | "edu"
            )
        })
        || limits.windows.len() > 2
        || limits
            .windows
            .windows(2)
            .any(|pair| pair[0].minutes == pair[1].minutes)
        || limits.windows.iter().any(|w| {
            !matches!(w.minutes, 300 | 10080)
                || w.used_percent > 100
                || w.resets_at <= now
                || w.resets_at > now + 8 * 86400
        })
    {
        return Err(Problem::bad_request("Invalid usage snapshot."));
    }
    sqlx::query(
        "INSERT INTO tool_limits(device_id,tool,snapshot)
         SELECT id,$1,$2 FROM devices WHERE id=$3 AND user_id=$4 AND revoked_at IS NULL
         ON CONFLICT (device_id,tool) DO UPDATE SET snapshot=excluded.snapshot,updated_at=now()",
    )
    .bind(&limits.tool)
    .bind(sqlx::types::Json(&limits))
    .bind(id)
    .bind(caller.user)
    .execute(&state.db)
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(get, path = "/api/v1/me/tool-limits", tag = "devices",
    responses((status = 200, body = [ToolLimits])), security(("session" = [])))]
pub async fn limits(
    State(state): State<AppState>,
    caller: Caller,
) -> Result<Json<Vec<ToolLimits>>> {
    let rows: Vec<sqlx::types::Json<ToolLimits>> = sqlx::query_scalar(
        "SELECT DISTINCT ON (tool) snapshot FROM tool_limits l JOIN devices d ON d.id=l.device_id
         WHERE d.user_id=$1 AND d.revoked_at IS NULL AND l.updated_at>now()-interval '24 hours'
         ORDER BY tool,l.updated_at DESC",
    )
    .bind(caller.member()?)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(rows.into_iter().map(|r| r.0).collect()))
}

#[cfg(test)]
mod project_lookup_tests {
    use super::*;

    // A user's unrelated projects must never be returned to the hot ingest path.
    #[sqlx::test(migrations = false)]
    async fn intake_only_loads_owned_projects_requested_in_the_batch(db: sqlx::PgPool) {
        let owner = Uuid::from_u128(1);
        let other = Uuid::from_u128(2);
        let [wanted, unrelated, foreign, absent] = [11, 12, 13, 14].map(Uuid::from_u128);
        let mut tx = db.begin().await.unwrap();
        sqlx::query("CREATE TEMP TABLE projects (id uuid PRIMARY KEY, user_id uuid NOT NULL)")
            .execute(&mut *tx)
            .await
            .unwrap();
        for (id, user) in [(wanted, owner), (unrelated, owner), (foreign, other)] {
            sqlx::query("INSERT INTO projects(id, user_id) VALUES ($1, $2)")
                .bind(id)
                .bind(user)
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        assert_eq!(
            owned_batch_projects(&mut tx, owner, [wanted, foreign, wanted, absent])
                .await
                .unwrap(),
            BTreeSet::from([wanted])
        );
        assert!(
            owned_batch_projects(&mut tx, owner, [foreign])
                .await
                .unwrap()
                .is_empty()
        );
        // Removing only our temporary fixture table makes an accidental SQL
        // query fail: the empty iterator must actually skip the DB round trip.
        sqlx::query("DROP TABLE pg_temp.projects")
            .execute(&mut *tx)
            .await
            .unwrap();
        assert!(
            owned_batch_projects(&mut tx, owner, [])
                .await
                .unwrap()
                .is_empty()
        );
    }
}
