// SPDX-License-Identifier: AGPL-3.0-only
//! Resuming the published count from a stored checkpoint (see [`tandem_engine::checkpoint`]).
//!
//! A resumed pass reads packed prefix digests and the events since a transactionally guarded cut. If anything
//! before the cut was added or removed, or a later event reaches back across it, the caller replays everything.
//! Full replay is the reference, and it is also what a member gets whenever this is switched off.

use crate::AppState;
use sha2::{Digest, Sha256};
use sqlx::types::Json;
use sqlx::{Postgres, Row, Transaction};
use std::collections::{BTreeSet, HashMap};
use tandem_engine::checkpoint::{Checkpoint, checkpoint};
use tandem_engine::{ENGINE_VERSION, Ledger, Policy};
use tandem_events::{Envelope, Event};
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
    pub event_count: usize,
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
    let reading = std::time::Instant::now();
    let Some(row) = sqlx::query(
        "SELECT prefix_hash, checkpoint, prefix_digests, stale FROM reconcile_checkpoints
         WHERE user_id = $1 AND engine_version = $2 AND policy_digest = $3
             AND prefix_digests IS NOT NULL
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
    // Decoding a multi-megabyte checkpoint must not monopolise a request thread.
    // Decode directly into the target type and release the row before reading the suffix.
    let (point, packed, prefix_hash, stale) = tokio::task::spawn_blocking(move || {
        Ok::<_, sqlx::Error>((
            row.try_get::<Json<Checkpoint>, _>("checkpoint")?.0,
            row.try_get::<Vec<u8>, _>("prefix_digests")?,
            row.try_get::<Vec<u8>, _>("prefix_hash")?,
            row.try_get::<bool, _>("stale")?,
        ))
    })
    .await??;
    if point.cut_ms > cutoff || !packed.len().is_multiple_of(32) {
        return Ok(None);
    }
    // The guard and the suffix must be read in ONE statement snapshot. A
    // missing guard yields no rows. An empty suffix yields one NULL envelope.
    // Probe the event primary key for IDs that straddle the cut.
    let rows = sqlx::query(
        "SELECT e.device_id, e.event_id, e.digest, e.occurred_at_ms, e.envelope,
                EXISTS (SELECT 1 FROM tandem_replay_events p WHERE p.device_id = e.device_id
                        AND p.event_id = e.event_id AND p.user_id = $1
                        AND p.occurred_at_ms < $2) AS crosses
         FROM evidence_revisions r LEFT JOIN tandem_replay_events e
           ON e.user_id = r.user_id AND e.occurred_at_ms >= $2
         WHERE r.user_id = $1 AND r.checkpoint_guard = $3
           AND (r.dirty_from_ms IS NULL OR r.dirty_from_ms >= $2)",
    )
    .bind(user)
    .bind(point.cut_ms)
    .bind(guard(point.cut_ms, &prefix_hash, &packed))
    .fetch_all(&mut **tx)
    .await?;
    if rows.is_empty() {
        return Ok(None);
    }
    let processing = std::time::Instant::now();
    let prefix_count = packed.len() / 32;
    let suffix_rows = rows.len();
    let found = tokio::task::spawn_blocking(move || -> anyhow::Result<Option<Resumed>> {
        let mut identities = Vec::with_capacity(rows.len());
        let mut later = Vec::with_capacity(rows.len());
        for row in rows {
            // A future variant can contradict a current suffix or a stored
            // prefix. Only full replay excludes its entire identity.
            if row.get::<bool, _>("crosses")
                || row
                    .get::<Option<i64>, _>("occurred_at_ms")
                    .is_some_and(|at| at > cutoff)
            {
                return Ok(None);
            }
            if let Some(Json(envelope)) = row.try_get::<Option<Json<Envelope>>, _>("envelope")? {
                let digest: [u8; 32] = row.get::<Vec<u8>, _>("digest").as_slice().try_into()?;
                let identity: Identity = (row.get("device_id"), row.get("event_id"), digest);
                identities.push((identity, row.get::<i64, _>("occurred_at_ms")));
                later.push(Event::check(envelope)?);
            }
        }
        if !point.accepts(&later) {
            return Ok(None);
        }
        let (prefix, _) = packed.as_chunks::<32>();
        let mut accepted = prefix.to_vec();
        accepted.extend(kept(&identities, cutoff));
        let ledger = point.resume(&later, &policy, cutoff, &accepted);
        let inputs = tandem_engine::input_digest_of(
            prefix.iter().copied().chain(
                identities
                    .iter()
                    .filter(|(_, at)| *at <= cutoff)
                    .map(|((_, _, digest), _)| *digest),
            ),
        );
        Ok(Some(Resumed {
            ledger,
            inputs,
            event_count: prefix_count + later.len(),
        }))
    })
    .await??;
    tracing::debug!(target: "tandem_checkpoint_profile", prefix_count, suffix_rows, resumed=found.is_some(),
        fetch_us=(processing-reading).as_micros() as u64, process_us=processing.elapsed().as_micros() as u64,
        "checkpoint");
    if found.is_some() && !stale {
        sqlx::query("UPDATE reconcile_checkpoints SET stale = true WHERE user_id = $1")
            .bind(user)
            .execute(&mut **tx)
            .await?;
    }
    Ok(found)
}

// Bind the cached digests to this exact cut and the original identity hash,
// including across a downgrade to a writer unaware of the packed column.
fn guard(cut: i64, prefix_hash: &[u8], packed: &[u8]) -> Vec<u8> {
    Sha256::new()
        .chain_update(cut.to_be_bytes())
        .chain_update(prefix_hash)
        .chain_update(packed)
        .finalize()
        .to_vec()
}

pub struct Prepared {
    point: Checkpoint,
    prefix_hash: Vec<u8>,
    packed: Vec<u8>,
}

/// What a full replay leaves for the next pass. `events` are sorted by when they happened.
pub fn prepare(events: &[Event], policy: &Policy, cutoff: i64) -> Option<Prepared> {
    let point = checkpoint(events, policy, cutoff)?;
    let mut earlier: Vec<Identity> = events
        .iter()
        .filter(|e| e.envelope.occurred_at_ms < point.cut_ms)
        .map(|e| (e.envelope.device_id, e.envelope.event_id, e.digest()))
        .collect();
    let prefix_hash = hash(&mut earlier);
    // A conflicted prefix has different ledger and input digest sets. Retain
    // full replay for that case instead of storing an ambiguous cache.
    if earlier
        .windows(2)
        .any(|w| (w[0].0, w[0].1) == (w[1].0, w[1].1))
    {
        return None;
    }
    let mut digests: Vec<_> = earlier.into_iter().map(|(_, _, digest)| digest).collect();
    digests.sort_unstable();
    Some(Prepared {
        point,
        prefix_hash,
        packed: digests.into_flattened(),
    })
}

/// Stores the checkpoint from a full replay, or drops the old one when there is nowhere safe to cut.
pub async fn save(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    generation: Option<i64>,
    found: Option<Prepared>,
) -> anyhow::Result<()> {
    let Some(Prepared {
        point,
        prefix_hash,
        packed,
    }) = found
    else {
        sqlx::query("DELETE FROM reconcile_checkpoints WHERE user_id = $1")
            .bind(user)
            .execute(&mut **tx)
            .await?;
        return Ok(());
    };
    // Only reset the dirty boundary when no writer has committed since
    // the full replay began. A concurrent writer either wins this comparison
    // or records its dirty boundary after our commit.
    let armed = sqlx::query(
        "UPDATE evidence_revisions SET dirty_from_ms = NULL, checkpoint_guard = $3
         WHERE user_id = $1 AND revision = $2",
    )
    .bind(user)
    .bind(generation)
    .bind(guard(point.cut_ms, &prefix_hash, &packed))
    .execute(&mut **tx)
    .await?;
    if armed.rows_affected() != 1 {
        sqlx::query("DELETE FROM reconcile_checkpoints WHERE user_id = $1")
            .bind(user)
            .execute(&mut **tx)
            .await?;
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO reconcile_checkpoints (user_id, engine_version, policy_digest, prefix_hash, checkpoint, prefix_digests)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (user_id) DO UPDATE SET engine_version = excluded.engine_version,
             policy_digest = excluded.policy_digest, prefix_hash = excluded.prefix_hash,
             checkpoint = excluded.checkpoint, prefix_digests = excluded.prefix_digests, full_at = now(), stale = false",
    )
    .bind(user)
    .bind(ENGINE_VERSION)
    .bind(&point.prefix.policy_digest)
    .bind(prefix_hash)
    .bind(Json(&point))
    .bind(packed)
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
