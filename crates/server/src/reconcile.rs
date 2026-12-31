// SPDX-License-Identifier: AGPL-3.0-only
//! Recomputes ledgers with the one engine and publishes each change as a new revision, atomically.

use crate::AppState;
use crate::checkpoints;
use crate::retention::{self, Row as SpanRow};
use crate::webhooks;
use sqlx::{Connection, Postgres, Row, Transaction};
use std::collections::BTreeMap;
use std::time::Duration;
use tandem_engine::{Kind, Ledger, Policy, compute_batch};
use tandem_events::{Envelope, Event};
use tandem_research::bundle::Mode;
use uuid::Uuid;

/// How long after new input before recomputing by default, so a burst of batches costs one run.
pub const DEBOUNCE: Duration = Duration::from_secs(3);
/// The longest history a model sets the published figure for. A pass holds about 7 KB for each event, so this keeps
/// one under 1.5 GB; a longer history keeps the rules' figure.
const OFFICIAL_MODEL_EVENTS: usize = 200_000;
/// PostgreSQL keeps some 60 MB in a connection that has stored a result of 4 MB, for as long as that connection lives.
/// Six of those filled Nest's memory limit on 2026-12-30 and the site stopped answering. So the connection that
/// stored a result longer than this is closed, and the pool opens a new one.
const LARGE_RESULT: usize = 500_000;
/// How long a member whose count failed waits before another try.
const RETRY: Duration = Duration::from_secs(60);

/// The published policy, then shadow policies that only their owner may see.
pub fn policies(state: &AppState) -> Vec<Policy> {
    let mut all = vec![state.config.policy.clone(), Policy::diminishing()];
    // Retention uses v1 to fill frozen history for a policy that was not running at the time.
    let legacy = Policy::strict();
    if state.config.policy.id != legacy.id {
        all.push(legacy);
    }
    if state.config.policy.id == Policy::model().id {
        all.push(Policy::published_strict());
    }
    all
}

/// Include stale pilot revisions after an engine upgrade, even for inactive accounts.
pub async fn queue_unpublished(state: &AppState) -> sqlx::Result<u64> {
    Ok(sqlx::query(
        "INSERT INTO dirty_users (user_id) SELECT id FROM users u WHERE NOT EXISTS
             (SELECT 1 FROM current_ledgers c JOIN ledgers l USING (user_id,policy_id,revision)
              WHERE c.user_id = u.id AND c.policy_id = $1 AND ($1 NOT IN ('strict-v4','strict-v5') OR l.engine_version=$2))
         ON CONFLICT (user_id) DO NOTHING",
    )
    .bind(&state.config.policy.id)
    .bind(tandem_engine::ENGINE_VERSION)
    .execute(&state.db)
    .await?
    .rows_affected())
}

pub async fn mark_dirty(
    state: &AppState,
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
) -> sqlx::Result<()> {
    sqlx::query("SELECT tandem_queue_recount($1,$2,$3)")
        .bind(user)
        .bind(state.config.recount_after.as_millis() as i64)
        .bind(state.config.recompute_on_read)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Someone is reading this member's figures, so their pending recount stops waiting. Only matters when the wait
/// was set longer than the default to coalesce more.
pub async fn hurry(state: &AppState, user: Uuid) -> sqlx::Result<()> {
    if state.config.recount_after > DEBOUNCE {
        sqlx::query("UPDATE dirty_users SET due_at = now() WHERE user_id = $1 AND due_at > now()")
            .bind(user)
            .execute(&state.db)
            .await?;
    }
    Ok(())
}

// Materialize the bounded, ordered candidates *before* trying advisory locks. The
// outer LIMIT stops after the first success. No dirty row is locked during replay,
// so uploads can still advance seq and prevent finish() from clearing newer work.
async fn claim_due(tx: &mut Transaction<'_, Postgres>) -> sqlx::Result<Option<(Uuid, i64, i64)>> {
    let user: Option<Uuid> = sqlx::query_scalar(
        "WITH due AS MATERIALIZED (
             SELECT user_id FROM dirty_users WHERE due_at <= now()
             ORDER BY due_at, user_id LIMIT 32
         )
         SELECT user_id FROM due
         WHERE pg_try_advisory_xact_lock(hashtextextended(user_id::text, 0))
         LIMIT 1",
    )
    .fetch_optional(&mut **tx)
    .await?;
    let Some(user) = user else {
        return Ok(None);
    };
    // Use a fresh statement after taking the lock. The previous worker may have deleted
    // the candidate since our snapshot, and a new queue row restarts at sequence one.
    sqlx::query_as(
        "SELECT user_id, seq, generation FROM dirty_users WHERE user_id = $1 AND due_at <= now()",
    )
    .bind(user)
    .fetch_optional(&mut **tx)
    .await
}

async fn retry_failed(
    db: &sqlx::PgPool,
    user: Uuid,
    seq: i64,
    generation: i64,
) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE dirty_users SET due_at = now() + $2 * interval '1 millisecond'
                 WHERE user_id = $1 AND seq = $3 AND generation = $4",
    )
    .bind(user)
    .bind(RETRY.as_millis() as i64)
    .bind(seq)
    .bind(generation)
    .execute(db)
    .await?;
    Ok(())
}

/// Takes one due user, if any, and recomputes them. Safe to run from several workers at once.
pub async fn run_one(state: &AppState) -> anyhow::Result<bool> {
    run_next(state, false).await
}

// Only the continuous worker has a running outbox pump. One-shot callers
// and catch-up on reads still notify synchronously.
async fn run_next(state: &AppState, defer_wake: bool) -> anyhow::Result<bool> {
    let mut db = state.db.acquire().await?;
    let mut tx = db.begin().await?;
    if let Some((user, seq, generation)) = claim_due(&mut tx).await? {
        match finish(state, tx, user, seq, generation, defer_wake).await {
            Ok(true) => db.close_on_drop(),
            Ok(false) => {}
            Err(error) => {
                // Given back first, since a pool of one has no other to retry with.
                drop(db);
                retry_failed(&state.db, user, seq, generation).await?;
                return Err(error);
            }
        }
        return Ok(true);
    }
    tx.rollback().await?;
    drop(db);
    // Nothing is waiting, so bring one member's experiments up to date if they have fallen behind.
    if let Some(user) = checkpoints::behind(state).await? {
        let mut db = state.db.acquire().await?;
        let mut tx = db.begin().await?;
        let free: bool =
            sqlx::query_scalar("SELECT pg_try_advisory_xact_lock(hashtextextended($1, 0))")
                .bind(user.to_string())
                .fetch_one(&mut *tx)
                .await?;
        if free {
            let large = recompute(state, &mut tx, user).await?;
            notify_revision(&mut tx, user).await?;
            tx.commit().await?;
            if large {
                db.close_on_drop();
            }
            return Ok(true);
        }
    }
    Ok(false)
}

/// Recalculates one member now if they have input waiting, without the debounce. Another process already doing it
/// holds the claim, and then this read shows the figures as they were.
pub async fn catch_up(state: &AppState, user: Uuid) -> anyhow::Result<()> {
    let mut db = state.db.acquire().await?;
    let mut tx = db.begin().await?;
    if let Some((seq, generation)) = claim_version(&mut tx, user).await?
        && finish(state, tx, user, seq, generation, false).await?
    {
        db.close_on_drop();
    }
    Ok(())
}

/// Claims a member's waiting work until `tx` ends, and returns its sequence. The claim is the lock `recompute`
/// takes, never a lock on the queue row: every upload updates that row and must not wait for a recompute.
pub async fn claim(tx: &mut Transaction<'_, Postgres>, user: Uuid) -> sqlx::Result<Option<i64>> {
    Ok(claim_version(tx, user).await?.map(|(seq, _)| seq))
}

async fn claim_version(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
) -> sqlx::Result<Option<(i64, i64)>> {
    let free: bool =
        sqlx::query_scalar("SELECT pg_try_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(user.to_string())
            .fetch_one(&mut **tx)
            .await?;
    if !free {
        return Ok(None);
    }
    sqlx::query_as("SELECT seq, generation FROM dirty_users WHERE user_id = $1")
        .bind(user)
        .fetch_optional(&mut **tx)
        .await
}

/// Recomputes a member `tx` has claimed, clears their queue row and tells open dashboards. True when it stored a
/// large result; see `LARGE_RESULT`.
async fn finish(
    state: &AppState,
    mut tx: Transaction<'_, Postgres>,
    user: Uuid,
    seq: i64,
    generation: i64,
    defer_wake: bool,
) -> anyhow::Result<bool> {
    let large = recompute_locked(state, &mut tx, user).await?;
    // Input that arrived meanwhile bumped seq, so its work stays queued.
    if defer_wake {
        crate::stream::queue_wake(&mut tx, user, seq, generation).await?;
    } else {
        sqlx::query("DELETE FROM dirty_users WHERE user_id = $1 AND seq = $2 AND generation = $3")
            .bind(user)
            .bind(seq)
            .bind(generation)
            .execute(&mut *tx)
            .await?;
        notify_revision(&mut tx, user).await?;
    }
    tx.commit().await?;
    Ok(large)
}

async fn notify_revision(tx: &mut Transaction<'_, Postgres>, user: Uuid) -> sqlx::Result<()> {
    sqlx::query("SELECT pg_notify('tandem_revision', $1)")
        .bind(user.to_string())
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// The first read of a member who has no ledger yet computes one at once.
pub async fn ensure_ledger(state: &AppState, user: Uuid) -> anyhow::Result<()> {
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM current_ledgers WHERE user_id = $1 AND policy_id = $2)",
    )
    .bind(user)
    .bind(&state.config.policy.id)
    .fetch_one(&state.db)
    .await?;
    if !exists {
        let mut tx = state.db.begin().await?;
        recompute(state, &mut tx, user).await?;
        tx.commit().await?;
    }
    Ok(())
}

/// Recomputes one member. True when it stored a large result; see `LARGE_RESULT`.
pub async fn recompute(
    state: &AppState,
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
) -> anyhow::Result<bool> {
    // One recompute per member at a time, whichever process runs it.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(user.to_string())
        .execute(&mut **tx)
        .await?;
    recompute_locked(state, tx, user).await
}

async fn recompute_locked(
    state: &AppState,
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
) -> anyhow::Result<bool> {
    let cutoff = chrono::Utc::now().timestamp_millis();
    let boundary = retention::boundary(tx, user).await?;
    let resumed = match state.config.policy.id == Policy::model().id {
        true => None,
        false => checkpoints::resume(state, tx, user, cutoff).await?,
    };
    if let Some(resumed) = resumed {
        // Only the published figure. The experiments are brought up to date by the next full replay.
        let large = publish(tx, user, &resumed.ledger, boundary, true, &resumed.inputs).await?;
        if resumed.event_count > 5_000 {
            drop(resumed);
            tokio::task::spawn_blocking(crate::memory::give_back).await?;
        }
        return Ok(large);
    }
    // A tolerated future variant is still an identity contradiction today.
    // Withhold that whole identity until both variants enter the same cutoff.
    // The uncorrelated generation subquery runs once under the very same
    // snapshot as the full history. No extra round trip or lock during replay.
    let by_model = state.config.policy.id == Policy::model().id;
    let keep_checkpoint = !state.config.full_replay_every.is_zero() && !by_model;
    let rows: Vec<(sqlx::types::Json<Envelope>, Option<i64>)> = sqlx::query_as(
        "SELECT envelope, (SELECT revision FROM evidence_revisions WHERE user_id = $1)
         FROM tandem_replay_events WHERE user_id = $1
           AND (device_id,event_id) NOT IN
             (SELECT device_id,event_id FROM events WHERE user_id=$1 AND occurred_at_ms>$2)",
    )
    .bind(user)
    .bind(cutoff)
    .fetch_all(&mut **tx)
    .await?;
    let generation = rows.first().and_then(|row| row.1);
    let policies = policies(state);
    let published = state.config.policy.clone();
    // A model reads the whole history, so its figure cannot resume from a checkpoint.
    if by_model && rows.len() > OFFICIAL_MODEL_EVENTS {
        tracing::warn!(user = %user, events = rows.len(), "history too long for the model; the rules count it");
    }
    let model = (by_model && rows.len() <= OFFICIAL_MODEL_EVENTS)
        .then(|| crate::shadow::serving(state, user, Mode::Strict))
        .flatten()
        // A figure programs read needs a release the registry approved. A signature alone is not approval.
        .filter(|bundle| state.config.may_publish(bundle));
    // The engine is CPU work over the whole history, so it must not hold up a thread that serves requests.
    let (events, inputs, ledgers, point) = tokio::task::spawn_blocking(move || {
        let mut events: Vec<Event> = rows
            .into_iter()
            .map(|(row, _)| Event::check(row.0))
            .collect::<Result<_, _>>()?;
        events.sort_unstable_by_key(|e| {
            let env = &e.envelope;
            (env.occurred_at_ms, env.device_id, env.event_id)
        });
        let (inputs, mut ledgers) = compute_batch(&events, &policies, cutoff);
        if by_model {
            crate::shadow::official(&mut ledgers[0], user, &events, model.as_deref())?;
        }
        let point = keep_checkpoint
            .then(|| checkpoints::prepare(&events, &published, cutoff))
            .flatten();
        anyhow::Ok((events, inputs, ledgers, point))
    })
    .await??;
    let long = events.len() > 5_000;
    let mut large = false;
    for ledger in ledgers {
        let published = ledger.policy_id == state.config.policy.id;
        large |= publish(tx, user, &ledger, boundary, published, &inputs).await?;
    }
    if keep_checkpoint {
        checkpoints::save(tx, user, generation, point).await?;
    }
    if experiments_wanted(state, tx, user).await? {
        shadow_pass(state, tx, user, events, cutoff, boundary, &inputs).await;
    } else {
        drop(events);
    }
    if long {
        tokio::task::spawn_blocking(crate::memory::give_back).await?;
    }
    Ok(large || long)
}

/// Whether anyone is looking at this member's stored experiment. It costs far more than the count itself, so it
/// is not kept up to date for people who never open it.
async fn experiments_wanted(
    state: &AppState,
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
) -> sqlx::Result<bool> {
    let Some(idle) = state.config.experiments_idle_after else {
        return Ok(true);
    };
    sqlx::query_scalar(
        "SELECT coalesce(experiments_seen_at > now() - $2 * interval '1 second', false) FROM users WHERE id = $1",
    )
    .bind(user)
    .bind(idle.as_secs() as i64)
    .fetch_one(&mut **tx)
    .await
}

/// The owner-only weighted ledger, after the published ones and inside a savepoint.
///
/// A rejected row aborts a PostgreSQL transaction, so without the savepoint a shadow failure would take the
/// published revision with it. Instead the shadow's own writes are undone and the published work stands, which is
/// what "shadow fails open" has to mean here (13.3, acceptance M22). Nothing published reads shadow tables, so a
/// pass that never succeeds changes no figure anyone else can see (M47).
async fn shadow_pass(
    state: &AppState,
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    events: Vec<Event>,
    cutoff: i64,
    boundary: i64,
    inputs: &str,
) {
    if sqlx::query("SAVEPOINT shadow_ledger")
        .execute(&mut **tx)
        .await
        .is_err()
    {
        return;
    }
    match crate::shadow::record(state, tx, user, events, cutoff, boundary, inputs).await {
        Ok(revision) => {
            tracing::debug!(user = %user, revision, "shadow ledger recorded");
            let _ = sqlx::query("RELEASE SAVEPOINT shadow_ledger")
                .execute(&mut **tx)
                .await;
        }
        Err(error) => {
            tracing::warn!(user = %user, %error, "shadow ledger skipped, published ledger unaffected");
            let _ = sqlx::query("ROLLBACK TO SAVEPOINT shadow_ledger")
                .execute(&mut **tx)
                .await;
            let _ = sqlx::query("RELEASE SAVEPOINT shadow_ledger")
                .execute(&mut **tx)
                .await;
        }
    }
}

/// Stores a ledger as a new revision only when its result changed. True when that was a large one.
async fn publish(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    ledger: &Ledger,
    boundary: i64,
    announce: bool,
    inputs: &str,
) -> anyhow::Result<bool> {
    let kind = |k: Kind| {
        serde_json::to_value(k)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default()
    };
    let mut spans: Vec<SpanRow> = ledger
        .spans
        .iter()
        .map(|s| SpanRow {
            project: s.project,
            start: s.span.start,
            end: s.span.end,
            kind: kind(s.kind),
            reason: s.reason.code().to_owned(),
            weight_ppm: s.weight_ppm as i32,
        })
        .collect();
    let mut detail = serde_json::json!({
        "projects": ledger.projects,
        "findings": ledger.findings,
        "agent_wall": ledger.agent_wall,
        "runs": ledger.runs,
        "conflicts": ledger.conflicts,
        "metric_definition": ledger.metric_definition,
    });
    if boundary > 0 {
        retention::carry_forward(
            tx,
            user,
            &ledger.policy_id,
            boundary,
            &mut spans,
            &mut detail,
        )
        .await?;
    }
    let current = sqlx::query(
        "SELECT l.revision, l.content_digest, (l.detail->>'v2_before_ms')::bigint AS v2_before_ms FROM current_ledgers c JOIN ledgers l USING (user_id, policy_id, revision)
         WHERE c.user_id = $1 AND c.policy_id = $2",
    )
    .bind(user)
    .bind(&ledger.policy_id)
    .fetch_optional(&mut **tx)
    .await?;
    if matches!(ledger.policy_id.as_str(), "strict-v4" | "strict-v5") {
        let saved = if ledger.policy_id == "strict-v5" && current.is_none() {
            // Retention may since have removed the first measured prompt.
            // Never move the previous publication's compatibility boundary.
            sqlx::query_scalar::<_, Option<i64>>(
                "SELECT (l.detail->>'v2_before_ms')::bigint FROM current_ledgers c
                 JOIN ledgers l USING(user_id,policy_id,revision)
                 WHERE c.user_id=$1 AND c.policy_id='strict-v4'",
            )
            .bind(user)
            .fetch_optional(&mut **tx)
            .await?
            .flatten()
        } else {
            current.as_ref().and_then(|row| row.get("v2_before_ms"))
        };
        retention::preserve_v2(tx, user, boundary, saved, &mut spans, &mut detail).await?;
    }
    let (content, large) = {
        use sha2::{Digest, Sha256};
        let value = serde_json::json!({"spans": spans, "detail": detail, "policy": ledger.policy_digest, "engine": ledger.engine_version});
        let text = value.to_string();
        let large = text.len() > LARGE_RESULT;
        (Sha256::digest(text.as_bytes()).to_vec(), large)
    };
    if let Some(row) = &current {
        if row.get::<Vec<u8>, _>("content_digest") == content {
            sqlx::query(
                "UPDATE current_ledgers SET as_of = now(), input_digest = $3, input_cutoff_ms = $4
                 WHERE user_id = $1 AND policy_id = $2",
            )
            .bind(user)
            .bind(&ledger.policy_id)
            .bind(inputs)
            .bind(ledger.cutoff_ms)
            .execute(&mut **tx)
            .await?;
            return Ok(false);
        }
    }
    // The first count under a new policy replaces its predecessor. Compare against it even for projects that lost all credit.
    // A client pins by revision number alone, so never reuse the old number on the switch.
    let previous = if announce
        && current.is_none()
        && matches!(
            ledger.policy_id.as_str(),
            "strict-v2" | "strict-v4" | "strict-v5"
        ) {
        retention::predecessor(tx, user, &ledger.policy_id).await?
    } else {
        ledger.policy_id.clone()
    };
    // The pointer references the exact row inserted here. Chunks, scoped
    // notifications and pruning are still in the same transaction.
    let revision: i64 = sqlx::query_scalar(
        "WITH next AS (
             SELECT coalesce(max(revision), 0) + 1 AS rev FROM ledgers
             WHERE user_id = $1 AND (policy_id IN ($2, $3) OR ($2='strict-v4' AND policy_id='strict-v2')
                OR ($2='strict-v5' AND policy_id IN ('strict-v1','strict-v2','strict-v4')))
         ), saved AS (
             INSERT INTO ledgers (user_id, policy_id, revision, policy_digest, engine_version,
                content_digest, ledger_digest, cutoff_ms, detail, input_digest)
             SELECT $1, $2, rev, $4, $5, $6, $7, $8, $9, $10 FROM next
             RETURNING user_id, policy_id, revision, input_digest, cutoff_ms
         )
         INSERT INTO current_ledgers (user_id, policy_id, revision, input_digest, input_cutoff_ms)
         SELECT user_id, policy_id, revision, input_digest, cutoff_ms FROM saved
         ON CONFLICT (user_id, policy_id) DO UPDATE SET revision = excluded.revision, as_of = now(),
         input_digest = excluded.input_digest, input_cutoff_ms = excluded.input_cutoff_ms
         RETURNING revision",
    )
    .bind(user)
    .bind(&ledger.policy_id)
    .bind(&previous)
    .bind(&ledger.policy_digest)
    .bind(&ledger.engine_version)
    .bind(content)
    .bind(&ledger.digest)
    .bind(ledger.cutoff_ms)
    .bind(detail)
    .bind(inputs)
    .fetch_one(&mut **tx)
    .await?;
    write_chunks(tx, user, &ledger.policy_id, revision, &spans).await?;
    if announce {
        webhooks::time_updated(tx, user, &previous, &ledger.policy_id, revision).await?;
        webhooks::measurements_superseded(tx, user, &ledger.policy_id, revision).await?;
    }
    // Superseded revisions go unless a live measurement still points at them.
    sqlx::query(
        "DELETE FROM ledgers l WHERE l.user_id = $1 AND l.policy_id = $2 AND l.revision < $3
         AND NOT EXISTS (SELECT 1 FROM measurements m WHERE m.user_id = l.user_id AND m.policy_id = l.policy_id AND m.revision = l.revision)",
    )
    .bind(user)
    .bind(&ledger.policy_id)
    .bind(revision)
    .execute(&mut **tx)
    .await?;
    prune_chunks(tx, user, &ledger.policy_id).await?;
    Ok(large)
}

/// The hash that says one day's credit is the same in two revisions. It covers the same lines, in the same order, as
/// the backfill in migration 0011, so a day carried over from before chunks existed still reads as unchanged.
fn chunk_digest(rows: &[&SpanRow]) -> Vec<u8> {
    use sha2::{Digest, Sha256};
    let mut sorted: Vec<&SpanRow> = rows.to_vec();
    sorted.sort_by(|a, b| {
        a.project
            .cmp(&b.project)
            .then(a.start.cmp(&b.start))
            .then(a.end.cmp(&b.end))
            .then(a.kind.as_str().cmp(b.kind.as_str()))
            .then(a.reason.as_str().cmp(b.reason.as_str()))
    });
    let text: Vec<String> = sorted
        .iter()
        .map(|s| {
            let line = format!(
                "{}|{}|{}|{}|{}",
                s.project,
                s.start,
                s.end,
                s.kind.as_str(),
                s.reason.as_str()
            );
            match crate::retention::is_full(&s.weight_ppm) {
                true => line,
                false => format!("{line}|{}", s.weight_ppm),
            }
        })
        .collect();
    Sha256::digest(text.join("\n").as_bytes()).to_vec()
}

/// The starts of the first two spans in a revision that credit the same moment twice, if any. Spans that merely
/// touch are fine, and the order the revision arrives in does not matter.
fn first_overlap(spans: &[SpanRow]) -> Option<(i64, i64)> {
    let mut ordered: Vec<&SpanRow> = spans.iter().collect();
    ordered.sort_by_key(|s| (s.start, s.end));
    ordered
        .windows(2)
        .find(|w| w[1].start < w[0].end)
        .map(|w| (w[0].start, w[1].start))
}

/// Stores a revision's credit as per-day chunks, writing rows only for the days that differ from what is live.
/// How much time one stored chunk of credit covers (migration 0021).
const CHUNK_MS: i64 = 3_600_000;

async fn write_chunks(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    policy: &str,
    revision: i64,
    spans: &[SpanRow],
) -> anyhow::Result<()> {
    // A chunk holds the spans starting in its hour, so its exclusion constraint only sees one hour. Two spans in
    // different chunks that overlap would slip past it, so the whole revision is checked here instead.
    if let Some(pair) = first_overlap(spans) {
        anyhow::bail!(
            "revision {revision} credits {} and {} twice over, which no ledger may hold",
            pair.0,
            pair.1
        );
    }
    let mut days: BTreeMap<i64, Vec<&SpanRow>> = BTreeMap::new();
    for span in spans {
        days.entry(span.start.div_euclid(CHUNK_MS) * CHUNK_MS)
            .or_default()
            .push(span);
    }
    let live: BTreeMap<i64, Vec<u8>> = sqlx::query_as(
        "SELECT day, digest FROM credit_chunks WHERE user_id = $1 AND policy_id = $2 AND to_revision IS NULL",
    )
    .bind(user)
    .bind(policy)
    .fetch_all(&mut **tx)
    .await?
    .into_iter()
    .collect();

    let fresh: Vec<(i64, Vec<u8>)> = days
        .iter()
        .filter_map(|(day, rows)| {
            let digest = chunk_digest(rows);
            (live.get(day) != Some(&digest)).then_some((*day, digest))
        })
        .collect();
    let closing: Vec<i64> = fresh
        .iter()
        .map(|(day, _)| *day)
        .chain(live.keys().filter(|day| !days.contains_key(day)).copied())
        .collect();
    if !closing.is_empty() {
        sqlx::query(
            "UPDATE credit_chunks SET to_revision = $3
             WHERE user_id = $1 AND policy_id = $2 AND to_revision IS NULL AND day = ANY($4::bigint[])",
        )
        .bind(user)
        .bind(policy)
        .bind(revision)
        .bind(&closing)
        .execute(&mut **tx)
        .await?;
    }
    if fresh.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO credit_chunks (user_id, policy_id, day, from_revision, to_revision, digest)
         SELECT $1, $2, d, $3, NULL, g FROM unnest($4::bigint[], $5::bytea[]) AS t(d, g)",
    )
    .bind(user)
    .bind(policy)
    .bind(revision)
    .bind(fresh.iter().map(|(day, _)| *day).collect::<Vec<_>>())
    .bind(
        fresh
            .iter()
            .map(|(_, digest)| digest.clone())
            .collect::<Vec<_>>(),
    )
    .execute(&mut **tx)
    .await?;
    let rows: Vec<(i64, Uuid, i64, i64, &str, &str, i32)> = fresh
        .iter()
        .flat_map(|(day, _)| {
            days[day].iter().map(move |s| {
                (
                    *day,
                    s.project,
                    s.start,
                    s.end,
                    s.kind.as_str(),
                    s.reason.as_str(),
                    s.weight_ppm,
                )
            })
        })
        .collect();
    sqlx::query(
        "INSERT INTO credit_chunk_spans (user_id, policy_id, day, from_revision, project_id, span, kind, reason, weight_ppm)
         SELECT $1, $2, d, $3, p, int8range(a, b), k, r, w
         FROM unnest($4::bigint[], $5::uuid[], $6::bigint[], $7::bigint[], $8::text[], $9::text[], $10::int[]) AS t(d, p, a, b, k, r, w)",
    )
    .bind(user)
    .bind(policy)
    .bind(revision)
    .bind(rows.iter().map(|r| r.0).collect::<Vec<_>>())
    .bind(rows.iter().map(|r| r.1).collect::<Vec<_>>())
    .bind(rows.iter().map(|r| r.2).collect::<Vec<_>>())
    .bind(rows.iter().map(|r| r.3).collect::<Vec<_>>())
    .bind(rows.iter().map(|r| r.4).collect::<Vec<_>>())
    .bind(rows.iter().map(|r| r.5).collect::<Vec<_>>())
    .bind(rows.iter().map(|r| r.6).collect::<Vec<_>>())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Drops the chunk versions no remaining revision of this ledger can read.
async fn prune_chunks(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    policy: &str,
) -> sqlx::Result<()> {
    sqlx::query(
        "DELETE FROM credit_chunks c WHERE c.user_id = $1 AND c.policy_id = $2 AND NOT EXISTS (
           SELECT 1 FROM ledgers l WHERE l.user_id = c.user_id AND l.policy_id = c.policy_id
             AND l.revision >= c.from_revision AND l.revision < coalesce(c.to_revision, 9223372036854775807))",
    )
    .bind(user)
    .bind(policy)
    .execute(&mut **tx)
    .await
    .map(|_: sqlx::postgres::PgQueryResult| ())
}

/// The worker loop: recompute whatever is due, expire old data hourly, then sleep briefly.
/// `workers` counting loops, the first of which also runs retention. A member is only ever claimed by one.
pub async fn work_with(state: AppState, workers: u32) {
    let mut others = tokio::task::JoinSet::new();
    others.spawn(crate::learning::work(state.db.clone()));
    for _ in 1..workers {
        let state = state.clone();
        others.spawn(async move {
            loop {
                step(&state).await;
            }
        });
    }
    // Dropping this future stops the others with it.
    work(state).await
}

async fn step(state: &AppState) {
    match run_next(state, true).await {
        Ok(true) => {}
        Ok(false) => tokio::time::sleep(Duration::from_millis(500)).await,
        Err(error) => {
            tracing::error!(%error, "reconciliation failed");
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }
}

pub async fn work(state: AppState) {
    tokio::join!(crate::stream::send_wakes(state.db.clone()), maintain(state));
}

async fn maintain(state: AppState) {
    let mut expired_at: Option<std::time::Instant> = None;
    loop {
        if expired_at.is_none_or(|at| at.elapsed() >= Duration::from_secs(3600)) {
            expired_at = Some(std::time::Instant::now());
            match retention::expire(&state, chrono::Utc::now().timestamp_millis()).await {
                Ok(summary) => tracing::info!(?summary, "retention finished"),
                Err(error) => tracing::error!(%error, "retention failed"),
            }
        }
        step(&state).await;
    }
}

#[cfg(test)]
mod tests {
    use super::{SpanRow, chunk_digest, first_overlap};
    use tandem_engine::DAY_MS;
    use uuid::Uuid;

    #[sqlx::test(migrations = false)]
    async fn due_claim_skips_busy_members_and_takes_only_one_lock(db: sqlx::PgPool) {
        sqlx::query(
            "CREATE TABLE dirty_users (user_id uuid PRIMARY KEY, seq bigint, due_at timestamptz, generation bigint GENERATED ALWAYS AS IDENTITY)",
        )
        .execute(&db)
        .await
        .unwrap();
        let [a, b, c, later] = [1, 2, 3, 4].map(Uuid::from_u128);
        for (user, seconds) in [(a, -3_i32), (b, -2), (c, -1), (later, 3600)] {
            sqlx::query("INSERT INTO dirty_users VALUES ($1, 3, now() + $2 * interval '1 second')")
                .bind(user)
                .bind(seconds)
                .execute(&db)
                .await
                .unwrap();
        }
        let mut first = db.begin().await.unwrap();
        let mut second = db.begin().await.unwrap();
        let mut third = db.begin().await.unwrap();
        assert_eq!(super::claim(&mut first, a).await.unwrap(), Some(3));
        assert_eq!(
            super::claim_due(&mut second).await.unwrap(),
            Some((b, 3, 2))
        );
        assert_eq!(super::claim_due(&mut third).await.unwrap(), Some((c, 3, 3)));
        // Simulate another upload while the worker computes. It cannot wait on a queue row lock.
        sqlx::query("SET LOCAL lock_timeout='500ms'")
            .execute(&mut *first)
            .await
            .unwrap();
        sqlx::query("UPDATE dirty_users SET seq=seq+1 WHERE user_id=$1")
            .bind(b)
            .execute(&mut *first)
            .await
            .unwrap();
        first.commit().await.unwrap();
        let mut next = db.begin().await.unwrap();
        assert_eq!(super::claim_due(&mut next).await.unwrap(), Some((a, 3, 1)));
        second.rollback().await.unwrap();
        let mut retry = db.begin().await.unwrap();
        assert_eq!(super::claim_due(&mut retry).await.unwrap(), Some((b, 4, 2)));
        let mut idle = db.begin().await.unwrap();
        assert_eq!(super::claim_due(&mut idle).await.unwrap(), None);
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn late_retry_never_postpones_a_recreated_queue_row(db: sqlx::PgPool) {
        let user = Uuid::new_v4();
        sqlx::query("INSERT INTO users(id,handle) VALUES ($1,'retry-test')")
            .bind(user)
            .execute(&db)
            .await
            .unwrap();
        let enqueue = "INSERT INTO dirty_users(user_id, due_at) VALUES ($1,now())";
        sqlx::query(enqueue).bind(user).execute(&db).await.unwrap();
        let mut worker = db.begin().await.unwrap();
        let (_, seq, generation) = super::claim_due(&mut worker).await.unwrap().unwrap();
        worker.rollback().await.unwrap();
        // Another worker finishes, then an upload reuses seq=1 before our failed worker retries.
        sqlx::query("DELETE FROM dirty_users WHERE user_id=$1")
            .bind(user)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(enqueue).bind(user).execute(&db).await.unwrap();
        let mut old = db.begin().await.unwrap();
        crate::stream::queue_wake(&mut old, user, seq, generation)
            .await
            .unwrap();
        old.commit().await.unwrap();
        super::retry_failed(&db, user, seq, generation)
            .await
            .unwrap();
        let mut next = db.begin().await.unwrap();
        let (_, new_seq, new_generation) = super::claim_due(&mut next).await.unwrap().unwrap();
        assert_eq!(new_seq, seq);
        assert_ne!(new_generation, generation);
        next.rollback().await.unwrap();
        super::retry_failed(&db, user, new_seq, new_generation)
            .await
            .unwrap();
        let mut idle = db.begin().await.unwrap();
        assert!(super::claim_due(&mut idle).await.unwrap().is_none());
    }

    fn span(project: Uuid, start: i64, end: i64) -> SpanRow {
        SpanRow {
            project,
            start,
            end,
            kind: "direct".to_owned(),
            reason: "HUMAN_EDIT".to_owned(),
            weight_ppm: crate::retention::FULL,
        }
    }

    #[test]
    fn a_revision_that_credits_one_moment_twice_is_refused() {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        // Across a day boundary, which is the case the per-chunk exclusion in the database cannot see.
        assert_eq!(
            first_overlap(&[
                span(a, DAY_MS - 10, DAY_MS + 10),
                span(b, DAY_MS + 5, DAY_MS + 20)
            ]),
            Some((DAY_MS - 10, DAY_MS + 5))
        );
        // A span swallowed by a longer one that started before it, and one sharing a start.
        assert_eq!(
            first_overlap(&[
                span(a, 0, 100),
                span(b, 10, 20),
                span(a, 200, 300),
                span(b, 210, 220)
            ]),
            Some((0, 10))
        );
        assert_eq!(
            first_overlap(&[span(a, 50, 60), span(b, 50, 90)]),
            Some((50, 50))
        );
    }

    #[test]
    fn credit_that_only_touches_is_a_clean_revision() {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        assert_eq!(
            first_overlap(&[
                span(a, 0, 10),
                span(b, 10, 20),
                span(a, DAY_MS, DAY_MS + 5),
                span(b, DAY_MS + 5, DAY_MS + 6)
            ]),
            None
        );
        assert_eq!(first_overlap(&[]), None);
        assert_eq!(first_overlap(&[span(a, 0, 10)]), None);
    }

    #[test]
    fn a_day_digest_covers_its_spans_and_not_their_order() {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let one = vec![span(a, 0, 10), span(b, 20, 30)];
        let shuffled = vec![span(b, 20, 30), span(a, 0, 10)];
        assert_eq!(
            chunk_digest(&one.iter().collect::<Vec<_>>()),
            chunk_digest(&shuffled.iter().collect::<Vec<_>>())
        );
        // Same day, one extra minute of credit: a different digest, so the day is rewritten.
        let longer = vec![span(a, 0, 11), span(b, 20, 30)];
        assert_ne!(
            chunk_digest(&one.iter().collect::<Vec<_>>()),
            chunk_digest(&longer.iter().collect::<Vec<_>>())
        );
        // Nothing a chunk can hold is shared with another day's chunk.
        let other = vec![span(a, 0, 10), span(b, 20, 31)];
        assert_ne!(
            chunk_digest(&one.iter().collect::<Vec<_>>()),
            chunk_digest(&other.iter().collect::<Vec<_>>())
        );
    }
}
