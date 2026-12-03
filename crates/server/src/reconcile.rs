// SPDX-License-Identifier: AGPL-3.0-only
//! Recomputes ledgers with the one engine and publishes each change as a new revision, atomically.

use crate::AppState;
use crate::retention::{self, Row as SpanRow};
use crate::webhooks;
use sqlx::{Postgres, Row, Transaction};
use std::time::Duration;
use tandem_engine::{Kind, Ledger, Policy, compute};
use tandem_events::Event;
use uuid::Uuid;

/// How long after new input before recomputing, so a burst of batches costs one run.
const DEBOUNCE: Duration = Duration::from_secs(3);

/// The published policy, then shadow policies that only their owner may see.
pub fn policies(state: &AppState) -> Vec<Policy> {
    vec![state.config.policy.clone(), Policy::diminishing()]
}

pub async fn mark_dirty(
    state: &AppState,
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO dirty_users (user_id, due_at) VALUES ($1, now() + $2 * interval '1 millisecond')
         ON CONFLICT (user_id) DO UPDATE SET seq = dirty_users.seq + 1",
    )
    .bind(user)
    .bind(DEBOUNCE.as_millis() as i64)
    .execute(&mut **tx)
    .await?;
    if state.config.recompute_on_read {
        // Ask open dashboards to fetch the pending update without waiting for a worker.
        notify_revision(tx, user).await?;
    }
    Ok(())
}

/// Takes one due user, if any, and recomputes them. Safe to run from several workers at once.
pub async fn run_one(state: &AppState) -> anyhow::Result<bool> {
    let mut tx = state.db.begin().await?;
    let Some(row) = sqlx::query(
        "SELECT user_id, seq FROM dirty_users WHERE due_at <= now() ORDER BY due_at
         FOR UPDATE SKIP LOCKED LIMIT 1",
    )
    .fetch_optional(&mut *tx)
    .await?
    else {
        return Ok(false);
    };
    let user: Uuid = row.get("user_id");
    let seq: i64 = row.get("seq");
    finish(state, tx, user, seq).await?;
    Ok(true)
}

/// Recalculates one member now if they have input waiting, without the debounce. Another process already doing it
/// holds the row, and then this read shows the figures as they were.
pub async fn catch_up(state: &AppState, user: Uuid) -> anyhow::Result<()> {
    let mut tx = state.db.begin().await?;
    let seq: Option<i64> =
        sqlx::query_scalar("SELECT seq FROM dirty_users WHERE user_id = $1 FOR UPDATE SKIP LOCKED")
            .bind(user)
            .fetch_optional(&mut *tx)
            .await?;
    if let Some(seq) = seq {
        finish(state, tx, user, seq).await?;
    }
    Ok(())
}

/// Recomputes a member whose queue row `tx` holds, clears the row and tells open dashboards.
async fn finish(
    state: &AppState,
    mut tx: Transaction<'_, Postgres>,
    user: Uuid,
    seq: i64,
) -> anyhow::Result<()> {
    recompute(state, &mut tx, user).await?;
    // Input that arrived meanwhile bumped seq, so its work stays queued.
    sqlx::query("DELETE FROM dirty_users WHERE user_id = $1 AND seq = $2")
        .bind(user)
        .bind(seq)
        .execute(&mut *tx)
        .await?;
    notify_revision(&mut tx, user).await?;
    tx.commit().await?;
    Ok(())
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
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM current_ledgers WHERE user_id = $1)")
            .bind(user)
            .fetch_one(&state.db)
            .await?;
    if !exists {
        let mut tx = state.db.begin().await?;
        recompute(state, &mut tx, user).await?;
        tx.commit().await?;
    }
    Ok(())
}

pub async fn recompute(
    state: &AppState,
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
) -> anyhow::Result<()> {
    // One recompute per member at a time, whichever process runs it.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(user.to_string())
        .execute(&mut **tx)
        .await?;
    let rows: Vec<serde_json::Value> =
        sqlx::query_scalar("SELECT envelope FROM events WHERE user_id = $1 ORDER BY occurred_at_ms, device_id, event_id")
            .bind(user)
            .fetch_all(&mut **tx)
            .await?;
    let events: Vec<Event> = rows.iter().map(Event::parse).collect::<Result<_, _>>()?;
    let cutoff = chrono::Utc::now().timestamp_millis();
    let inputs = tandem_engine::input_digest(&events, cutoff);
    let boundary = retention::boundary(tx, user).await?;
    for policy in policies(state) {
        let ledger = compute(&events, &policy, cutoff);
        let published = ledger.policy_id == state.config.policy.id;
        publish(tx, user, &ledger, boundary, published, &inputs).await?;
    }
    Ok(())
}

/// Stores a ledger as a new revision only when its result changed.
async fn publish(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    ledger: &Ledger,
    boundary: i64,
    announce: bool,
    inputs: &str,
) -> anyhow::Result<()> {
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
    let content = {
        use sha2::{Digest, Sha256};
        let value = serde_json::json!({"spans": spans, "detail": detail, "policy": ledger.policy_digest, "engine": ledger.engine_version});
        Sha256::digest(value.to_string().as_bytes()).to_vec()
    };
    let current = sqlx::query(
        "SELECT l.revision, l.content_digest FROM current_ledgers c JOIN ledgers l USING (user_id, policy_id, revision)
         WHERE c.user_id = $1 AND c.policy_id = $2",
    )
    .bind(user)
    .bind(&ledger.policy_id)
    .fetch_optional(&mut **tx)
    .await?;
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
            return Ok(());
        }
    }
    // Which projects' credit differs from the revision being replaced.
    let changed: Vec<Uuid> = if announce {
        let before: Vec<(Uuid, i64, i64)> = sqlx::query_as(
            "SELECT s.project_id, count(*), sum(upper(s.span) - lower(s.span))::bigint FROM credit_spans s
             JOIN current_ledgers c USING (user_id, policy_id, revision) WHERE s.user_id = $1 AND s.policy_id = $2 GROUP BY 1",
        )
        .bind(user)
        .bind(&ledger.policy_id)
        .fetch_all(&mut **tx)
        .await?;
        let mut sums: std::collections::BTreeMap<Uuid, (i64, i64)> =
            before.into_iter().map(|(p, n, ms)| (p, (n, ms))).collect();
        let mut after: std::collections::BTreeMap<Uuid, (i64, i64)> = Default::default();
        for span in &spans {
            let entry = after.entry(span.project).or_default();
            entry.0 += 1;
            entry.1 += span.end - span.start;
        }
        let mut changed = Vec::new();
        for (project, sum) in after {
            if sums.remove(&project) != Some(sum) {
                changed.push(project);
            }
        }
        changed.extend(sums.into_keys());
        changed
    } else {
        Vec::new()
    };
    let revision: i64 = sqlx::query_scalar(
        "SELECT coalesce(max(revision), 0) + 1 FROM ledgers WHERE user_id = $1 AND policy_id = $2",
    )
    .bind(user)
    .bind(&ledger.policy_id)
    .fetch_one(&mut **tx)
    .await?;
    sqlx::query(
        "INSERT INTO ledgers (user_id, policy_id, revision, policy_digest, engine_version, content_digest, ledger_digest, cutoff_ms, detail, input_digest)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(user)
    .bind(&ledger.policy_id)
    .bind(revision)
    .bind(&ledger.policy_digest)
    .bind(&ledger.engine_version)
    .bind(content)
    .bind(&ledger.digest)
    .bind(ledger.cutoff_ms)
    .bind(detail)
    .bind(inputs)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "INSERT INTO credit_spans (user_id, policy_id, revision, project_id, span, kind, reason)
         SELECT $1, $2, $3, p, int8range(s, e), k, r
         FROM unnest($4::uuid[], $5::bigint[], $6::bigint[], $7::text[], $8::text[]) AS t(p, s, e, k, r)",
    )
    .bind(user)
    .bind(&ledger.policy_id)
    .bind(revision)
    .bind(spans.iter().map(|s| s.project).collect::<Vec<_>>())
    .bind(spans.iter().map(|s| s.start).collect::<Vec<_>>())
    .bind(spans.iter().map(|s| s.end).collect::<Vec<_>>())
    .bind(spans.iter().map(|s| s.kind.as_str()).collect::<Vec<_>>())
    .bind(spans.iter().map(|s| s.reason.as_str()).collect::<Vec<_>>())
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "INSERT INTO current_ledgers (user_id, policy_id, revision, input_digest, input_cutoff_ms) VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (user_id, policy_id) DO UPDATE SET revision = excluded.revision, as_of = now(),
         input_digest = excluded.input_digest, input_cutoff_ms = excluded.input_cutoff_ms",
    )
    .bind(user)
    .bind(&ledger.policy_id)
    .bind(revision)
    .bind(inputs)
    .bind(ledger.cutoff_ms)
    .execute(&mut **tx)
    .await?;
    if announce {
        webhooks::time_updated(tx, user, &changed, &ledger.policy_id, revision).await?;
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
    Ok(())
}

/// The worker loop: recompute whatever is due, expire old data hourly, then sleep briefly.
pub async fn work(state: AppState) {
    let mut expired_at: Option<std::time::Instant> = None;
    loop {
        if expired_at.is_none_or(|at| at.elapsed() >= Duration::from_secs(3600)) {
            expired_at = Some(std::time::Instant::now());
            match retention::expire(&state, chrono::Utc::now().timestamp_millis()).await {
                Ok(summary) => tracing::info!(?summary, "retention finished"),
                Err(error) => tracing::error!(%error, "retention failed"),
            }
        }
        match run_one(&state).await {
            Ok(true) => continue,
            Ok(false) => tokio::time::sleep(Duration::from_millis(500)).await,
            Err(error) => {
                tracing::error!(%error, "reconciliation failed");
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        }
    }
}
