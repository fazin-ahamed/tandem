// SPDX-License-Identifier: AGPL-3.0-only

pub mod bundle;
pub mod candidate;
pub mod dataset;
pub mod evaluation;
pub mod holdout;
pub mod privacy;
pub mod registry;
pub mod release_model;
pub mod scenario;
pub mod shadow;
pub mod synthetic;
pub mod temporal;
pub mod work_evidence;
pub mod work_evidence_intake;

use anyhow::{Result, ensure};
use scenario::{FAMILIES, Observations, Scenario, generate, validate_reference};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use tandem_engine::{ENGINE_VERSION, Ledger, Policy, Span, compute, input_digest};

/// The migration series the registry tables live in, shared with the server.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

/// The variable a research worker sets before it enters the sandbox and looks for once inside. If it survives,
/// the sandbox kept the worker's environment, and whatever the worker holds, database URLs included, is
/// readable by the code it is running.
pub const PROBE_CANARY: &str = "TANDEM_RESEARCH_CANARY";

/// Files a sandboxed runner has no business seeing. These are the ordinary ones on any Linux machine, which is
/// the point: a sandbox that hides them is hiding the host, not just a path we made up.
pub const PROBE_HOST_PATHS: &[&str] = &["/etc/passwd", "/home", "/root", "/usr/bin"];

/// The schema a report is written at, and the number a cycle row freezes alongside its seed and policy. Both
/// sides read this one constant, so an artifact cannot be filed under a schema the writer never produced.
pub const REPORT_SCHEMA_VERSION: u32 = 1;

/// What one day of research may cost, all bands together: the addendum's initial quota of 2 CPU-hours a day,
/// and the case ceiling that follows from it (2 h ÷ 10 min cycles × 1 000 cases). A cycle's own ceilings are
/// per cycle (`registry::NewCycle`), so a day holds at most twelve of the largest cycles the registry accepts.
/// The scheduler refuses past them and the ops page reports against them, from this one place.
pub const DAILY_CPU_MS: i64 = 7_200_000;
pub const DAILY_CASES: i64 = 12_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Signature {
    ArrivalOrder,
    GlobalConservation,
    CreditOvercount,
    CreditUndercount,
    AgentRuntime,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "outcome",
    content = "reason",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum Verdict {
    Pass,
    Fail(Signature),
    Unresolved(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evaluation {
    pub input_digest: String,
    pub ledger: Ledger,
    pub reversed: Ledger,
}

pub fn evaluate(observations: &Observations) -> Result<Evaluation> {
    let mut events = observations.checked()?;
    let policy = Policy::strict();
    let ledger = compute(&events, &policy, observations.cutoff_ms);
    let inputs = input_digest(&events, observations.cutoff_ms);
    events.reverse();
    Ok(Evaluation {
        input_digest: inputs,
        ledger,
        reversed: compute(&events, &policy, observations.cutoff_ms),
    })
}

fn assess(scenario: &Scenario, evaluation: &Evaluation) -> Verdict {
    if evaluation.ledger != evaluation.reversed {
        return Verdict::Fail(Signature::ArrivalOrder);
    }
    let mut spans: Vec<_> = evaluation.ledger.spans.iter().map(|s| s.span).collect();
    spans.sort();
    if spans.windows(2).any(|pair| pair[0].end > pair[1].start) {
        return Verdict::Fail(Signature::GlobalConservation);
    }
    let reference = &scenario.reference;
    let totals = evaluation
        .ledger
        .totals(None, Span::new(reference.from_ms, reference.to_ms));
    if totals.credit_ms > reference.credit_ms {
        Verdict::Fail(Signature::CreditOvercount)
    } else if totals.credit_ms < reference.credit_ms {
        Verdict::Fail(Signature::CreditUndercount)
    } else if totals.agent_wall_ms != reference.agent_ms {
        Verdict::Fail(Signature::AgentRuntime)
    } else {
        Verdict::Pass
    }
}

pub fn check(scenario: &Scenario) -> Verdict {
    check_with(scenario, &evaluate)
}

fn check_with(
    scenario: &Scenario,
    evaluator: &impl Fn(&Observations) -> Result<Evaluation>,
) -> Verdict {
    replay_with(scenario, evaluator).0
}

fn replay_with(
    scenario: &Scenario,
    evaluator: &impl Fn(&Observations) -> Result<Evaluation>,
) -> (Verdict, Option<Evaluation>) {
    if let Err(error) = validate_reference(&scenario.observations, &scenario.reference) {
        return (Verdict::Unresolved(error.to_string()), None);
    }
    match evaluator(&scenario.observations) {
        Ok(evaluation) => (assess(scenario, &evaluation), Some(evaluation)),
        Err(error) => (Verdict::Unresolved(error.to_string()), None),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub pairs: u32,
    pub oracle_calls: u32,
    pub reduction_calls: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            pairs: 32,
            oracle_calls: 2048,
            reduction_calls: 128,
        }
    }
}

impl Limits {
    pub fn validate(self) -> Result<()> {
        ensure!(
            (1..=500).contains(&self.pairs),
            "pairs must be between 1 and 500"
        );
        ensure!(
            (1..=20_000).contains(&self.oracle_calls),
            "oracle_calls must be between 1 and 20000"
        );
        ensure!(
            self.reduction_calls <= 512,
            "reduction_calls must be at most 512"
        );
        Ok(())
    }
}

pub(crate) struct Budget {
    used: u32,
    limit: u32,
}

impl Budget {
    fn take(&mut self) -> bool {
        if self.used == self.limit {
            return false;
        }
        self.used += 1;
        true
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reduction {
    pub scenario: Scenario,
    pub evaluation: Evaluation,
    pub signature: Signature,
    pub oracle_calls: u32,
    pub one_minimal: bool,
}

fn reduce(
    original: &Scenario,
    original_evaluation: &Evaluation,
    signature: Signature,
    budget: &mut Budget,
    limit: u32,
    evaluator: &impl Fn(&Observations) -> Result<Evaluation>,
) -> Reduction {
    let start = budget.used;
    let mut reduced = original.clone();
    let mut evaluation = original_evaluation.clone();
    let mut index = 0;
    while index < reduced.observations.events.len() {
        if budget.used - start == limit || !budget.take() {
            return Reduction {
                scenario: reduced,
                evaluation,
                signature,
                oracle_calls: budget.used - start,
                one_minimal: false,
            };
        }
        let mut candidate = reduced.clone();
        candidate.observations.events.remove(index);
        let (verdict, checked) = replay_with(&candidate, evaluator);
        if verdict == Verdict::Fail(signature) {
            reduced = candidate;
            evaluation = checked.unwrap();
            index = 0;
        } else {
            index += 1;
        }
    }
    Reduction {
        scenario: reduced,
        evaluation,
        signature,
        oracle_calls: budget.used - start,
        one_minimal: true,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticRule {
    AnyIdentity,
    ConflictingPayloads,
    ThreePayloads,
}

impl DiagnosticRule {
    pub fn diagnose(self, observations: &Observations) -> Result<usize> {
        let mut identities: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
        for event in observations.checked()? {
            let e = &event.envelope;
            identities
                .entry((e.device_id, e.event_id))
                .or_default()
                .insert(event.digest());
        }
        let minimum = match self {
            Self::AnyIdentity => 1,
            Self::ConflictingPayloads => 2,
            Self::ThreePayloads => 3,
        };
        Ok(identities
            .values()
            .filter(|values| values.len() >= minimum)
            .count())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CandidateResult {
    pub rule: DiagnosticRule,
    pub mutation_control: bool,
    pub checked: u32,
    pub false_positives: u32,
    pub false_negatives: u32,
    pub unresolved: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaseResult {
    pub scenario: Scenario,
    pub verdict: Verdict,
    pub evaluation: Option<Evaluation>,
    pub reduction: Option<Reduction>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Completion {
    NoFailureFound,
    EngineeringChangeRequired,
    Unresolved,
    BudgetExhausted,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub schema_version: u32,
    pub synthetic_only: bool,
    pub seed: u64,
    pub engine_version: String,
    pub policy_digest: String,
    pub limits: Limits,
    pub oracle_calls: u32,
    pub completion: Completion,
    pub cases: Vec<CaseResult>,
    pub development_candidates: Vec<CandidateResult>,
    pub diagnostic_improvement: Option<DiagnosticRule>,
    /// The bounded rule-parameter search. Additive: an artifact written before it existed still loads,
    /// and a search that never finished is absent rather than empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_search: Option<candidate::SweepReport>,
}

pub fn run(seed: u64, limits: Limits) -> Result<Report> {
    limits.validate()?;
    let mut budget = Budget {
        used: 0,
        limit: limits.oracle_calls,
    };
    let mut cases = Vec::new();
    let mut completion = Completion::NoFailureFound;
    'cases: for index in 0..limits.pairs {
        for control in [false, true] {
            if !budget.take() {
                completion = Completion::BudgetExhausted;
                break 'cases;
            }
            let scenario = generate(
                seed.wrapping_add(u64::from(index)),
                FAMILIES[index as usize % FAMILIES.len()],
                control,
            );
            let (verdict, evaluation) = replay_with(&scenario, &evaluate);
            let reduction = match verdict {
                Verdict::Fail(signature) => {
                    completion = Completion::EngineeringChangeRequired;
                    Some(reduce(
                        &scenario,
                        evaluation.as_ref().unwrap(),
                        signature,
                        &mut budget,
                        limits.reduction_calls,
                        &evaluate,
                    ))
                }
                Verdict::Unresolved(_) => {
                    if completion == Completion::NoFailureFound {
                        completion = Completion::Unresolved;
                    }
                    None
                }
                Verdict::Pass => None,
            };
            cases.push(CaseResult {
                scenario,
                verdict,
                evaluation,
                reduction,
            });
        }
    }
    let mut candidates = Vec::new();
    if cases.len() == limits.pairs as usize * 2 {
        for rule in [
            DiagnosticRule::ConflictingPayloads,
            DiagnosticRule::AnyIdentity,
            DiagnosticRule::ThreePayloads,
        ] {
            let mut result = CandidateResult {
                rule,
                mutation_control: rule != DiagnosticRule::ConflictingPayloads,
                checked: 0,
                false_positives: 0,
                false_negatives: 0,
                unresolved: 0,
            };
            for case in &cases {
                if !budget.take() {
                    completion = Completion::BudgetExhausted;
                    break;
                }
                if validate_reference(&case.scenario.observations, &case.scenario.reference)
                    .is_err()
                {
                    result.unresolved += 1;
                    continue;
                }
                let observed = rule.diagnose(&case.scenario.observations)?;
                let expected = case.scenario.reference.conflicting_identities;
                result.checked += 1;
                result.false_positives += u32::from(observed > expected);
                result.false_negatives += u32::from(observed < expected);
            }
            candidates.push(result);
            if completion == Completion::BudgetExhausted {
                break;
            }
        }
    }
    let mut search = None;
    if cases.len() == limits.pairs as usize * 2 {
        let observations: Vec<_> = cases
            .iter()
            .map(|case| case.scenario.observations.clone())
            .collect();
        let expected: Vec<_> = cases
            .iter()
            .map(|case| case.scenario.reference.conflicting_identities)
            .collect();
        let report = candidate::sweep(&observations, &expected, &mut budget)?;
        // An unfinished search is recorded on the search itself. It does not overwrite a failure the
        // cases already found, which is the more important fact.
        if !report.completed && completion == Completion::NoFailureFound {
            completion = Completion::BudgetExhausted;
        }
        search = Some(report);
    }
    let improvement = candidates.first().and_then(|baseline| {
        candidates
            .iter()
            .skip(1)
            .find(|candidate| {
                !candidate.mutation_control
                    && candidate.checked == cases.len() as u32
                    && candidate.unresolved == 0
                    && candidate.false_positives == 0
                    && candidate.false_negatives < baseline.false_negatives
            })
            .map(|candidate| candidate.rule)
    });
    Ok(Report {
        schema_version: REPORT_SCHEMA_VERSION,
        synthetic_only: true,
        seed,
        engine_version: ENGINE_VERSION.to_owned(),
        policy_digest: Policy::strict().digest(),
        limits,
        oracle_calls: budget.used,
        completion,
        cases,
        development_candidates: candidates,
        diagnostic_improvement: improvement,
        candidate_search: search,
    })
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    pub digest: String,
    pub report: Report,
}

impl Artifact {
    pub fn new(report: Report) -> Result<Self> {
        let digest = Self::digest(&report)?;
        Ok(Self { digest, report })
    }

    fn digest(report: &Report) -> Result<String> {
        let mut hash = Sha256::new();
        hash.update(b"tandem-synthetic-research-v1\0");
        hash.update(serde_json::to_vec(report)?);
        Ok(format!("sha256:{:x}", hash.finalize()))
    }

    /// The cheap half of `verify`: the engine the artifact claims and the digest it carries. A worker that
    /// just ran the experiment charges its CPU once; re-running it here would bill the day's quota twice.
    pub fn verify_integrity(&self) -> Result<()> {
        ensure!(
            self.report.engine_version == ENGINE_VERSION,
            "artifact uses a different engine version"
        );
        ensure!(
            self.digest == Self::digest(&self.report)?,
            "artifact digest mismatch"
        );
        Ok(())
    }

    /// Integrity, and the whole experiment again. This is what an independent reader does: the report is
    /// only evidence if someone else can produce the same bytes from the seed and limits it names.
    pub fn verify(&self) -> Result<()> {
        self.verify_integrity()?;
        ensure!(
            run(self.report.seed, self.report.limits)? == self.report,
            "artifact does not reproduce"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scenario::Family;

    #[test]
    fn real_engine_passes_all_synthetic_controls_and_stress_cases() {
        let report = run(7, Limits::default()).unwrap();
        assert_eq!(report.completion, Completion::NoFailureFound);
        assert_eq!(report.cases.len(), 64);
        assert!(
            report
                .cases
                .iter()
                .all(|case| case.verdict == Verdict::Pass)
        );
        assert_eq!(report.diagnostic_improvement, None);
        let candidates = &report.development_candidates;
        assert_eq!(
            candidates[0].false_positives + candidates[0].false_negatives,
            0
        );
        assert!(candidates[1].false_positives > 0);
        assert!(candidates[2].false_negatives > 0);
    }

    #[test]
    fn reference_or_manifest_cannot_change_candidate_observations() {
        let original = generate(1, Family::ConflictingIdentity, false);
        let observed = evaluate(&original.observations).unwrap();
        let diagnostic = DiagnosticRule::ConflictingPayloads
            .diagnose(&original.observations)
            .unwrap();
        let mut changed = original.clone();
        changed.manifest.seed = 999;
        changed.manifest.control = true;
        changed.reference.credit_ms = 500;
        assert_eq!(evaluate(&changed.observations).unwrap(), observed);
        assert_eq!(
            DiagnosticRule::ConflictingPayloads
                .diagnose(&changed.observations)
                .unwrap(),
            diagnostic
        );
        assert!(matches!(check(&changed), Verdict::Unresolved(_)));
    }

    #[test]
    fn invalid_references_and_oversized_inputs_never_reach_the_evaluator() {
        let mut scenario = generate(0, Family::HumanSpan, false);
        scenario.reference.version = 2;
        let forbidden = |_: &Observations| -> Result<Evaluation> {
            panic!("an invalid reference reached the evaluator")
        };
        assert!(matches!(
            check_with(&scenario, &forbidden),
            Verdict::Unresolved(_)
        ));
        scenario.reference.version = 1;
        scenario.observations.events =
            vec![scenario.observations.events[0].clone(); scenario::MAX_EVENTS + 1];
        assert!(matches!(
            check_with(&scenario, &forbidden),
            Verdict::Unresolved(_)
        ));
    }

    #[test]
    fn declarative_rules_reject_unknown_operators_and_actions() {
        for value in [
            serde_json::json!("change_policy"),
            serde_json::json!({"conflicting_payloads": {"command": "anything"}}),
            serde_json::json!({"repeat": {"limit": null}}),
        ] {
            assert!(serde_json::from_value::<DiagnosticRule>(value).is_err());
        }
    }

    #[test]
    fn fixed_seed_artifacts_reproduce_and_tampering_is_rejected() {
        let artifact = Artifact::new(
            run(
                19,
                Limits {
                    pairs: 5,
                    ..Limits::default()
                },
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(
            artifact,
            Artifact::new(run(19, artifact.report.limits).unwrap()).unwrap()
        );
        artifact.verify().unwrap();
        let mut changed = artifact.clone();
        changed.report.cases[0].scenario.reference.credit_ms += 1;
        assert!(changed.verify().is_err());
        let recomputed_hash = Artifact::new(changed.report).unwrap();
        assert!(recomputed_hash.verify().is_err());
    }

    #[test]
    fn budget_exhaustion_is_not_a_successful_search() {
        let report = run(
            0,
            Limits {
                oracle_calls: 1,
                ..Limits::default()
            },
        )
        .unwrap();
        assert_eq!(report.completion, Completion::BudgetExhausted);
        assert_eq!(report.oracle_calls, 1);
        assert_eq!(report.cases.len(), 1);
        assert!(report.development_candidates.is_empty());
        assert!(
            run(
                0,
                Limits {
                    pairs: 501,
                    ..Limits::default()
                }
            )
            .is_err()
        );
    }

    fn order_mutation(observations: &Observations) -> Result<Evaluation> {
        let mut result = evaluate(observations)?;
        // A labelled mutation control tests detection and reduction, not a purported engine defect.
        result.reversed.digest.push_str("-mutation-control");
        Ok(result)
    }

    #[test]
    fn reducer_keeps_the_signature_and_rechecks_reference_validity() {
        let mut scenario = generate(0, Family::ConflictingIdentity, false);
        scenario
            .observations
            .events
            .push(scenario.observations.events[0].clone());
        assert_eq!(
            check_with(&scenario, &order_mutation),
            Verdict::Fail(Signature::ArrivalOrder)
        );
        let mut budget = Budget {
            used: 0,
            limit: 100,
        };
        let reduced = reduce(
            &scenario,
            &order_mutation(&scenario.observations).unwrap(),
            Signature::ArrivalOrder,
            &mut budget,
            100,
            &order_mutation,
        );
        assert_eq!(reduced.scenario.observations.events.len(), 2);
        assert!(reduced.one_minimal);
        assert_eq!(reduced.scenario.reference, scenario.reference);
        assert_eq!(
            check_with(&reduced.scenario, &order_mutation),
            Verdict::Fail(Signature::ArrivalOrder)
        );
        for index in 0..2 {
            let mut invalid = reduced.scenario.clone();
            invalid.observations.events.remove(index);
            assert!(matches!(check(&invalid), Verdict::Unresolved(_)));
        }
        let stopped = reduce(
            &scenario,
            &order_mutation(&scenario.observations).unwrap(),
            Signature::ArrivalOrder,
            &mut budget,
            0,
            &order_mutation,
        );
        assert!(!stopped.one_minimal);
        assert_eq!(stopped.oracle_calls, 0);
    }

    #[test]
    fn reducer_rejects_a_different_failure_signature() {
        let mut scenario = generate(0, Family::ConflictingIdentity, false);
        scenario
            .observations
            .events
            .push(scenario.observations.events[0].clone());
        let mutation = |observations: &Observations| {
            let mut result = evaluate(observations)?;
            if observations.events.len() == 3 {
                result.reversed.digest.push_str("-mutation-control");
            } else {
                let substitute =
                    evaluate(&generate(0, Family::HumanSpan, false).observations)?.ledger;
                result.ledger = substitute.clone();
                result.reversed = substitute;
            }
            Ok(result)
        };
        let mut budget = Budget {
            used: 0,
            limit: 100,
        };
        let reduced = reduce(
            &scenario,
            &mutation(&scenario.observations).unwrap(),
            Signature::ArrivalOrder,
            &mut budget,
            100,
            &mutation,
        );
        assert_eq!(reduced.scenario.observations.events.len(), 3);
        assert!(reduced.one_minimal);
    }
}
