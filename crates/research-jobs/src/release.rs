// SPDX-License-Identifier: AGPL-3.0-only

//! The release controller (addendum 6.6, 9, 10, 10.1; tests I31-I34, M66-M70).
//!
//! Three rules hold this together, and each is a refusal rather than a convention.
//!
//! * Nothing moves the live pointer without an approval row whose signature verifies *now*, against the
//!   trust store as it stands at the moment of the decision. A key revoked since the approval was signed
//!   does not carry it forward.
//! * What an approval says the change does is checked against what the signed gate report measured and
//!   against the class the controller derived. A candidate that labelled itself C0 while moving credited
//!   time still needs a named human (I31, M69).
//! * Every move is a compare-and-swap on `release_pointers.revision`, in the same transaction as the
//!   history row that records it, under the fence of the cycle lease that earned it (I32, M66). A duplicate
//!   of a decision already in place writes nothing (I33), and a rollback moves the pointer back without
//!   touching a pinned measurement or rewriting history (I34, M70).
//!
//! The controller never decides whether a candidate is good. It reads the verdict out of a row that could not
//! be filed unless the signature under it verified, and it refuses the case where that evidence says the
//! candidate is worse than the baseline.

use anyhow::{Result, anyhow, ensure};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::collections::BTreeMap;
use tandem_manifest::sign::SignedManifest;
use tandem_manifest::{Domain, Signed, SigningKey, TrustStore};
use tandem_research::evaluation::{Claim, GateReport};
use tandem_research::registry::{
    self, Candidate, EvaluationRun, HistoryEntry, NewApproval, ReleaseApproval, ReleasePointer,
    envelope,
};
use uuid::Uuid;

/// The closed vocabulary of `release_history.reason_code`. Prose in an audit trail is a trail nobody can
/// aggregate, and it is where participant detail leaks.
pub const REASONS: &[&str] = &[
    "gate_passed",
    "preauthorized_c0",
    "slo_regression",
    "invariant_failure",
    "signature_mismatch",
    "unauthorized_access",
    "anomalous_missingness",
    "approved_drift",
    "operator_decision",
];

/// The column bound on `estimator_version`, stated here so a caller gets one error message rather than a
/// constraint name.
pub const MAX_LABEL_LEN: usize = 40;

/// The pointer states a promotion may be made from. A rejected or cancelled candidate has no path here.
pub const PROMOTABLE_FROM: &[&str] = &["validated", "shadow", "evaluating", "retired"];

/// The columns every pointer read returns, so the shape cannot drift between the lock and the swap.
const POINTER_COLUMNS: &str =
    "id, artifact_digest, estimator_version, policy_digest, approval_id, revision,
         previous_artifact_digest, promoted_at_ms";

/// The signed body of an approval. Every field is also a column, and the controller compares the two: a row
/// whose columns do not match the bytes it was signed over is not an approval.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approval {
    pub artifact_digest: String,
    pub policy_digest: String,
    pub gate_report_digest: String,
    pub evaluation_run_id: Uuid,
    pub dataset_manifest_id: Uuid,
    pub effect_class: String,
    pub changes_credit: bool,
    pub changes_status: bool,
    pub changes_policy: bool,
    pub approver_kind: String,
    pub approver_id: Option<Uuid>,
    pub authorized_at_ms: i64,
    pub expires_at_ms: i64,
}

impl SignedManifest for Approval {
    const DOMAIN: Domain = Domain::RELEASE;
}

impl Approval {
    /// Verify the signature as of `at_ms` and read the body as the only type it is allowed to be.
    pub fn open(signed: &Signed, store: &TrustStore, at_ms: i64) -> Result<Self> {
        Ok(signed.verify_as(store, at_ms)?)
    }

    pub fn sign(&self, key: &SigningKey) -> Result<Signed> {
        Ok(Signed::sign(self, key)?)
    }
}

/// What the measurement says the candidate changes. Derived from the signed gate report and the candidate's
/// recorded capabilities, never from the class the candidate declared for itself (I31, M69).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Measured {
    pub changes_credit: bool,
    pub changes_status: bool,
    pub changes_policy: bool,
}

impl Measured {
    pub fn of(report: &GateReport, candidate: &Candidate) -> Self {
        // Protected output is the credited time and findings the paired corpus produced on both sides. If
        // the digests came out identical, nothing a participant is credited for moved.
        let changes_credit = report.protected_output_changed > 0;
        let changes_status = report.baseline.true_positives != report.candidate.true_positives
            || report.baseline.false_positives != report.candidate.false_positives
            || report.baseline.false_negatives != report.candidate.false_negatives;
        // A candidate that can propose configuration or write shadow output changes what the system is
        // allowed to do, whatever any single run measured.
        let changes_policy = candidate.capabilities.iter().any(|capability| {
            capability == "propose_config" || capability == "write_shadow_output"
        });
        Self {
            changes_credit,
            changes_status,
            changes_policy,
        }
    }

    /// Whether a named human has to have said yes, whatever the candidate called itself.
    pub fn needs_human(&self) -> bool {
        self.changes_credit || self.changes_status || self.changes_policy
    }
}

/// The evidence an approval stands on, re-read and re-verified rather than taken on trust.
#[derive(Debug)]
pub struct Evidence {
    pub approval: ReleaseApproval,
    pub candidate: Candidate,
    pub run: EvaluationRun,
    pub report: GateReport,
    pub measured: Measured,
}

/// Ask for a promotion, against the pointer revision the decision was made from.
#[derive(Clone, Debug)]
pub struct Promotion {
    pub candidate_id: Uuid,
    pub approval_id: Uuid,
    /// The `release_pointers.revision` this promotion was decided against. 0 means "nothing is promoted".
    pub expected_revision: i64,
    pub estimator_version: String,
    pub reason_code: String,
    pub effective_epoch_ms: i64,
    /// The cycle whose lease authorizes this write. None is only for a decision a human made directly.
    pub cycle: Option<CycleFence>,
}

/// The fencing token of a leased research cycle (I32, M66).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CycleFence {
    pub id: Uuid,
    pub fence: i64,
}

#[derive(Clone, Debug)]
pub enum Promoted {
    /// The pointer moved and history recorded the move.
    Moved(ReleasePointer),
    /// This exact decision is already in place. Nothing was written (I33).
    Already(ReleasePointer),
    /// Somebody else holds the pointer, or has just taken it. Nothing was written.
    Lost(Option<ReleasePointer>),
}

/// Ask for the previous artifact to be restored.
#[derive(Clone, Debug)]
pub struct Rollback {
    pub expected_revision: i64,
    pub reason_code: String,
    pub effective_epoch_ms: i64,
    /// The approval covering the artifact being restored. The controller normally finds the one that
    /// promoted it; this is for history written outside this module.
    pub approval_id: Option<Uuid>,
}

#[derive(Clone, Debug)]
pub enum RolledBack {
    Moved(ReleasePointer),
    /// The pointer already names the artifact this rollback restores (I33).
    Already(ReleasePointer),
    Lost(Option<ReleasePointer>),
}

/// File an approval from its signed body. The body is checked against the registry rows it names before it
/// can be used, so an approval cannot be recorded for evidence that does not support it.
///
/// Re-approving the same artifact, policy and gate report returns the row that already exists, with false
/// (I33). If that row names a different approver, the read-back check refuses it: the same evidence cannot
/// be re-approved under a different hand.
pub async fn approve(
    db: &PgPool,
    store: &TrustStore,
    at_ms: i64,
    signed: &Signed,
) -> Result<(ReleaseApproval, bool)> {
    let body = Approval::open(signed, store, at_ms)?;
    ensure!(
        body.authorized_at_ms <= at_ms && at_ms < body.expires_at_ms,
        "an approval may only be filed inside the window it declares"
    );
    let row = NewApproval {
        id: Uuid::new_v4(),
        artifact_digest: body.artifact_digest,
        policy_digest: body.policy_digest,
        gate_report_digest: body.gate_report_digest,
        evaluation_run_id: Some(body.evaluation_run_id),
        dataset_manifest_id: Some(body.dataset_manifest_id),
        effect_class: body.effect_class,
        changes_credit: body.changes_credit,
        changes_status: body.changes_status,
        changes_policy: body.changes_policy,
        approver_kind: body.approver_kind,
        approver_id: body.approver_id,
        authorized_at_ms: body.authorized_at_ms,
        expires_at_ms: body.expires_at_ms,
        signature: envelope(signed)?,
    };
    let (filed, created) = registry::insert_approval(db, &row).await?;
    // Filed through the same checks a promotion runs, so an approval that would not survive the controller
    // cannot be recorded either.
    verify(db, store, at_ms, &filed).await?;
    Ok((filed, created))
}

/// Check an approval row against the evidence it names. This is the whole authority of the controller: an
/// approval is only as good as the signature under it, verified now.
pub async fn verify(
    db: &PgPool,
    store: &TrustStore,
    at_ms: i64,
    approval: &ReleaseApproval,
) -> Result<Evidence> {
    let signed: Signed = serde_json::from_value(approval.signature.0.clone())?;
    let body = Approval::open(&signed, store, at_ms)?;
    ensure!(
        columns_match(approval, &body),
        "the approval row does not match the bytes its signature covers"
    );
    ensure!(
        approval.is_current(at_ms),
        "this approval expired at {} and the clock is at {at_ms}",
        approval.expires_at_ms
    );
    let candidate = registry::candidate_by_artifact(db, &approval.artifact_digest)
        .await?
        .ok_or_else(|| anyhow!("the approval is for an artifact that was never registered"))?;
    if let Some(reason) = candidate.blocked() {
        return Err(anyhow!("the candidate cannot be promoted: {reason}"));
    }
    ensure!(
        candidate
            .derived()
            .is_some_and(|derived| derived.as_str() == approval.effect_class),
        "the approval covers class {} but the controller derived {:?} (I31, M69)",
        approval.effect_class,
        candidate.derived_class
    );
    let run = registry::read_evaluation_run(
        db,
        approval.evaluation_run_id.ok_or_else(|| {
            anyhow!("an approval without an evaluation row carries no measurement")
        })?,
    )
    .await?
    .ok_or_else(|| anyhow!("the approval points at an evaluation run that is not there"))?;
    ensure!(
        run.candidate_id == candidate.id,
        "the evaluation run belongs to a different candidate than the approval's"
    );
    ensure!(
        run.policy_digest == approval.policy_digest,
        "the approval was given under a different policy than the run measured"
    );
    ensure!(
        approval.dataset_manifest_id == Some(run.dataset_manifest_id),
        "the approval does not name the dataset version the run consumed"
    );
    ensure!(
        matches!(run.state.as_str(), "passed" | "inconclusive"),
        "the evaluation run closed as {}",
        run.state
    );
    // Re-verified rather than read out of the row: the report has to still verify under the store as it
    // stands now, and the stored JSON has to still be the report its own digest names.
    let report = run.verified(db, store, at_ms).await?;
    ensure!(
        report.digest()? == approval.gate_report_digest,
        "the approval digests a gate report that is not the run's"
    );
    let measured = Measured::of(&report, &candidate);
    ensure!(
        measured.changes_credit == approval.changes_credit
            && measured.changes_status == approval.changes_status
            && measured.changes_policy == approval.changes_policy,
        "the approval claims credit {}, status {}, policy {}; the measurement says credit {}, status {}, policy {}",
        approval.changes_credit,
        approval.changes_status,
        approval.changes_policy,
        measured.changes_credit,
        measured.changes_status,
        measured.changes_policy,
    );
    if measured.needs_human() {
        ensure!(
            approval.approver_kind == "human" && approval.approver_id.is_some(),
            "the measurement says credit, status or policy moves, so a preauthorization is not enough, \
             whatever the candidate declared (I31, M69)"
        );
    } else {
        ensure!(
            matches!(
                approval.approver_kind.as_str(),
                "human" | "preauthorized_c0"
            ),
            "unknown approver kind {}",
            approval.approver_kind
        );
        ensure!(
            approval.approver_kind != "preauthorized_c0" || approval.effect_class == "C0",
            "a preauthorization only covers a class the controller derived as C0"
        );
    }
    Ok(Evidence {
        approval: approval.clone(),
        candidate,
        run,
        report,
        measured,
    })
}

fn columns_match(row: &ReleaseApproval, body: &Approval) -> bool {
    row.artifact_digest == body.artifact_digest
        && row.policy_digest == body.policy_digest
        && row.gate_report_digest == body.gate_report_digest
        && row.evaluation_run_id == Some(body.evaluation_run_id)
        && row.dataset_manifest_id == Some(body.dataset_manifest_id)
        && row.effect_class == body.effect_class
        && row.changes_credit == body.changes_credit
        && row.changes_status == body.changes_status
        && row.changes_policy == body.changes_policy
        && row.approver_kind == body.approver_kind
        && row.approver_id == body.approver_id
        && row.authorized_at_ms == body.authorized_at_ms
        && row.expires_at_ms == body.expires_at_ms
}

/// Move the live pointer, or say why it will not.
pub async fn promote(
    db: &PgPool,
    store: &TrustStore,
    at_ms: i64,
    want: &Promotion,
) -> Result<Promoted> {
    check_reason(&want.reason_code)?;
    ensure!(
        !want.estimator_version.is_empty() && want.estimator_version.len() <= MAX_LABEL_LEN,
        "estimator_version must be 1 to {MAX_LABEL_LEN} characters"
    );
    ensure!(
        want.effective_epoch_ms >= 0,
        "the effective epoch must be a real time"
    );
    let approval = registry::read_approval(db, want.approval_id)
        .await?
        .ok_or_else(|| anyhow!("no approval with that id"))?;
    let evidence = verify(db, store, at_ms, &approval).await?;
    ensure!(
        evidence.candidate.id == want.candidate_id,
        "the promotion names candidate {} but its approval covers {}",
        want.candidate_id,
        evidence.candidate.id
    );
    ensure!(
        evidence.report.claim != Claim::Regression,
        "the signed evidence says this candidate is worse than the baseline: a regressive candidate is not promoted"
    );
    ensure!(
        evidence.report.claim != Claim::Inconclusive,
        "the gate report under this approval is inconclusive, so it cannot carry a promotion"
    );
    ensure!(
        want.reason_code != "preauthorized_c0" || approval.approver_kind == "preauthorized_c0",
        "reason preauthorized_c0 needs an approval of that kind"
    );
    let mut tx = db.begin().await?;
    held_lease(&mut tx, want.cycle).await?;
    let pointer = lock_pointer(&mut tx).await?;
    if let Some(current) = &pointer {
        // The same decision twice is one promotion: the pointer already names this artifact under this
        // approval, so a retry writes nothing (I33).
        if current.artifact_digest == evidence.candidate.artifact_digest
            && current.approval_id == Some(approval.id)
        {
            tx.rollback().await?;
            return Ok(Promoted::Already(current.clone()));
        }
        if current.revision != want.expected_revision {
            tx.rollback().await?;
            return Ok(Promoted::Lost(Some(current.clone())));
        }
    }
    let Some(moved) = swap_pointer(
        &mut tx,
        &evidence,
        want.expected_revision,
        &want.estimator_version,
        want.effective_epoch_ms,
    )
    .await?
    else {
        // Another writer created or moved the row while this transaction waited. The pointer is not ours to
        // read after the rollback, so the outcome says "lost" and the caller reads it fresh.
        tx.rollback().await?;
        return Ok(Promoted::Lost(None));
    };
    let entry = HistoryEntry {
        action: "promote".into(),
        from_artifact_digest: pointer.map(|p| p.artifact_digest),
        to_artifact_digest: evidence.candidate.artifact_digest.clone(),
        estimator_version: want.estimator_version.clone(),
        policy_digest: approval.policy_digest.clone(),
        approval_id: Some(approval.id),
        pointer_revision: moved.revision,
        reason_code: want.reason_code.clone(),
        effective_epoch_ms: want.effective_epoch_ms,
    };
    entry.validate()?;
    if !record(&mut tx, &entry).await? {
        // UNIQUE (pointer_revision, action) fired while the pointer was still at the revision we expected,
        // which means history and pointer disagree. Drop the write rather than extend the disagreement.
        tx.rollback().await?;
        return Err(anyhow!(
            "revision {} is already recorded as promoted while the pointer still says otherwise",
            moved.revision
        ));
    }
    retire_predecessor(&mut tx, &evidence.candidate.artifact_digest).await?;
    set_state(&mut tx, evidence.candidate.id, PROMOTABLE_FROM, "promoted").await?;
    tx.commit().await?;
    Ok(Promoted::Moved(moved))
}

/// The pointer row, locked. `FOR UPDATE` is what makes two controllers disagree out loud rather than both
/// believing they promoted.
async fn lock_pointer(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
) -> Result<Option<ReleasePointer>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {POINTER_COLUMNS} FROM release_pointers WHERE id = 1 FOR UPDATE"
    )))
    .fetch_optional(&mut **tx)
    .await?)
}

/// Refuse a worker whose cycle lease is gone. The fence is the token: a stale one means somebody else was
/// handed this cycle, and a lease that timed out means nobody was.
async fn held_lease(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    cycle: Option<CycleFence>,
) -> Result<()> {
    let Some(fence) = cycle else {
        return Ok(());
    };
    let held = sqlx::query_scalar::<_, i64>(
        "SELECT fence FROM research_cycles
         WHERE id = $1 AND state = 'running' AND NOT cancelled AND lease_until > clock_timestamp()
         FOR UPDATE",
    )
    .bind(fence.id)
    .fetch_optional(&mut **tx)
    .await?;
    ensure!(
        held == Some(fence.fence),
        "the cycle lease is not held, so this worker cannot commit a release (I32, M66)"
    );
    Ok(())
}

async fn swap_pointer(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    evidence: &Evidence,
    expected_revision: i64,
    estimator_version: &str,
    effective_epoch_ms: i64,
) -> Result<Option<ReleasePointer>> {
    let artifact = &evidence.candidate.artifact_digest;
    let policy = &evidence.approval.policy_digest;
    let approval_id = evidence.approval.id;
    if expected_revision == 0 {
        // No pointer row exists until the first promotion, so the insert carries the same compare-and-swap
        // meaning as the update: whoever creates the row first is the one that moved it.
        return Ok(
            sqlx::query_as::<_, ReleasePointer>(sqlx::AssertSqlSafe(format!(
            "INSERT INTO release_pointers (id, artifact_digest, estimator_version, policy_digest,
                    approval_id, revision, previous_artifact_digest, promoted_at_ms)
             VALUES (1, $1, $2, $3, $4, 1, NULL, $5)
             ON CONFLICT (id) DO NOTHING
             RETURNING {POINTER_COLUMNS}"
        )))
            .bind(artifact)
            .bind(estimator_version)
            .bind(policy)
            .bind(approval_id)
            .bind(effective_epoch_ms)
            .fetch_optional(&mut **tx)
            .await?,
        );
    }
    Ok(sqlx::query_as::<_, ReleasePointer>(sqlx::AssertSqlSafe(format!(
        "UPDATE release_pointers
            SET artifact_digest = $2, estimator_version = $3, policy_digest = $4, approval_id = $5,
                revision = revision + 1, previous_artifact_digest = artifact_digest, promoted_at_ms = $6
          WHERE id = 1 AND revision = $1
          RETURNING {POINTER_COLUMNS}"
    )))
    .bind(expected_revision)
    .bind(artifact)
    .bind(estimator_version)
    .bind(policy)
    .bind(approval_id)
    .bind(effective_epoch_ms)
    .fetch_optional(&mut **tx)
    .await?)
}

/// The artifact this pointer replaces stops being the live one. Its measurements, pins and history stay.
async fn retire_predecessor(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    incoming: &str,
) -> Result<()> {
    sqlx::query(
        "UPDATE candidate_versions SET state = 'retired', updated_at = clock_timestamp()
         WHERE state = 'promoted' AND artifact_digest <> $1",
    )
    .bind(incoming)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Move a candidate row, with the states it may move from. A candidate that is not in one of them has
/// already been refused, retired or cancelled, and its row says so.
async fn set_state(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: Uuid,
    from: &[&str],
    to: &str,
) -> Result<()> {
    let changed = sqlx::query(
        "UPDATE candidate_versions SET state = $3, updated_at = clock_timestamp()
         WHERE id = $1 AND state = ANY($2)",
    )
    .bind(id)
    .bind(from)
    .bind(to)
    .execute(&mut **tx)
    .await?;
    ensure!(
        changed.rows_affected() == 1,
        "candidate {id} is not in state {} and cannot become {to}",
        from.join(" or ")
    );
    Ok(())
}

/// Append one pointer move, inside the caller's transaction. False means the revision was already recorded.
async fn record(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    entry: &HistoryEntry,
) -> Result<bool> {
    Ok(sqlx::query(
        "INSERT INTO release_history (action, from_artifact_digest, to_artifact_digest, estimator_version,
                policy_digest, approval_id, pointer_revision, reason_code, effective_epoch_ms)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9) ON CONFLICT DO NOTHING",
    )
    .bind(&entry.action)
    .bind(&entry.from_artifact_digest)
    .bind(&entry.to_artifact_digest)
    .bind(&entry.estimator_version)
    .bind(&entry.policy_digest)
    .bind(entry.approval_id)
    .bind(entry.pointer_revision)
    .bind(&entry.reason_code)
    .bind(entry.effective_epoch_ms)
    .execute(&mut **tx)
    .await?
    .rows_affected()
        == 1)
}

/// Roll the pointer back to the artifact it replaced.
///
/// Pinned measurements, ledger rows and the history already written are not part of this transaction: a
/// rollback changes which artifact is live from `effective_epoch_ms` forward and says so in the reason code,
/// rather than editing what was recorded under the old pointer (I34, M70).
pub async fn rollback(db: &PgPool, want: &Rollback) -> Result<RolledBack> {
    check_reason(&want.reason_code)?;
    ensure!(
        want.effective_epoch_ms >= 0,
        "the effective epoch must be a real time"
    );
    let mut tx = db.begin().await?;
    let Some(pointer) = lock_pointer(&mut tx).await? else {
        tx.rollback().await?;
        return Err(anyhow!(
            "nothing has been promoted, so there is nothing to roll back"
        ));
    };
    let Some(target) = pointer.previous_artifact_digest.clone() else {
        tx.rollback().await?;
        return Err(anyhow!(
            "the active pointer is the first promotion: there is nothing behind it to roll back to"
        ));
    };
    if pointer.artifact_digest == target {
        tx.rollback().await?;
        return Ok(RolledBack::Already(pointer));
    }
    if pointer.revision != want.expected_revision {
        let already = replayed(&mut tx, &pointer, want.expected_revision).await?;
        tx.rollback().await?;
        return Ok(if already {
            RolledBack::Already(pointer)
        } else {
            RolledBack::Lost(Some(pointer))
        });
    }
    let approval_id = restored_approval(&mut tx, &target)
        .await?
        .or(want.approval_id)
        .ok_or_else(|| {
            anyhow!(
                "the artifact being restored has no approval of its own, so the rollback needs one"
            )
        })?;
    // The two candidates change places. Both writes are in the same transaction as the pointer, so the
    // registry never disagrees with what is live.
    let retired = candidate_on(&mut tx, &pointer.artifact_digest).await?;
    let restored = candidate_on(&mut tx, &target).await?;
    let policy = sqlx::query_scalar::<_, String>(
        "SELECT policy_digest FROM release_approvals WHERE id = $1",
    )
    .bind(approval_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| anyhow!("the rollback approval row is not there"))?;
    let moved = sqlx::query_as::<_, ReleasePointer>(sqlx::AssertSqlSafe(format!(
        "UPDATE release_pointers
            SET artifact_digest = $2, policy_digest = $3, approval_id = $4, revision = revision + 1,
                previous_artifact_digest = artifact_digest, promoted_at_ms = $5
          WHERE id = 1 AND revision = $1
          RETURNING {POINTER_COLUMNS}"
    )))
    .bind(want.expected_revision)
    .bind(&target)
    .bind(policy)
    .bind(approval_id)
    .bind(want.effective_epoch_ms)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(moved) = moved else {
        tx.rollback().await?;
        return Ok(RolledBack::Lost(None));
    };
    let entry = HistoryEntry {
        action: "rollback".into(),
        from_artifact_digest: Some(pointer.artifact_digest.clone()),
        to_artifact_digest: target.clone(),
        estimator_version: moved.estimator_version.clone(),
        policy_digest: moved.policy_digest.clone(),
        approval_id: Some(approval_id),
        pointer_revision: moved.revision,
        reason_code: want.reason_code.clone(),
        effective_epoch_ms: want.effective_epoch_ms,
    };
    entry.validate()?;
    if !record(&mut tx, &entry).await? {
        tx.rollback().await?;
        return Err(anyhow!(
            "revision {} is already recorded as rolled back while the pointer still says otherwise",
            moved.revision
        ));
    }
    set_state(&mut tx, retired, &["promoted"], "retired").await?;
    set_state(
        &mut tx,
        restored,
        &["retired", "shadow", "validated"],
        "promoted",
    )
    .await?;
    tx.commit().await?;
    Ok(RolledBack::Moved(moved))
}

async fn candidate_on(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    artifact_digest: &str,
) -> Result<Uuid> {
    Ok(sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM candidate_versions WHERE artifact_digest = $1",
    )
    .bind(artifact_digest)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| anyhow!("the rollback restores an artifact the registry does not have"))?)
}

/// Was the rollback the caller is asking for already performed? The revision it expected is one behind the
/// pointer, and the pointer is holding what that rollback delivered (I33).
async fn replayed(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    pointer: &ReleasePointer,
    expected_revision: i64,
) -> Result<bool> {
    let delivered = sqlx::query_scalar::<_, String>(
        "SELECT to_artifact_digest FROM release_history
         WHERE pointer_revision = $1 AND action = 'rollback' AND to_artifact_digest = $2",
    )
    .bind(expected_revision + 1)
    .bind(&pointer.artifact_digest)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(delivered.is_some())
}

async fn restored_approval(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    artifact_digest: &str,
) -> Result<Option<Uuid>> {
    Ok(sqlx::query_scalar::<_, Option<Uuid>>(
        "SELECT approval_id FROM release_history
         WHERE action = 'promote' AND to_artifact_digest = $1 AND approval_id IS NOT NULL
         ORDER BY pointer_revision DESC LIMIT 1",
    )
    .bind(artifact_digest)
    .fetch_optional(&mut **tx)
    .await?
    .flatten())
}

/// Refuse a reason outside the closed vocabulary before it reaches a column check.
pub fn check_reason(reason_code: &str) -> Result<()> {
    ensure!(
        REASONS.contains(&reason_code),
        "reason_code must be one of {}",
        REASONS.join(", ")
    );
    Ok(())
}

/// What is live, with the approval that put it there. An expired approval reads as "no authority behind this
/// pointer" rather than as a silent pass, which is what the ops surface needs.
pub async fn active(
    db: &PgPool,
    at_ms: i64,
) -> Result<Option<(ReleasePointer, Option<ReleaseApproval>)>> {
    let Some(pointer) = registry::current_pointer(db).await? else {
        return Ok(None);
    };
    let approval = match pointer.approval_id {
        Some(id) => registry::read_approval(db, id)
            .await?
            .filter(|approval| approval.is_current(at_ms)),
        None => None,
    };
    Ok(Some((pointer, approval)))
}

/// Every pointer move, newest first, reduced to what an operator needs: the pair, the reason, and the fact
/// that the pins were kept.
pub async fn audit(db: &PgPool, limit: i64) -> Result<Vec<BTreeMap<String, String>>> {
    let rows = registry::recent_history(db, limit).await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            BTreeMap::from([
                ("action".into(), row.action),
                ("from".into(), row.from_artifact_digest.unwrap_or_default()),
                ("to".into(), row.to_artifact_digest),
                ("reason".into(), row.reason_code),
                ("revision".into(), row.pointer_revision.to_string()),
                (
                    "effective_epoch_ms".into(),
                    row.effective_epoch_ms.to_string(),
                ),
                ("pins_kept".into(), row.pinned_references_kept.to_string()),
            ])
        })
        .collect())
}
