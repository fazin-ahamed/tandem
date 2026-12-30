// SPDX-License-Identifier: AGPL-3.0-only
//! Data retention (PRD §17.1). Raw events are deleted once nothing can change what they produced; the credit they
//! produced stays, carried forward unchanged into every later revision.

use crate::{AppState, ingest, reconcile};
use serde::Serialize;
use serde_json::{Value, json};
use sqlx::{Postgres, Row as _, Transaction};
use std::collections::BTreeMap;
use tandem_engine::{DAY_MS, ProjectEvidence, Reason, Run, Span, Status, union};
use uuid::Uuid;

/// Raw events kept before the frozen boundary, so direction, rolling windows and evaluation horizons that reach
/// across it still compute the same: two policy windows of 24 hours.
const LOOKBACK_MS: i64 = 2 * DAY_MS;
/// Security access logs are kept this long.
const ACCESS_LOG_DAYS: i64 = 90;

/// The moment before which credit can no longer change: nothing older than the backfill window can arrive, and the
/// extra day covers bridges and evaluations reaching back from the oldest event that still can. A UTC midnight.
pub fn target(now_ms: i64) -> i64 {
    (now_ms - ingest::BACKFILL_MS - DAY_MS).div_euclid(DAY_MS) * DAY_MS
}

#[derive(Clone, Debug, Serialize)]
pub struct Row {
    pub project: Uuid,
    pub start: i64,
    pub end: i64,
    pub kind: String,
    pub reason: String,
    #[serde(skip_serializing_if = "is_full")]
    pub weight_ppm: i32,
}

pub(crate) const FULL: i32 = tandem_engine::PPM_SCALE as i32;

pub(crate) fn is_full(weight_ppm: &i32) -> bool {
    *weight_ppm == FULL
}

#[derive(Debug, Default)]
pub struct Summary {
    pub members: usize,
    pub events_deleted: u64,
}

/// Runs every retention rule once. Safe to run repeatedly and from several processes.
pub async fn expire(state: &AppState, now_ms: i64) -> anyhow::Result<Summary> {
    let boundary = target(now_ms);
    let drop_before = boundary - LOOKBACK_MS;
    let users: Vec<Uuid> =
        sqlx::query_scalar("SELECT DISTINCT user_id FROM events WHERE occurred_at_ms < $1")
            .bind(drop_before)
            .fetch_all(&state.db)
            .await?;
    let mut summary = Summary::default();
    for user in users {
        let mut tx = state.recounts.begin().await?;
        // Lock only rows due for retirement, before the fresh snapshot below.
        // An uploader of a conflicting variant takes KEY SHARE on the original.
        // Thus either the conflict is visible here or that writer must retry.
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM (SELECT 1 FROM events WHERE user_id=$1 AND occurred_at_ms<$2
             ORDER BY device_id,event_id FOR UPDATE) retiring",
        )
        .bind(user)
        .bind(drop_before)
        .fetch_one(&mut *tx)
        .await?;
        // First bring the ledger up to date while every event is still here, then freeze and delete.
        reconcile::recompute(state, &mut tx, user).await?;
        sqlx::query(
            "INSERT INTO retention (user_id, frozen_before_ms) VALUES ($1, $2)
             ON CONFLICT (user_id) DO UPDATE SET frozen_before_ms = greatest(retention.frozen_before_ms, excluded.frozen_before_ms)",
        )
        .bind(user)
        .bind(boundary)
        .execute(&mut *tx)
        .await?;
        // Only a partial expiry needs a marker. Existing statement triggers
        // invalidate checkpoints in the same transaction as the raw deletion.
        sqlx::query(
            "UPDATE events survivor SET retired_conflict=true
             FROM events retiring WHERE retiring.user_id=$1 AND retiring.occurred_at_ms<$2
               AND survivor.user_id=$1 AND survivor.device_id=retiring.device_id
               AND survivor.event_id=retiring.event_id AND survivor.occurred_at_ms>=$2
               AND NOT survivor.retired_conflict",
        )
        .bind(user)
        .bind(drop_before)
        .execute(&mut *tx)
        .await?;
        summary.events_deleted +=
            sqlx::query("DELETE FROM events WHERE user_id = $1 AND occurred_at_ms < $2")
                .bind(user)
                .bind(drop_before)
                .execute(&mut *tx)
                .await?
                .rows_affected();
        reconcile::recompute(state, &mut tx, user).await?;
        tx.commit().await?;
        summary.members += 1;
    }
    for sql in [
        "DELETE FROM tool_limits l USING devices d WHERE d.id=l.device_id AND (d.revoked_at IS NOT NULL OR l.updated_at <= now()-interval '24 hours')",
        "DELETE FROM login_codes WHERE expires_at < now()",
        "DELETE FROM sessions WHERE expires_at < now()",
        "DELETE FROM pairing_codes WHERE expires_at < now()",
        "DELETE FROM sign_in_states WHERE expires_at < now()",
        // Used codes and tokens stay until they expire, so a replay can still be caught.
        "DELETE FROM oauth_codes WHERE expires_at < now() - interval '1 day'",
        "DELETE FROM tokens WHERE expires_at < now()",
        "DELETE FROM measurements WHERE expires_at < now()",
        "DELETE FROM deliveries WHERE coalesce(delivered_at, dead_at) < now() - interval '30 days'",
        // A superseded revision goes once no measurement points at it.
        "DELETE FROM ledgers l WHERE NOT EXISTS (SELECT 1 FROM current_ledgers c WHERE (c.user_id, c.policy_id, c.revision) = (l.user_id, l.policy_id, l.revision))
           AND NOT EXISTS (SELECT 1 FROM measurements m WHERE (m.user_id, m.policy_id, m.revision) = (l.user_id, l.policy_id, l.revision))",
        // Chunks no remaining revision can read follow it; their spans cascade.
        "DELETE FROM credit_chunks c WHERE NOT EXISTS (
           SELECT 1 FROM ledgers l WHERE (l.user_id, l.policy_id) = (c.user_id, c.policy_id)
             AND l.revision >= c.from_revision AND l.revision < coalesce(c.to_revision, 9223372036854775807))",
    ] {
        sqlx::query(sql).execute(&state.db).await?;
    }
    sqlx::query("DELETE FROM time_reviews WHERE start_ms < $1")
        .bind(now_ms - 30 * DAY_MS)
        .execute(&state.db)
        .await?;
    sqlx::query("DELETE FROM research_contributions WHERE received_on < current_date - $1")
        .bind(crate::research::KEPT_DAYS)
        .execute(&state.db)
        .await?;
    sqlx::query("DELETE FROM access_log WHERE at < now() - $1 * interval '1 day'")
        .bind(ACCESS_LOG_DAYS)
        .execute(&state.db)
        .await?;
    Ok(summary)
}

pub(crate) async fn boundary(tx: &mut Transaction<'_, Postgres>, user: Uuid) -> sqlx::Result<i64> {
    Ok(
        sqlx::query_scalar("SELECT frozen_before_ms FROM retention WHERE user_id = $1")
            .bind(user)
            .fetch_optional(&mut **tx)
            .await?
            .unwrap_or(0),
    )
}

/// At rollout, remember when prompt measurement began. Only previously
/// published v2 spans can fill holes before then. The server's original
/// cutoff bounds the fallback even if no device ever reported a duration.
pub(crate) async fn preserve_v2(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    frozen: i64,
    saved: Option<i64>,
    spans: &mut Vec<Row>,
    detail: &mut Value,
) -> sqlx::Result<()> {
    let until = match saved {
        Some(t) => t,
        None => sqlx::query_scalar::<_, i64>(
            "SELECT least(coalesce(c.input_cutoff_ms,l.cutoff_ms),
                (SELECT min(e.occurred_at_ms - least(600000,
                    coalesce((e.envelope #>> '{payload,typed_ms}')::bigint,
                             (e.envelope #>> '{payload,composition_ms}')::bigint)))
                 FROM tandem_uncontested_events e WHERE e.user_id = c.user_id AND e.event_type='human.prompt.submit'
                    AND (e.envelope->'payload') ?| array['typed_ms','composition_ms']))
             FROM current_ledgers c JOIN ledgers l USING (user_id,policy_id,revision)
             WHERE c.user_id=$1 AND c.policy_id='strict-v2'
               AND EXISTS (SELECT 1 FROM tandem_uncontested_events e WHERE e.user_id=c.user_id
                 AND e.event_type='human.prompt.submit' AND e.occurred_at_ms <= coalesce(c.input_cutoff_ms,l.cutoff_ms)
                 AND NOT ((e.envelope->'payload') ?| array['typed_ms','composition_ms']))"
        )
        .bind(user)
        .fetch_optional(&mut **tx)
        .await?
        .unwrap_or(0),
    };
    detail["v2_before_ms"] = json!(until);
    if until <= frozen {
        return Ok(());
    }

    // Later uploads can add genuine evidence but never earn the legacy
    // hold. Prefer current evidence wherever both versions count time.
    let old = sqlx::query(
        "SELECT s.project_id, greatest(lower(s.span),$2) AS a, least(upper(s.span),$3) AS b,
                s.weight_ppm
         FROM credit_spans s JOIN current_ledgers c USING (user_id,policy_id,revision)
         JOIN projects p ON p.id=s.project_id AND p.user_id=s.user_id
         WHERE s.user_id=$1 AND s.policy_id='strict-v2' AND lower(s.span)<$3 AND upper(s.span)>$2",
    )
    .bind(user)
    .bind(frozen)
    .bind(until)
    .fetch_all(&mut **tx)
    .await?;
    let covered = union(spans.iter().map(|s| Span::new(s.start, s.end)));
    for r in old {
        let prior = Span::new(r.get("a"), r.get("b"));
        for part in tandem_engine::span::subtract(prior, &covered) {
            spans.push(Row {
                project: r.get("project_id"),
                start: part.start,
                end: part.end,
                // A preserved fallback is not a fresh observation of typing.
                kind: "inferred".into(),
                reason: Reason::PriorEstimate.code().into(),
                weight_ppm: r.get("weight_ppm"),
            });
        }
    }
    spans.sort_unstable_by_key(|s| s.start);
    Ok(())
}

/// Inherit the most recent published predecessor available for this user.
/// Older installations can upgrade directly from v1.
pub(crate) async fn predecessor(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    policy: &str,
) -> sqlx::Result<String> {
    if matches!(policy, "strict-v4" | "strict-v5")
        && let Some(previous) = sqlx::query_scalar::<_, String>(
            "SELECT policy_id FROM current_ledgers WHERE user_id=$1
             AND (policy_id='strict-v2' OR ($2='strict-v5' AND policy_id='strict-v4'))
             ORDER BY policy_id DESC LIMIT 1",
        )
        .bind(user)
        .bind(policy)
        .fetch_optional(&mut **tx)
        .await?
    {
        return Ok(previous);
    }
    Ok(tandem_engine::Policy::strict().id)
}

/// Replaces everything before `boundary` in a freshly computed ledger with what the current revision holds there.
pub(crate) async fn carry_forward(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    policy: &str,
    boundary: i64,
    spans: &mut Vec<Row>,
    detail: &mut Value,
) -> anyhow::Result<()> {
    // The frozen rows come from `credit_spans`, which is a view over the per-day chunks of migration 0011. Days that
    // already hold this credit are unchanged, so `write_chunks` leaves them alone instead of rewriting history.
    //
    // A policy that has not been published for a while (just switched on, or switched back on) never counted the
    // time since its last revision, and its events may be gone. The strict rules were counting then, so their
    // history fills that stretch, and every other moment is the policy's own.
    let own_until: i64 = sqlx::query_scalar(
        "SELECT coalesce((SELECT c.input_cutoff_ms FROM current_ledgers c WHERE c.user_id = $1 AND c.policy_id = $2), 0)",
    )
    .bind(user)
    .bind(policy)
    .fetch_one(&mut **tx)
    .await?;
    let own_until = own_until.min(boundary);
    let strict = if own_until < boundary {
        predecessor(tx, user, policy).await?
    } else {
        tandem_engine::Policy::strict().id
    };
    let filled = own_until < boundary && policy != strict;
    let mut merged: Vec<Row> = Vec::new();
    for (source, from, to) in [
        (policy, i64::MIN, if filled { own_until } else { boundary }),
        (
            strict.as_str(),
            own_until,
            if filled { boundary } else { own_until },
        ),
    ] {
        if from >= to {
            continue;
        }
        let frozen = sqlx::query(
            "SELECT s.project_id, greatest(lower(s.span), $3) AS a, least(upper(s.span), $4) AS b, s.kind, s.reason, s.weight_ppm
             FROM credit_spans s JOIN current_ledgers c USING (user_id, policy_id, revision)
             WHERE s.user_id = $1 AND s.policy_id = $2 AND lower(s.span) < $4 AND upper(s.span) > $3 ORDER BY a",
        )
        .bind(user)
        .bind(source)
        .bind(from)
        .bind(to)
        .fetch_all(&mut **tx)
        .await?;
        merged.extend(frozen.iter().map(|r| Row {
            project: r.get("project_id"),
            start: r.get("a"),
            end: r.get("b"),
            kind: r.get("kind"),
            reason: r.get("reason"),
            weight_ppm: r.get("weight_ppm"),
        }));
    }
    // Which stretches the rules counted, so a reader can tell them from the policy's own.
    if filled {
        detail["rules_counted_ms"] = json!([own_until, boundary]);
    }
    // The wall time and runs below come from the policy's own detail, or the rules' when it has none.
    let policy = if own_until > 0 {
        policy
    } else {
        strict.as_str()
    };
    spans.retain_mut(|s| {
        s.start = s.start.max(boundary);
        s.start < s.end
    });
    merged.append(spans);
    *spans = merged;

    let previous: Option<Value> = sqlx::query_scalar(
        "SELECT l.detail FROM current_ledgers c JOIN ledgers l USING (user_id, policy_id, revision)
         WHERE c.user_id = $1 AND c.policy_id = $2",
    )
    .bind(user)
    .bind(policy)
    .fetch_optional(&mut **tx)
    .await?;
    detail["frozen_before_ms"] = json!(boundary);
    let Some(previous) = previous else {
        return Ok(());
    };
    if !filled && previous["rules_counted_ms"].is_array() {
        detail["rules_counted_ms"] = previous["rules_counted_ms"].clone();
    }
    let before = Span::new(i64::MIN, boundary);
    let after = Span::new(boundary, i64::MAX);
    let clip = |spans: &[Span], to: Span| -> Vec<Span> {
        spans.iter().filter_map(|s| s.clip(to)).collect()
    };

    let mut wall: BTreeMap<Uuid, Vec<Span>> = serde_json::from_value(detail["agent_wall"].take())?;
    for spans in wall.values_mut() {
        *spans = clip(spans, after);
    }
    let old_wall: BTreeMap<Uuid, Vec<Span>> =
        serde_json::from_value(previous["agent_wall"].clone())?;
    for (project, old) in &old_wall {
        let entry = wall.entry(*project).or_default();
        entry.extend(clip(old, before));
        *entry = union(entry.drain(..));
    }
    wall.retain(|_, spans| !spans.is_empty());

    // Runs are merged by device, project and run ID, so one crossing the boundary is still counted once.
    let mut runs: BTreeMap<(Uuid, Uuid, String), Run> = BTreeMap::new();
    let old_runs: Vec<Run> = serde_json::from_value(previous["runs"].clone())?;
    let new_runs: Vec<Run> = serde_json::from_value(detail["runs"].take())?;
    for (source, window) in [(old_runs, before), (new_runs, after)] {
        for mut run in source {
            run.active = clip(&run.active, window);
            run.repeated = clip(&run.repeated, window);
            // Keep an operation on the side where it started. Clipping drops
            // point observations and invents a second start at the boundary.
            run.activity.retain(|a| window.contains(a.start));
            if run.active.is_empty() {
                continue;
            }
            match runs.entry((run.device, run.project, run.run.clone())) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(run);
                }
                std::collections::btree_map::Entry::Occupied(mut entry) => {
                    let kept = entry.get_mut();
                    kept.active = union(kept.active.drain(..).chain(run.active));
                    kept.repeated.extend(run.repeated);
                    kept.activity.extend(run.activity);
                    kept.progress |= run.progress;
                    kept.ended |= run.ended;
                    kept.uncertain_tail = run.uncertain_tail;
                }
            }
        }
    }

    // A project with frozen credit or runtime keeps the worse of its old and new evidence status.
    let mut projects: BTreeMap<Uuid, ProjectEvidence> =
        serde_json::from_value(detail["projects"].take())?;
    let old_projects: BTreeMap<Uuid, ProjectEvidence> =
        serde_json::from_value(previous["projects"].clone())?;
    for (project, old) in old_projects {
        let kept = spans
            .iter()
            .any(|s| s.project == project && s.start < boundary)
            || old_wall
                .get(&project)
                .is_some_and(|w| w.iter().any(|s| s.start < boundary));
        if !kept {
            continue;
        }
        match projects.get_mut(&project) {
            None => {
                projects.insert(project, old);
            }
            Some(new) => {
                if rank(old.status) > rank(new.status) {
                    new.status = old.status;
                }
                let extra: Vec<Reason> = old
                    .reasons
                    .into_iter()
                    .filter(|r| !new.reasons.contains(r))
                    .collect();
                new.reasons.extend(extra);
                new.reasons.truncate(2);
            }
        }
    }

    detail["agent_wall"] = serde_json::to_value(wall)?;
    detail["runs"] = serde_json::to_value(runs.into_values().collect::<Vec<_>>())?;
    detail["projects"] = serde_json::to_value(projects)?;
    Ok(())
}

/// How much a status says; the worst wins.
pub(crate) fn rank(status: Status) -> u8 {
    match status {
        Status::Inconsistent => 3,
        Status::Limited => 2,
        Status::Supported => 1,
        Status::Unavailable => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_boundary_is_older_than_anything_that_can_still_arrive() {
        let now = 1_800_000_000_000 + 5_000;
        let boundary = target(now);
        assert_eq!(boundary % DAY_MS, 0);
        assert!(boundary <= now - ingest::BACKFILL_MS - DAY_MS);
        assert!(boundary > now - ingest::BACKFILL_MS - 2 * DAY_MS);
        // Raw events never live longer than 34 days.
        assert!(now - (boundary - LOOKBACK_MS) <= 34 * DAY_MS);
    }
}
