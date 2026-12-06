// SPDX-License-Identifier: AGPL-3.0-only

//! Shadow output: where a paired run lands, and what may be said about it afterwards.
//!
//! Shadow rows live in their own schema (`research_shadow`), keyed by trace digest, and they carry no
//! attribution column of any kind: there is nowhere to put a person, a project or a device. That is the
//! shape of the rule, not a policy of not querying it. `crates/research/tests/shadow.rs` checks the two
//! halves: that no route which returns time names this schema, and that the privileges a read role can
//! actually get do not reach it.
//!
//! A run may only be completed when *both* predeclared thresholds are met. A long window with few cases
//! is not evidence, and neither are many cases before the window closes (I26).

use crate::evaluation::{Outcome, PairedRun};
use crate::registry::check_digest;
use anyhow::{Result, anyhow, ensure};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::collections::BTreeSet;
use uuid::Uuid;

/// The same vocabulary `jsonb_holds_no_person_keys` enforces in 0012, so the Rust writer refuses what the
/// database would refuse and says which word it refused on.
pub const BANNED_KEYS: &[&str] = &[
    "user_id",
    "handle",
    "member",
    "participant",
    "email",
    "device_id",
    "prompt",
    "code",
    "command",
    "command_text",
    "file_path",
    "diff",
    "free_text",
];

pub const MAX_SUMMARY_BYTES: usize = 4_096;
/// One case's credited time, bounded the way the column bounds it.
pub const MAX_CASE_MS: i64 = 86_400_000;
pub const MAX_ORDINAL: u32 = 99_999;

pub fn check_person_free(field: &str, value: &Value) -> Result<()> {
    match value {
        Value::Object(entries) => {
            for (key, child) in entries {
                ensure!(
                    !BANNED_KEYS.contains(&key.as_str()),
                    "{field} may not carry a {key} key"
                );
                check_person_free(field, child)?;
            }
            Ok(())
        }
        Value::Array(items) => {
            for child in items {
                check_person_free(field, child)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NewShadowRun {
    pub candidate_id: Uuid,
    pub evaluation_run_id: Option<Uuid>,
    pub watermark_ms: i64,
    pub policy_digest: String,
    /// The sample threshold, declared when the run opens rather than after it is read.
    pub min_cases: u32,
    /// The end of the predeclared exposure window, in epoch milliseconds.
    pub window_end_ms: i64,
}

impl NewShadowRun {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.watermark_ms >= 0,
            "a shadow watermark cannot be in the past of the epoch"
        );
        ensure!(
            self.window_end_ms > 0,
            "a shadow run needs an exposure window"
        );
        ensure!(
            (1..=100_000).contains(&self.min_cases),
            "min_cases must be between 1 and 100000"
        );
        check_digest("policy_digest", &self.policy_digest)?;
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, sqlx::FromRow)]
pub struct ShadowRun {
    pub id: Uuid,
    pub candidate_id: Uuid,
    pub evaluation_run_id: Option<Uuid>,
    pub watermark_ms: i64,
    pub policy_digest: String,
    pub state: String,
    pub case_count: i32,
    pub min_cases: i32,
    pub window_end_ms: i64,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub summary: Option<Value>,
}

/// Open the run for one candidate at one watermark and policy. Reopening the same question returns the
/// row that already exists, so a retried worker is not a second measurement.
pub async fn open_run(db: &PgPool, run: &NewShadowRun) -> Result<(ShadowRun, bool)> {
    run.validate()?;
    let id = Uuid::new_v4();
    let inserted = sqlx::query_scalar::<_, Uuid>(
        "INSERT INTO research_shadow.shadow_runs
            (id, candidate_id, evaluation_run_id, watermark_ms, policy_digest, state, case_count,
             min_cases, window_end_ms)
         VALUES ($1, $2, $3, $4, $5, 'running', 0, $6, $7)
         ON CONFLICT (candidate_id, watermark_ms, policy_digest) DO NOTHING
         RETURNING id",
    )
    .bind(id)
    .bind(run.candidate_id)
    .bind(run.evaluation_run_id)
    .bind(run.watermark_ms)
    .bind(&run.policy_digest)
    .bind(run.min_cases as i32)
    .bind(run.window_end_ms)
    .fetch_optional(db)
    .await?;
    let row = match inserted {
        Some(id) => read_run(db, id).await?,
        None => read_run_by_question(db, run).await?,
    }
    .ok_or_else(|| anyhow!("the shadow run vanished between insert and read"))?;
    Ok((row, inserted.is_some()))
}

/// The row a reopen found: the insert was refused because this question was already open or closed.
async fn read_run_by_question(db: &PgPool, run: &NewShadowRun) -> Result<Option<ShadowRun>> {
    Ok(sqlx::query_as(
        "SELECT * FROM research_shadow.shadow_runs WHERE candidate_id = $1 AND watermark_ms = $2 AND policy_digest = $3",
    )
    .bind(run.candidate_id)
    .bind(run.watermark_ms)
    .bind(&run.policy_digest)
    .fetch_optional(db)
    .await?)
}

pub async fn read_run(db: &PgPool, id: Uuid) -> Result<Option<ShadowRun>> {
    Ok(
        sqlx::query_as("SELECT * FROM research_shadow.shadow_runs WHERE id = $1")
            .bind(id)
            .fetch_optional(db)
            .await?,
    )
}

/// One paired case, as a shadow row. Time on both sides, the class of the difference, and the trace
/// digest: never who.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShadowDiff {
    pub ordinal: u32,
    pub trace_digest: String,
    pub baseline_ms: i64,
    pub candidate_ms: i64,
    pub outcome: Outcome,
}

impl ShadowDiff {
    pub fn delta_ms(&self) -> i64 {
        self.candidate_ms - self.baseline_ms
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            self.ordinal <= MAX_ORDINAL,
            "a shadow run cannot hold more than {}",
            MAX_ORDINAL + 1
        );
        check_digest("trace_digest", &self.trace_digest)?;
        for (field, ms) in [
            ("baseline_ms", self.baseline_ms),
            ("candidate_ms", self.candidate_ms),
        ] {
            ensure!(
                (0..=MAX_CASE_MS).contains(&ms),
                "{field} must be between 0 and {MAX_CASE_MS} ms"
            );
        }
        Ok(())
    }
}

/// Turn a paired run into rows, ordinals in corpus order.
pub fn diff_rows(run: &PairedRun) -> Result<Vec<ShadowDiff>> {
    ensure!(
        run.cases.len() <= MAX_ORDINAL as usize + 1,
        "a paired run cannot exceed {} cases",
        MAX_ORDINAL + 1
    );
    run.cases
        .iter()
        .enumerate()
        .map(|(index, case)| {
            let outcome = match (case.baseline_flags, case.candidate_flags) {
                (Some(_), Some(_)) => case.outcome,
                _ => Outcome::Error,
            };
            let diff = ShadowDiff {
                ordinal: index as u32,
                trace_digest: case.trace.clone(),
                baseline_ms: case.baseline_credit_ms,
                candidate_ms: case.candidate_credit_ms,
                outcome,
            };
            diff.validate()?;
            Ok(diff)
        })
        .collect()
}

/// Write the diffs and the case count together, so a run cannot report a count it did not store.
/// The same rows written twice are refused: ordinals belong to one run.
pub async fn record_diffs(db: &PgPool, run_id: Uuid, diffs: &[ShadowDiff]) -> Result<u64> {
    for diff in diffs {
        diff.validate()?;
    }
    let mut tx = db.begin().await?;
    let running = sqlx::query_scalar::<_, String>(
        "SELECT state FROM research_shadow.shadow_runs WHERE id = $1 FOR UPDATE",
    )
    .bind(run_id)
    .fetch_optional(&mut *tx)
    .await?;
    ensure!(
        running.as_deref() == Some("running"),
        "only a running shadow row may be extended"
    );
    for diff in diffs {
        sqlx::query(
            "INSERT INTO research_shadow.shadow_case_diffs
                (run_id, ordinal, trace_digest, baseline_ms, candidate_ms, delta_ms, outcome)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(run_id)
        .bind(diff.ordinal as i32)
        .bind(&diff.trace_digest)
        .bind(diff.baseline_ms)
        .bind(diff.candidate_ms)
        .bind(diff.delta_ms())
        .bind(diff.outcome.as_str())
        .execute(&mut *tx)
        .await?;
    }
    let count = i32::try_from(diffs.len()).unwrap_or(i32::MAX);
    sqlx::query(
        "UPDATE research_shadow.shadow_runs SET case_count = case_count + $2 WHERE id = $1",
    )
    .bind(run_id)
    .bind(count)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(diffs.len() as u64)
}

#[derive(Deserialize, sqlx::FromRow)]
struct DiffRow {
    ordinal: i32,
    trace_digest: String,
    baseline_ms: i64,
    candidate_ms: i64,
    outcome: String,
}

/// Read the paired rows back. An outcome outside the closed vocabulary is an error rather than a
/// silent `None`, because it means the row was written by something other than this module.
pub async fn read_diffs(db: &PgPool, run_id: Uuid) -> Result<Vec<ShadowDiff>> {
    let rows = sqlx::query_as::<_, DiffRow>(
        "SELECT ordinal, trace_digest, baseline_ms, candidate_ms, outcome
         FROM research_shadow.shadow_case_diffs WHERE run_id = $1 ORDER BY ordinal",
    )
    .bind(run_id)
    .fetch_all(db)
    .await?;
    rows.iter()
        .map(|row| {
            let outcome = Outcome::from_str(&row.outcome).ok_or_else(|| {
                anyhow!(
                    "a shadow row carries the outcome {}, which is not in the vocabulary",
                    row.outcome
                )
            })?;
            Ok(ShadowDiff {
                ordinal: row.ordinal as u32,
                trace_digest: row.trace_digest.clone(),
                baseline_ms: row.baseline_ms,
                candidate_ms: row.candidate_ms,
                outcome,
            })
        })
        .collect()
}

/// Close a shadow run. Both thresholds must be met, and neither can stand in for the other (I26).
/// Closing a run that already closed completely is a no-op rather than an error, so a retried worker is
/// not a second measurement; a cancelled run refuses completion, because stopping it meant no claim.
pub async fn finish_run(
    db: &PgPool,
    id: Uuid,
    at: DateTime<Utc>,
    summary: &Value,
) -> Result<Option<ShadowRun>> {
    ensure!(
        summary.is_object(),
        "a shadow summary must be an object of bounded numbers"
    );
    ensure!(
        serde_json::to_string(summary)?.len() <= MAX_SUMMARY_BYTES,
        "a shadow summary is larger than {MAX_SUMMARY_BYTES} bytes"
    );
    check_person_free("summary", summary)?;
    let run = read_run(db, id)
        .await?
        .ok_or_else(|| anyhow!("no shadow run with that id"))?;
    if run.state == "complete" {
        return Ok(None);
    }
    ensure!(
        run.state == "running",
        "a shadow run that is {} cannot be completed",
        run.state
    );
    ensure!(
        run.case_count >= run.min_cases,
        "the sample threshold is not met: {} cases recorded, {} required",
        run.case_count,
        run.min_cases
    );
    ensure!(
        at.timestamp_millis() >= run.window_end_ms,
        "the exposure window is open until {}, and it is only {}",
        run.window_end_ms,
        at.timestamp_millis()
    );
    Ok(sqlx::query_as(
        "UPDATE research_shadow.shadow_runs
            SET state = 'complete', finished_at = $2, summary = $3
          WHERE id = $1 AND state = 'running'
          RETURNING *",
    )
    .bind(id)
    .bind(at)
    .bind(summary)
    .fetch_optional(db)
    .await?)
}

/// Stop a run early. Idempotent: cancelling a cancelled run says so by returning nothing.
pub async fn cancel_run(db: &PgPool, id: Uuid, at: DateTime<Utc>) -> Result<Option<ShadowRun>> {
    Ok(sqlx::query_as(
        "UPDATE research_shadow.shadow_runs SET state = 'cancelled', finished_at = $2
          WHERE id = $1 AND state = 'running' RETURNING *",
    )
    .bind(id)
    .bind(at)
    .fetch_optional(db)
    .await?)
}

/// How the paired outcomes split, as bounded counts.
pub fn outcome_tally(diffs: &[ShadowDiff]) -> Value {
    let mut seen: BTreeSet<&'static str> = BTreeSet::new();
    let mut counts = serde_json::Map::new();
    for diff in diffs {
        seen.insert(diff.outcome.as_str());
        let slot = counts
            .entry(diff.outcome.as_str())
            .or_insert(Value::from(0));
        *slot = Value::from(slot.as_i64().unwrap_or_default() + 1);
    }
    json!({ "outcomes": Value::Object(counts), "rows": diffs.len() })
}
