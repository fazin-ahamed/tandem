// SPDX-License-Identifier: AGPL-3.0-only
//! Event intake (PRD §14.3): idempotent batches from a paired device, checked field by field. The member comes
//! from the device key, never from the payload.

use crate::AppState;
use crate::auth::{Caller, Credential};
use crate::error::{Problem, Result};
use crate::reconcile;
use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{Postgres, Transaction};
use std::collections::BTreeSet;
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
        "SELECT id FROM devices WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL FOR UPDATE",
    )
    .bind(device)
    .bind(user)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(Problem::unauthorized)?;
    Ok(())
}

/// The transaction holds the device lock; the channel authenticates key possession, not the reported activity.
pub(crate) async fn store(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    device: Uuid,
    event: &Event,
    channel: Channel,
) -> sqlx::Result<Stored> {
    let env = &event.envelope;
    let digest = event.digest().to_vec();
    let known: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT digest FROM events WHERE device_id = $1 AND event_id = $2")
            .bind(device)
            .bind(env.event_id)
            .fetch_all(&mut **tx)
            .await?;
    if known.contains(&digest) {
        return Ok(Stored::Duplicate);
    }
    if known.len() >= 2 {
        return Ok(Stored::Refused);
    }
    sqlx::query(
        "INSERT INTO events (user_id, device_id, event_id, digest, occurred_at_ms, project_id, source_id, event_type, envelope, ingest_channel, observer_root)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $2)",
    )
    .bind(user)
    .bind(device)
    .bind(env.event_id)
    .bind(&digest)
    .bind(env.occurred_at_ms)
    .bind(env.project_id)
    .bind(env.source_id.as_str())
    .bind(&env.event_type)
    .bind(serde_json::to_value(env).expect("envelopes serialize"))
    .bind(channel.code())
    .execute(&mut **tx)
    .await?;
    Ok(if known.is_empty() {
        Stored::New
    } else {
        Stored::Conflict
    })
}

#[utoipa::path(post, path = "/api/v1/events/batch", tag = "devices", request_body = Batch,
    responses((status = 202, body = BatchResult)), security(("device" = [])))]
pub async fn batch(
    State(state): State<AppState>,
    caller: Caller,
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
    let mut tx = state.db.begin().await?;
    lock_device(&mut tx, caller.user, device).await?;
    let owned: BTreeSet<Uuid> = sqlx::query_scalar("SELECT id FROM projects WHERE user_id = $1")
        .bind(caller.user)
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .collect();
    let mut results = Vec::with_capacity(batch.events.len());
    let mut stored = false;
    for (index, value) in batch.events.iter().enumerate() {
        let reject = |reason: &str| EventResult {
            index,
            status: Outcome::Rejected,
            reason: Some(reason.to_owned()),
        };
        let event = match Event::parse(value) {
            Ok(event) => event,
            Err(reason) => {
                results.push(reject(&reason.to_string()));
                continue;
            }
        };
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
        if let Some(problem) = problem {
            results.push(reject(problem));
            continue;
        }
        let status = match store(&mut tx, caller.user, device, &event, Channel::DeviceKey).await? {
            Stored::New => Outcome::Accepted,
            Stored::Conflict => Outcome::Conflict,
            Stored::Duplicate => Outcome::Duplicate,
            Stored::Refused => {
                results.push(reject("this event ID already conflicts"));
                continue;
            }
        };
        stored |= matches!(status, Outcome::Accepted | Outcome::Conflict);
        results.push(EventResult {
            index,
            status,
            reason: None,
        });
    }
    if stored {
        reconcile::mark_dirty(&state, &mut tx, caller.user).await?;
    }
    tx.commit().await?;
    Ok((StatusCode::ACCEPTED, Json(BatchResult { results })))
}
