// SPDX-License-Identifier: AGPL-3.0-only

//! The evidence pack: one re-derivable file that says what research did to a candidate artifact, what it
//! cost, what an independent evaluator measured, and what is still missing (addendum 7.1, 7.3, 7.4, 9, 12.1).
//!
//! The point of building it from rows rather than accepting a report is that a pack has to survive being
//! read by somebody who was not there. So:
//!
//! * Nothing here is taken from a caller. Every field is read out of the registry and re-verified: the gate
//!   report's signature against the trust store *as it stands now*, the approval the same way, the holdout
//!   manifest's usage counters from the ledger rather than from a claim.
//! * A pack is a verdict with its evidence, not a summary. Each check names what it looked at and what it
//!   saw, and a check that cannot be answered fails: an unsigned gate report, a one-case cycle, a dataset
//!   with no validator behind it and a candidate that cites no research are all refusals, not blanks.
//! * Independence is a signature fact, not a packaging fact. The evaluator key that signed the gate report
//!   and the validator key that signed the dataset have to be different keys, and the pack says plainly that
//!   two crates, two processes or two config files prove nothing on their own (§4.1, §9).
//! * The pack itself is checked for participant detail before it is returned. A bundle of evidence that
//!   leaks a handle is not evidence, it is an incident, so a pack carrying one is an error rather than a
//!   pack with a failed check.

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgPool;
use sqlx::types::Json;
use std::collections::{BTreeMap, BTreeSet};
use tandem_manifest::TrustStore;
use tandem_research::holdout;
use tandem_research::privacy::check_person_free;
use tandem_research::registry::{self, Candidate, ResearchCycle};
use uuid::Uuid;

use crate::release;
use crate::scheduler::{DAILY_CASES, DAILY_CPU_MS};
use crate::worker::Proof;

/// The pack's own schema, so a reader a year from now can tell which fields were promised.
pub const SCHEMA_VERSION: u32 = 1;

/// How far the parent chain is walked. A candidate lineage longer than this is reported, not followed.
pub const MAX_LINEAGE: usize = 8;

/// One named check, with what it saw. Aggregatable because the name is from a list, not a sentence.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub name: String,
    pub passed: bool,
    pub detail: String,
}

impl Check {
    fn pass(name: &str, detail: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            passed: true,
            detail: detail.into(),
        }
    }

    fn fail(name: &str, detail: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            passed: false,
            detail: detail.into(),
        }
    }
}

/// Every check a pack runs, in the order they are reported.
pub const CHECKS: &[&str] = &[
    "class_derived",
    "class_declared_matches",
    "research_ran",
    "cycles_closed",
    "spend_within_budget",
    "sandbox_measured",
    "counterexample_filed",
    "cost_within_quota",
    "gate_measured",
    "holdout_discipline",
    "independent_validation",
    "approval_current",
];

/// What a cycle contributes to the pack: the frozen question, what it spent, and the sandbox it spent it in.
#[derive(Clone, Debug, Serialize)]
pub struct CycleEvidence {
    pub id: Uuid,
    pub band: String,
    pub objective: String,
    pub seed: i64,
    pub state: String,
    pub failure: Option<String>,
    pub attempts: i16,
    pub fence: i64,
    pub budget_cpu_ms: i64,
    pub spent_cpu_ms: i64,
    pub budget_cases: i32,
    pub spent_cases: i32,
    pub cancellation_reason: Option<String>,
    pub artifact_digest: Option<String>,
    /// The ceilings the child measured on itself, or none when the cycle ran before proofs were filed.
    pub sandbox: Option<Proof>,
    /// The number of failures the cycle reported finding, straight off its own result row.
    pub counterexamples_found: i64,
}

impl From<ResearchCycle> for CycleEvidence {
    fn from(cycle: ResearchCycle) -> Self {
        let result = cycle
            .result
            .as_ref()
            .map(|Json(row)| row.clone())
            .unwrap_or(Value::Null);
        Self {
            id: cycle.id,
            band: cycle.band,
            objective: cycle.objective,
            seed: cycle.seed,
            state: cycle.state,
            failure: cycle.failure,
            attempts: cycle.attempts,
            fence: cycle.fence,
            budget_cpu_ms: cycle.budget_cpu_ms,
            spent_cpu_ms: cycle.spent_cpu_ms,
            budget_cases: cycle.budget_cases,
            spent_cases: cycle.spent_cases,
            cancellation_reason: cycle.cancellation_reason,
            artifact_digest: string_field(&result, "artifact_digest"),
            sandbox: serde_json::from_value(result.get("sandbox").cloned().unwrap_or(Value::Null))
                .ok(),
            counterexamples_found: result
                .get("counterexamples")
                .and_then(Value::as_i64)
                .unwrap_or(0),
        }
    }
}

/// One candidate in the lineage, oldest first.
#[derive(Clone, Debug, Serialize)]
pub struct Lineage {
    pub id: Uuid,
    pub artifact_digest: String,
    pub generated_by: String,
    pub declared_class: String,
    pub derived_class: Option<String>,
    pub state: String,
}

impl From<Candidate> for Lineage {
    fn from(candidate: Candidate) -> Self {
        Self {
            id: candidate.id,
            artifact_digest: candidate.artifact_digest,
            generated_by: candidate.generated_by,
            declared_class: candidate.declared_class,
            derived_class: candidate.derived_class,
            state: candidate.state,
        }
    }
}

/// What the pack says about one measurement, and whether it still verifies.
#[derive(Clone, Debug, Serialize)]
pub struct GateEvidence {
    pub run_id: Uuid,
    pub state: String,
    pub seed: i64,
    pub case_count: i32,
    pub baseline_digest: String,
    pub policy_digest: String,
    pub corpus_digest: Option<String>,
    pub dataset_manifest_id: Uuid,
    pub report_digest: Option<String>,
    /// The key that signed the report, which is the evaluator's identity in this pack.
    pub evaluator_key_id: Option<String>,
    /// The report, re-derived from the row's signature rather than copied out of it.
    pub claim: Option<String>,
    pub blocks: Vec<String>,
    pub changes_credit: Option<bool>,
    pub changes_status: Option<bool>,
    pub changes_policy: Option<bool>,
    pub verified: bool,
    pub error: Option<String>,
}

/// The validator-owned dataset the release measurement was made on, and what its ledger says was spent.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Attestation {
    pub dataset_manifest_id: Option<Uuid>,
    pub dataset_name: Option<String>,
    pub dataset_version: Option<i32>,
    pub purpose: Option<String>,
    pub membership_digest: Option<String>,
    pub member_count: Option<i32>,
    pub split_dimension: Option<String>,
    pub validator_key_id: Option<String>,
    pub status: Option<String>,
    pub invalidation_reason: Option<String>,
    pub expires_at_ms: Option<i64>,
    pub access_used: Option<i32>,
    pub access_budget: Option<i32>,
    pub release_attempts: Option<i32>,
    pub uses_recorded: i64,
    pub contaminated: bool,
}

/// The cpu and cases the cited cycles spent, and what the day holds.
#[derive(Clone, Debug, Serialize)]
pub struct Cost {
    pub cycles: usize,
    pub cpu_ms: i64,
    pub cases: i64,
    pub by_band: BTreeMap<String, BandCost>,
    pub day_cpu_ceiling_ms: i64,
    pub day_case_ceiling: i64,
    pub spent_today_cpu_ms: i64,
    pub spent_today_cases: i64,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct BandCost {
    pub cycles: usize,
    pub cpu_ms: i64,
    pub cases: i64,
}

/// One published pack. Serialize is the whole point: the reviewer keeps the file, and a second build against
/// the same rows produces the same digests inside it.
#[derive(Clone, Debug, Serialize)]
pub struct Pack {
    pub schema_version: u32,
    pub built_at_ms: i64,
    pub artifact_digest: String,
    pub candidate_id: Uuid,
    pub generated_by: String,
    pub declared_class: String,
    pub derived_class: Option<String>,
    pub state: String,
    pub policy_id: String,
    pub engine_version: String,
    pub config_digest: String,
    pub config: Value,
    pub capabilities: Vec<String>,
    pub lineage: Vec<Lineage>,
    /// Why this row may never reach the pointer, if it may not.
    pub blocked: Option<String>,
    pub cycles: Vec<CycleEvidence>,
    pub counterexamples: Vec<CounterexampleEvidence>,
    pub hypotheses: Vec<HypothesisEvidence>,
    pub gates: Vec<GateEvidence>,
    pub approval: Option<ApprovalEvidence>,
    pub pointer: Option<PointerEvidence>,
    pub cost: Cost,
    pub attestation: Attestation,
    pub checks: Vec<Check>,
    /// What the pack does not prove. A reviewer who reads only the checks still reads these.
    pub caveats: Vec<&'static str>,
}

#[derive(Clone, Debug, Serialize)]
pub struct CounterexampleEvidence {
    pub id: Uuid,
    pub failure_digest: String,
    pub status: String,
    pub minimized: bool,
    pub split: String,
    pub cycle_id: Option<Uuid>,
    pub expires_at_ms: i64,
    pub reproduction: Value,
}

#[derive(Clone, Debug, Serialize)]
pub struct HypothesisEvidence {
    pub id: Uuid,
    pub claim: String,
    pub status: String,
    pub sample_count: i32,
    pub ci_low: Option<f64>,
    pub ci_high: Option<f64>,
    pub method: Option<String>,
    pub cycle_id: Option<Uuid>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ApprovalEvidence {
    pub id: Uuid,
    pub effect_class: String,
    pub approver_kind: String,
    pub approver_id: Option<Uuid>,
    pub gate_report_digest: String,
    pub authorized_at_ms: i64,
    pub expires_at_ms: i64,
    pub needs_human: bool,
    /// Re-verified now: a key revoked since the approval was signed does not carry it forward.
    pub verifies: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct PointerEvidence {
    pub artifact_digest: String,
    pub estimator_version: String,
    pub revision: i64,
    pub approval_id: Option<Uuid>,
    /// Whether the pointer already names the candidate this pack describes.
    pub is_current_candidate: bool,
}

impl Pack {
    /// The checks that did not pass, in the order they were run.
    pub fn blocking(&self) -> Vec<&Check> {
        self.checks.iter().filter(|check| !check.passed).collect()
    }

    /// Whether every check passed. This is not authority to promote — `release::promote` decides that, from
    /// the rows, again, at the moment of the write. It says the pack has nothing unexplained in it.
    pub fn ready(&self) -> bool {
        self.checks.iter().all(|check| check.passed)
    }

    pub fn digest(&self) -> Result<String> {
        Ok(tandem_manifest::canonical_digest(&serde_json::to_value(
            self,
        )?)?)
    }

    pub fn to_json(&self) -> Result<String> {
        Ok(serde_json::to_string_pretty(&serde_json::to_value(self)?)?)
    }
}

/// What the release decision rests on, read out of the registry. `store` is the trust as it stands now, so a
/// revoked key stops being able to carry an approval forward, and `at_ms` is the instant all the windows are
/// measured against.
pub async fn build(
    db: &PgPool,
    store: &TrustStore,
    artifact_digest: &str,
    at_ms: i64,
) -> Result<Pack> {
    let candidate = registry::candidate_by_artifact(db, artifact_digest)
        .await?
        .with_context(|| format!("no candidate is registered for {artifact_digest}"))?;

    let lineage = lineage(db, &candidate).await?;
    let cycles = cycles(db, &candidate).await?;
    let counterexamples = counterexamples(db, &candidate).await?;
    let hypotheses = hypotheses(db, &cycles).await?;
    let gates = gates(db, &candidate, store, at_ms).await?;
    let approval = approval(db, &gates, &candidate, store, at_ms).await?;
    let pointer = pointer(db, &candidate).await?;
    let attestation = attestation(db, &gates).await?;
    let cost = cost(db, &cycles).await?;

    let mut checks = Vec::new();
    checks.push(class_derived(&candidate));
    checks.push(class_declared(&candidate));
    checks.push(research_ran(&cycles));
    checks.push(cycles_closed(&cycles));
    checks.push(spend_within_budget(&cycles));
    checks.push(sandbox_measured(&cycles));
    checks.push(counterexample_filed(&gates, &counterexamples));
    checks.push(cost_within_quota(&cost));
    checks.push(gate_measured(&gates));
    checks.push(holdout_discipline(&attestation, &gates, at_ms));
    checks.push(independent_validation(&gates, &attestation, &candidate));
    checks.push(approval_current(&approval, &gates, &candidate));

    let pack = Pack {
        schema_version: SCHEMA_VERSION,
        built_at_ms: at_ms,
        artifact_digest: candidate.artifact_digest.clone(),
        candidate_id: candidate.id,
        generated_by: candidate.generated_by.clone(),
        declared_class: candidate.declared_class.clone(),
        derived_class: candidate.derived_class.clone(),
        state: candidate.state.clone(),
        policy_id: candidate.policy_id.clone(),
        engine_version: candidate.engine_version.clone(),
        config_digest: candidate.config_digest.clone(),
        config: candidate.config.0.clone(),
        capabilities: candidate.capabilities.clone(),
        lineage,
        blocked: candidate.blocked().map(str::to_owned),
        cycles,
        counterexamples,
        hypotheses,
        gates,
        approval,
        pointer,
        cost,
        attestation,
        checks,
        caveats: CAVEATS.to_vec(),
    };

    // A pack is meant to be handed to somebody else. Participant detail in it is a breach, not a finding,
    // so this refuses rather than reporting.
    check_person_free("evidence pack", &serde_json::to_value(&pack)?)
        .context("the evidence pack cannot be published as it stands")?;
    Ok(pack)
}

/// What a pack can never establish, stated in the pack so a forwarded file keeps them attached.
pub const CAVEATS: &[&str] = &[
    "Synthetic research only. Nothing in this pack is participant evidence, and no cycle here read participant data.",
    "A passing gate report is not proof of improvement outside the corpus it measured (addendum 7.4).",
    "Separate packages, processes or key files are not independence. Only the two distinct signing keys below are.",
    "This pack records negative findings and trial counts. A view of it with those removed is not evidence.",
    "Nothing here is release authority: the controller re-checks these rows at the moment of the write.",
];

fn string_field(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .filter(|text| !text.is_empty())
}

/// The parent chain, oldest first. A registry row that names itself as its own parent is refused by the
/// table; a longer chain than this is cut, and the cut is visible because the last entry's parent is absent.
async fn lineage(db: &PgPool, candidate: &Candidate) -> Result<Vec<Lineage>> {
    let mut chain = Vec::new();
    let mut seen = BTreeSet::from([candidate.id]);
    let mut parent = candidate.parent_id;
    while let Some(id) = parent {
        ensure!(
            chain.len() < MAX_LINEAGE,
            "the candidate's parent chain is longer than {MAX_LINEAGE} and is not walked"
        );
        let Some(row) = registry::read_candidate(db, id).await? else {
            break;
        };
        if !seen.insert(row.id) {
            break;
        }
        parent = row.parent_id;
        chain.push(row.into());
    }
    chain.reverse();
    Ok(chain)
}

/// The cycles that bear on this candidate: the one that produced it, and any that filed a failure against it.
async fn cycles(db: &PgPool, candidate: &Candidate) -> Result<Vec<CycleEvidence>> {
    let rows = sqlx::query_as::<_, ResearchCycle>(
        "SELECT * FROM research_cycles
          WHERE id = $1
             OR id IN (SELECT cycle_id FROM counterexamples WHERE candidate_id = $2 AND cycle_id IS NOT NULL)
          ORDER BY created_at, id",
    )
    .bind(candidate.research_cycle_id)
    .bind(candidate.id)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(CycleEvidence::from).collect())
}

async fn counterexamples(
    db: &PgPool,
    candidate: &Candidate,
) -> Result<Vec<CounterexampleEvidence>> {
    let rows = sqlx::query_as::<_, (Uuid, String, String, bool, String, Option<Uuid>, i64, Value)>(
        "SELECT id, failure_digest, status, minimized, split, cycle_id, expires_at_ms, reproduction
           FROM counterexamples
          WHERE candidate_id = $1
             OR cycle_id = $2
          ORDER BY created_at, id LIMIT 64",
    )
    .bind(candidate.id)
    .bind(candidate.research_cycle_id)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(
            |(
                id,
                failure_digest,
                status,
                minimized,
                split,
                cycle_id,
                expires_at_ms,
                reproduction,
            )| {
                CounterexampleEvidence {
                    id,
                    failure_digest,
                    status,
                    minimized,
                    split,
                    cycle_id,
                    expires_at_ms,
                    reproduction,
                }
            },
        )
        .collect())
}

async fn hypotheses(db: &PgPool, cycles: &[CycleEvidence]) -> Result<Vec<HypothesisEvidence>> {
    let ids: Vec<Uuid> = cycles.iter().map(|cycle| cycle.id).collect();
    let rows = sqlx::query_as::<
        _,
        (
            Uuid,
            String,
            String,
            i32,
            Option<f64>,
            Option<f64>,
            Option<String>,
            Option<Uuid>,
        ),
    >(
        "SELECT id, claim, status, sample_count, ci_low, ci_high, method, cycle_id
           FROM research_hypotheses WHERE cycle_id = ANY($1) ORDER BY created_at, id LIMIT 64",
    )
    .bind(&ids)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(
            |(id, claim, status, sample_count, ci_low, ci_high, method, cycle_id)| {
                HypothesisEvidence {
                    id,
                    claim,
                    status,
                    sample_count,
                    ci_low,
                    ci_high,
                    method,
                    cycle_id,
                }
            },
        )
        .collect())
}

/// Every closed measurement of this candidate, with its gate report re-verified from the row's own
/// signature. A run still `running` is not evidence and is left out; a closed run whose signature does not
/// hold is kept, and reported as broken.
async fn gates(
    db: &PgPool,
    candidate: &Candidate,
    store: &TrustStore,
    at_ms: i64,
) -> Result<Vec<GateEvidence>> {
    let runs = sqlx::query_as::<_, registry::EvaluationRun>(
        "SELECT * FROM evaluation_runs WHERE candidate_id = $1 AND state <> 'running'
          ORDER BY finished_at DESC NULLS LAST, started_at DESC LIMIT 8",
    )
    .bind(candidate.id)
    .fetch_all(db)
    .await?;
    let mut gates = Vec::new();
    for run in runs {
        let signature = run
            .signature
            .as_ref()
            .and_then(|Json(envelope)| envelope.get("key_id"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let (report, error) = match run.verified(db, store, at_ms).await {
            Ok(report) => (Some(report), None),
            Err(error) => (None, Some(error.to_string())),
        };
        let measured = report
            .as_ref()
            .map(|report| release::Measured::of(report, candidate));
        let corpus_digest = string_field(&run.results.0, "corpus_digest")
            .or_else(|| report.as_ref().map(|report| report.corpus_digest.clone()));
        gates.push(GateEvidence {
            run_id: run.id,
            state: run.state,
            seed: run.seed,
            case_count: run.case_count,
            baseline_digest: run.baseline_digest,
            policy_digest: run.policy_digest,
            corpus_digest,
            dataset_manifest_id: run.dataset_manifest_id,
            report_digest: run.report_digest,
            evaluator_key_id: signature,
            claim: report
                .as_ref()
                .map(|report| report.claim.as_str().to_owned())
                .or_else(|| {
                    string_field(
                        &run.report
                            .clone()
                            .map(|Json(row)| row)
                            .unwrap_or(Value::Null),
                        "claim",
                    )
                }),
            blocks: report
                .as_ref()
                .map(|report| report.blocks.clone())
                .unwrap_or_default(),
            changes_credit: measured.map(|m| m.changes_credit),
            changes_status: measured.map(|m| m.changes_status),
            changes_policy: measured.map(|m| m.changes_policy),
            verified: report.is_some(),
            error,
        });
    }
    Ok(gates)
}

/// The approval that covers the strongest measurement, verified the way a promotion would verify it.
async fn approval(
    db: &PgPool,
    gates: &[GateEvidence],
    candidate: &Candidate,
    store: &TrustStore,
    at_ms: i64,
) -> Result<Option<ApprovalEvidence>> {
    // A sealed report whose signature no longer holds still has an approval row, and the pack has to say the
    // row does not stand rather than that no row was ever filed. Those are different refusals, and the
    // difference is what an operator needs to see after a revocation.
    let Some(gate) = gates
        .iter()
        .find(|gate| gate.verified && gate.report_digest.is_some())
        .or_else(|| gates.iter().find(|gate| gate.report_digest.is_some()))
    else {
        return Ok(None);
    };
    let Some(row) = registry::approval_for_evidence(
        db,
        &candidate.artifact_digest,
        &gate.policy_digest,
        gate.report_digest.as_deref().unwrap_or_default(),
    )
    .await?
    else {
        return Ok(None);
    };
    let (verifies, error) = match release::verify(db, store, at_ms, &row).await {
        Ok(_) => (true, None),
        Err(error) => (false, Some(error.to_string())),
    };
    let needs_human = row.needs_human();
    Ok(Some(ApprovalEvidence {
        id: row.id,
        effect_class: row.effect_class,
        approver_kind: row.approver_kind,
        approver_id: row.approver_id,
        gate_report_digest: row.gate_report_digest.clone(),
        authorized_at_ms: row.authorized_at_ms,
        expires_at_ms: row.expires_at_ms,
        needs_human,
        verifies,
        error,
    }))
}

async fn pointer(db: &PgPool, candidate: &Candidate) -> Result<Option<PointerEvidence>> {
    Ok(registry::current_pointer(db)
        .await?
        .map(|pointer| PointerEvidence {
            artifact_digest: pointer.artifact_digest.clone(),
            estimator_version: pointer.estimator_version,
            revision: pointer.revision,
            approval_id: pointer.approval_id,
            is_current_candidate: pointer.artifact_digest == candidate.artifact_digest,
        }))
}

/// The dataset the release measurement was made on, as the validator's rows describe it.
async fn attestation(db: &PgPool, gates: &[GateEvidence]) -> Result<Attestation> {
    let Some(gate) = gates.iter().find(|gate| gate.verified) else {
        return Ok(Attestation {
            uses_recorded: 0,
            contaminated: false,
            ..Attestation::default()
        });
    };
    let dataset = holdout::manifest(db, gate.dataset_manifest_id).await?;
    let Some(row) = dataset else {
        return Ok(Attestation {
            dataset_manifest_id: Some(gate.dataset_manifest_id),
            uses_recorded: 0,
            contaminated: false,
            ..Attestation::default()
        });
    };
    let uses = holdout::usage_ledger(db, row.id).await?;
    let contaminated = holdout::audit_contamination(db, 256)
        .await?
        .into_iter()
        .any(|hit| hit.left_manifest == row.id || hit.right_manifest == row.id);
    Ok(Attestation {
        dataset_manifest_id: Some(row.id),
        dataset_name: Some(row.name),
        dataset_version: Some(row.version),
        purpose: Some(row.purpose),
        membership_digest: Some(row.membership_digest),
        member_count: Some(row.member_count),
        split_dimension: Some(row.split_dimension),
        validator_key_id: string_field(&row.signature, "key_id"),
        status: Some(row.status),
        invalidation_reason: row.invalidation_reason,
        expires_at_ms: Some(row.expires_at_ms),
        access_used: Some(row.access_used),
        access_budget: Some(row.access_budget),
        release_attempts: Some(row.release_attempts),
        uses_recorded: uses.len() as i64,
        contaminated,
    })
}

async fn cost(db: &PgPool, cycles: &[CycleEvidence]) -> Result<Cost> {
    let mut by_band: BTreeMap<String, BandCost> = BTreeMap::new();
    let mut cpu_ms = 0;
    let mut cases = 0;
    for cycle in cycles {
        cpu_ms += cycle.spent_cpu_ms;
        cases += i64::from(cycle.spent_cases);
        let band = by_band.entry(cycle.band.clone()).or_default();
        band.cycles += 1;
        band.cpu_ms += cycle.spent_cpu_ms;
        band.cases += i64::from(cycle.spent_cases);
    }
    Ok(Cost {
        cycles: cycles.len(),
        cpu_ms,
        cases,
        by_band,
        day_cpu_ceiling_ms: DAILY_CPU_MS,
        day_case_ceiling: DAILY_CASES,
        spent_today_cpu_ms: registry::spent_cpu_today_ms(db).await?,
        spent_today_cases: registry::spent_cases_today(db).await?,
    })
}

fn class_derived(candidate: &Candidate) -> Check {
    match (candidate.blocked(), candidate.derived()) {
        (None, Some(class)) => Check::pass(
            "class_derived",
            format!(
                "the controller derived {} from the configuration and the measured diff",
                class.as_str(),
            ),
        ),
        (_, None) => Check::fail(
            "class_derived",
            "no effect class has been derived, so nothing here says what the change does",
        ),
        (Some(reason), Some(_)) => Check::fail("class_derived", reason.to_string()),
    }
}

fn class_declared(candidate: &Candidate) -> Check {
    match candidate.derived() {
        Some(derived) if derived.as_str() == candidate.declared_class => Check::pass(
            "class_declared_matches",
            format!(
                "the candidate labelled {} and the controller agrees",
                candidate.declared_class
            ),
        ),
        Some(derived) => Check::fail(
            "class_declared_matches",
            format!(
                "the candidate labelled itself {} while the controller derived {}; the wrong \
                 self-label stands in the row and needs a human answer",
                candidate.declared_class,
                derived.as_str()
            ),
        ),
        None => Check::fail(
            "class_declared_matches",
            format!(
                "the candidate labelled itself {} and nothing has checked that",
                candidate.declared_class
            ),
        ),
    }
}

fn research_ran(cycles: &[CycleEvidence]) -> Check {
    if cycles.is_empty() {
        return Check::fail(
            "research_ran",
            "the candidate cites no research cycle, so this is an engineering patch with measurements \
             attached rather than something the loop produced",
        );
    }
    Check::pass(
        "research_ran",
        format!("{} cycle(s) are cited against this candidate", cycles.len()),
    )
}

fn cycles_closed(cycles: &[CycleEvidence]) -> Check {
    let open: Vec<String> = cycles
        .iter()
        .filter(|cycle| !matches!(cycle.state.as_str(), "completed" | "failed" | "cancelled"))
        .map(|cycle| format!("{} is {}", cycle.id, cycle.state))
        .collect();
    if open.is_empty() {
        Check::pass(
            "cycles_closed",
            format!("every cited cycle is closed: {}", states(cycles)),
        )
    } else {
        Check::fail(
            "cycles_closed",
            format!(
                "{} cited cycle(s) are still open: {}",
                open.len(),
                open.join(", ")
            ),
        )
    }
}

fn states(cycles: &[CycleEvidence]) -> String {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for cycle in cycles {
        *counts.entry(cycle.state.as_str()).or_default() += 1;
    }
    counts
        .into_iter()
        .map(|(state, count)| format!("{count} {state}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn spend_within_budget(cycles: &[CycleEvidence]) -> Check {
    let over: Vec<String> = cycles
        .iter()
        .filter(|cycle| {
            cycle.spent_cpu_ms > cycle.budget_cpu_ms || cycle.spent_cases > cycle.budget_cases
        })
        .map(|cycle| {
            format!(
                "{} spent {}ms/{} cases against {}ms/{}",
                cycle.id,
                cycle.spent_cpu_ms,
                cycle.spent_cases,
                cycle.budget_cpu_ms,
                cycle.budget_cases
            )
        })
        .collect();
    if over.is_empty() {
        Check::pass(
            "spend_within_budget",
            "no cited cycle charged more than the budget its row froze",
        )
    } else {
        Check::fail("spend_within_budget", over.join("; "))
    }
}

/// The worker's refusal to run unproven is only auditable if a reader can see it. A completed cycle without
/// a measured sandbox is a run nobody can bound.
fn sandbox_measured(cycles: &[CycleEvidence]) -> Check {
    let completed: Vec<&CycleEvidence> = cycles
        .iter()
        .filter(|cycle| cycle.state == "completed")
        .collect();
    let missing = completed
        .iter()
        .filter(|cycle| cycle.sandbox.is_none())
        .count();
    if completed.is_empty() {
        return Check::fail(
            "sandbox_measured",
            "no cited cycle completed, so there is no measured run to describe",
        );
    }
    if missing > 0 {
        return Check::fail(
            "sandbox_measured",
            format!(
                "{missing} of {} completed cycle(s) filed no sandbox measurement",
                completed.len()
            ),
        );
    }
    let bad: Vec<String> = completed
        .iter()
        .filter_map(|cycle| {
            let proof = cycle.sandbox.as_ref()?;
            let pinned = proof.asked.core.is_some();
            let shown = proof.allowed_cpus == 1
                && proof.network_blocked
                && proof.environment_hidden
                && proof.host_paths_hidden
                && proof.cpu_seconds <= proof.asked.cpu_seconds
                && proof.address_space_bytes <= proof.asked.address_space_bytes;
            (!shown).then(|| {
                format!(
                    "{}: {} cpu, network_blocked={}, environment_hidden={}, host_paths_hidden={}",
                    cycle.id, proof.allowed_cpus, proof.network_blocked, proof.environment_hidden,
                    proof.host_paths_hidden
                )
            })
            .or_else(|| (!pinned).then(|| format!("{}: the child was never pinned to one cpu", cycle.id)))
        })
        .collect();
    if bad.is_empty() {
        Check::pass(
            "sandbox_measured",
            format!(
                "{} completed cycle(s) each measured one cpu, a blocked network, a hidden environment and \
                 hidden host paths from inside their own sandbox",
                completed.len()
            ),
        )
    } else {
        Check::fail("sandbox_measured", bad.join("; "))
    }
}

fn counterexample_filed(
    gates: &[GateEvidence],
    counterexamples: &[CounterexampleEvidence],
) -> Check {
    let claims = gates
        .iter()
        .any(|gate| gate.claim.as_deref() == Some("improvement"));
    let filed = counterexamples
        .iter()
        .filter(|row| row.status != "invalidated")
        .count();
    if claims && filed == 0 {
        return Check::fail(
            "counterexample_filed",
            "a gate report claims an improvement that no filed counterexample asked for",
        );
    }
    if filed == 0 {
        return Check::fail(
            "counterexample_filed",
            "no failure was filed against this candidate, so the loop found nothing to fix",
        );
    }
    let minimized = counterexamples
        .iter()
        .filter(|row| row.minimized && row.status != "invalidated")
        .count();
    Check::pass(
        "counterexample_filed",
        format!("{filed} counterexample(s) are on file, {minimized} of them minimized"),
    )
}

fn cost_within_quota(cost: &Cost) -> Check {
    if cost.cpu_ms > cost.day_cpu_ceiling_ms || cost.cases > cost.day_case_ceiling {
        return Check::fail(
            "cost_within_quota",
            format!(
                "the cited cycles cost {}ms / {} cases, past a day's ceiling of {}ms / {} cases",
                cost.cpu_ms, cost.cases, cost.day_cpu_ceiling_ms, cost.day_case_ceiling
            ),
        );
    }
    if cost.spent_today_cpu_ms > cost.day_cpu_ceiling_ms
        || cost.spent_today_cases > cost.day_case_ceiling
    {
        return Check::fail(
            "cost_within_quota",
            format!(
                "today has already cost {}ms / {} cases against a ceiling of {}ms / {} cases",
                cost.spent_today_cpu_ms,
                cost.spent_today_cases,
                cost.day_cpu_ceiling_ms,
                cost.day_case_ceiling
            ),
        );
    }
    Check::pass(
        "cost_within_quota",
        format!(
            "the cited cycles cost {}ms / {} cases; today has cost {}ms / {} of {}ms / {} allowed",
            cost.cpu_ms,
            cost.cases,
            cost.spent_today_cpu_ms,
            cost.spent_today_cases,
            cost.day_cpu_ceiling_ms,
            cost.day_case_ceiling,
        ),
    )
}

fn gate_measured(gates: &[GateEvidence]) -> Check {
    let verified: Vec<&GateEvidence> = gates.iter().filter(|gate| gate.verified).collect();
    let Some(gate) = verified.first() else {
        return Check::fail(
            "gate_measured",
            if gates.is_empty() {
                "nothing has measured this candidate against a baseline"
            } else {
                "every gate report on file fails to verify against the trust store as it stands now"
            },
        );
    };
    // The floor the report has to clear to mean anything: a case with no control answers nothing (§12).
    if gate.case_count < 2 {
        return Check::fail(
            "gate_measured",
            format!(
                "the strongest measurement scored {} case(s), which is not a case and its control",
                gate.case_count
            ),
        );
    }
    if gate.corpus_digest.is_none() {
        return Check::fail(
            "gate_measured",
            format!(
                "the run {} does not name the corpus it measured",
                gate.run_id
            ),
        );
    }
    Check::pass(
        "gate_measured",
        format!(
            "{} scored {} paired cases ({}); blocks: {}",
            gate.run_id,
            gate.case_count,
            gate.claim.as_deref().unwrap_or("unknown"),
            if gate.blocks.is_empty() {
                "none".to_owned()
            } else {
                gate.blocks.join(", ")
            }
        ),
    )
}

fn holdout_discipline(attestation: &Attestation, gates: &[GateEvidence], at_ms: i64) -> Check {
    let Some(id) = attestation.dataset_manifest_id else {
        return Check::fail(
            "holdout_discipline",
            if gates.is_empty() {
                "the measurement names no dataset manifest, so nothing shows the test data was held out"
            } else {
                // The run row does name a manifest. Only a report that verifies makes that a claim the pack
                // can repeat, so the dataset's own discipline goes unreported rather than laundered.
                "no gate report on file verifies, so the dataset its run names is not vouched for here"
            },
        );
    };
    if attestation.contaminated {
        return Check::fail(
            "holdout_discipline",
            format!(
                "{id} shares a trace, participant group or generator family with another partition"
            ),
        );
    }
    if attestation.status.as_deref() == Some("invalidated") {
        return Check::fail(
            "holdout_discipline",
            format!(
                "{id} was invalidated: {}",
                attestation
                    .invalidation_reason
                    .as_deref()
                    .unwrap_or("no reason recorded")
            ),
        );
    }
    if attestation
        .expires_at_ms
        .is_some_and(|expires| expires <= at_ms)
    {
        return Check::fail(
            "holdout_discipline",
            format!("the dataset {} is past its own expiry", id),
        );
    }
    if attestation.purpose.as_deref() != Some("release") {
        return Check::fail(
            "holdout_discipline",
            format!(
                "{id} is a {} dataset: development or validation data may be inspected repeatedly and \
                 cannot carry a release decision",
                attestation.purpose.as_deref().unwrap_or("unrecorded")
            ),
        );
    }
    if attestation.release_attempts.unwrap_or(0) > 1 {
        return Check::fail(
            "holdout_discipline",
            format!(
                "{id} records {} release attempts against a budget of one",
                attestation.release_attempts.unwrap_or(0)
            ),
        );
    }
    Check::pass(
        "holdout_discipline",
        format!(
            "{id} ({} v{}) is a release dataset, unexpired and uncontaminated, with {} release attempt(s) \
             and {} of {} accesses recorded",
            attestation.dataset_name.as_deref().unwrap_or("unnamed"),
            attestation.dataset_version.unwrap_or(0),
            attestation.release_attempts.unwrap_or(0),
            attestation.access_used.unwrap_or(0),
            attestation.access_budget.unwrap_or(0),
        ),
    )
}

/// The only independence a pack can show: two different keys, both trusted, on the two sides of the
/// measurement. Anything stronger — separate packages, separate machines — is not visible from here.
fn independent_validation(
    gates: &[GateEvidence],
    attestation: &Attestation,
    candidate: &Candidate,
) -> Check {
    let Some(evaluator) = gates
        .iter()
        .find(|gate| gate.verified)
        .and_then(|gate| gate.evaluator_key_id.clone())
    else {
        return Check::fail(
            "independent_validation",
            "no verified gate report carries a signing key to compare",
        );
    };
    let Some(validator) = attestation.validator_key_id.clone() else {
        return Check::fail(
            "independent_validation",
            "the dataset has no validator signature, so there is no second hand on the test data",
        );
    };
    if evaluator == validator {
        return Check::fail(
            "independent_validation",
            format!(
                "the gate report and the dataset manifest were both signed by key {}",
                &evaluator[..12]
            ),
        );
    }
    Check::pass(
        "independent_validation",
        format!(
            "the gate report was signed by key {} and the dataset by key {}; the candidate came from \
             \"{}\", an automation with no signing key of its own, which is why these two signatures are \
             the whole claim this pack can make",
            &evaluator[..12],
            &validator[..12],
            candidate.generated_by,
        ),
    )
}

fn approval_current(
    approval: &Option<ApprovalEvidence>,
    gates: &[GateEvidence],
    candidate: &Candidate,
) -> Check {
    let Some(row) = approval else {
        let needs_human = gates.iter().any(|gate| {
            gate.verified
                && (gate.changes_credit == Some(true)
                    || gate.changes_status == Some(true)
                    || gate.changes_policy == Some(true))
        });
        return Check::fail(
            "approval_current",
            if needs_human {
                "the measurement says this changes protected output, and no approval covers it"
            } else {
                "no approval row covers the strongest measurement on file"
            },
        );
    };
    if !row.verifies {
        return Check::fail(
            "approval_current",
            format!(
                "approval {} does not stand now: {}",
                row.id,
                row.error.as_deref().unwrap_or("unknown")
            ),
        );
    }
    if row.needs_human && row.approver_kind != "human" {
        return Check::fail(
            "approval_current",
            format!(
                "approval {} was filed by a {} and the change needs a named person",
                row.id, row.approver_kind
            ),
        );
    }
    if let Some(reason) = candidate.blocked() {
        return Check::fail("approval_current", reason.to_string());
    }
    Check::pass(
        "approval_current",
        format!(
            "approval {} ({}{}, class {}) verifies against the trust store as it stands now and expires at {}",
            row.id,
            row.approver_kind,
            row.approver_id
                .map(|id| format!(" {id}"))
                .unwrap_or_default(),
            row.effect_class,
            row.expires_at_ms,
        ),
    )
}
