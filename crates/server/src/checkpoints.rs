// SPDX-License-Identifier: AGPL-3.0-only
//! Resuming the published count from a stored checkpoint (see [`tandem_engine::checkpoint`]).
//!
//! A resumed pass reads the identity of every event but the contents of only those since the cut. If anything
//! before the cut was added or removed, or a later event reaches back across it, the caller replays everything.
//! Full replay is the reference, and it is also what a member gets whenever this is switched off.

use crate::AppState;
use sha2::{Digest, Sha256};
use sqlx::{Postgres, Row, Transaction};
use std::collections::{BTreeSet, HashMap};
use tandem_engine::checkpoint::{Checkpoint, checkpoint};
use tandem_engine::{ENGINE_VERSION, Ledger, Policy};
use tandem_events::Event;
use uuid::Uuid;

/// An event's identity as the table holds it.
type Identity = (Uuid, Uuid, [u8; 32]);

fn hash(identities: &mut [Identity]) -> Vec<u8> {
    identities.sort_unstable();
    let mut hash = Sha256::new();
    for (device, event, digest) in identities {
        hash.update(device.as_bytes());
        hash.update(event.as_bytes());
        hash.update(digest);
    }
    hash.finalize().to_vec()
}

/// The digests a full count keeps: an id delivered with two different contents is trusted in neither.
fn kept(identities: &[(Identity, i64)], cutoff: i64) -> Vec<[u8; 32]> {
    let mut by_id: HashMap<(Uuid, Uuid), BTreeSet<[u8; 32]>> = HashMap::new();
    for ((device, event, digest), at) in identities {
        if *at <= cutoff {
            by_id.entry((*device, *event)).or_default().insert(*digest);
        }
    }
    by_id
        .into_values()
        .filter(|digests| digests.len() == 1)
        .flatten()
        .collect()
}

pub struct Resumed {
    pub ledger: Ledger,
    pub inputs: String,
}

/// The published ledger from the checkpoint, or None when everything has to be replayed.
pub async fn resume(
    state: &AppState,
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    cutoff: i64,
) -> anyhow::Result<Option<Resumed>> {
    let every = state.config.full_replay_every;
    if every.is_zero() {
        return Ok(None);
    }
    let policy = state.config.policy.clone();
    let Some(row) = sqlx::query(
        "SELECT prefix_hash, checkpoint FROM reconcile_checkpoints
         WHERE user_id = $1 AND engine_version = $2 AND policy_digest = $3
             AND full_at > now() - $4 * interval '1 millisecond'",
    )
    .bind(user)
    .bind(ENGINE_VERSION)
    .bind(policy.digest())
    .bind(every.as_millis() as i64)
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Ok(None);
    };
    let expected: Vec<u8> = row.get("prefix_hash");
    let point: Checkpoint = serde_json::from_value(row.get("checkpoint"))?;
    let rows = sqlx::query(
        "SELECT device_id, event_id, digest, occurred_at_ms,
                CASE WHEN occurred_at_ms >= $2 THEN envelope END AS envelope
         FROM events WHERE user_id = $1",
    )
    .bind(user)
    .bind(point.cut_ms)
    .fetch_all(&mut **tx)
    .await?;
    let found = tokio::task::spawn_blocking(move || -> anyhow::Result<Option<Resumed>> {
        let mut identities = Vec::with_capacity(rows.len());
        let mut later = Vec::new();
        for row in &rows {
            let digest: [u8; 32] = row.get::<Vec<u8>, _>("digest").as_slice().try_into()?;
            let identity: Identity = (row.get("device_id"), row.get("event_id"), digest);
            identities.push((identity, row.get::<i64, _>("occurred_at_ms")));
            if let Some(envelope) = row.get::<Option<serde_json::Value>, _>("envelope") {
                later.push(Event::parse(&envelope)?);
            }
        }
        let mut earlier: Vec<Identity> = identities
            .iter()
            .filter(|(_, at)| *at < point.cut_ms)
            .map(|(identity, _)| *identity)
            .collect();
        if hash(&mut earlier) != expected || !point.accepts(&later) {
            return Ok(None);
        }
        // An id used on both sides is a conflict only a full count can see.
        let before: BTreeSet<(Uuid, Uuid)> = earlier.iter().map(|(d, e, _)| (*d, *e)).collect();
        if later
            .iter()
            .any(|e| before.contains(&(e.envelope.device_id, e.envelope.event_id)))
        {
            return Ok(None);
        }
        let ledger = point.resume(&later, &policy, cutoff, &kept(&identities, cutoff));
        let inputs = tandem_engine::input_digest_of(
            identities
                .iter()
                .filter(|(_, at)| *at <= cutoff)
                .map(|((_, _, digest), _)| *digest),
        );
        Ok(Some(Resumed { ledger, inputs }))
    })
    .await??;
    if found.is_some() {
        sqlx::query("UPDATE reconcile_checkpoints SET stale = true WHERE user_id = $1")
            .bind(user)
            .execute(&mut **tx)
            .await?;
    }
    Ok(found)
}

/// What a full replay leaves for the next pass. `events` are sorted by when they happened.
pub fn prepare(events: &[Event], policy: &Policy, cutoff: i64) -> Option<(Checkpoint, Vec<u8>)> {
    let point = checkpoint(events, policy, cutoff)?;
    let mut earlier: Vec<Identity> = events
        .iter()
        .filter(|e| e.envelope.occurred_at_ms < point.cut_ms)
        .map(|e| (e.envelope.device_id, e.envelope.event_id, e.digest()))
        .collect();
    let digest = hash(&mut earlier);
    Some((point, digest))
}

/// Stores the checkpoint from a full replay, or drops the old one when there is nowhere safe to cut.
pub async fn save(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    found: Option<(Checkpoint, Vec<u8>)>,
) -> anyhow::Result<()> {
    let Some((point, prefix_hash)) = found else {
        sqlx::query("DELETE FROM reconcile_checkpoints WHERE user_id = $1")
            .bind(user)
            .execute(&mut **tx)
            .await?;
        return Ok(());
    };
    sqlx::query(
        "INSERT INTO reconcile_checkpoints (user_id, engine_version, policy_digest, prefix_hash, checkpoint)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (user_id) DO UPDATE SET engine_version = excluded.engine_version,
             policy_digest = excluded.policy_digest, prefix_hash = excluded.prefix_hash,
             checkpoint = excluded.checkpoint, full_at = now(), stale = false",
    )
    .bind(user)
    .bind(ENGINE_VERSION)
    .bind(&point.prefix.policy_digest)
    .bind(prefix_hash)
    .bind(serde_json::to_value(&point)?)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// A member whose experiments have been behind for a whole interval, if any.
pub async fn behind(state: &AppState) -> sqlx::Result<Option<Uuid>> {
    let every = state.config.full_replay_every;
    if every.is_zero() {
        return Ok(None);
    }
    sqlx::query_scalar(
        "SELECT user_id FROM reconcile_checkpoints
         WHERE stale AND full_at <= now() - $1 * interval '1 millisecond' ORDER BY full_at LIMIT 1",
    )
    .bind(every.as_millis() as i64)
    .fetch_optional(&state.db)
    .await
}
