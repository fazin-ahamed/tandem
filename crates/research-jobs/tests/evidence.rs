// SPDX-License-Identifier: AGPL-3.0-only

//! Item 7, the evidence pack, against a real Postgres: one chain of registry rows built the way the loop
//! builds it (a cycle that closed inside a measured sandbox, the candidate it produced, a release dataset
//! signed by a validator, a gate report signed by an evaluator, a filed failure and a human approval on
//! top), and then one link broken at a time to ask whether the pack names the check it should name.
//!
//! Every input here is synthetic and the keys are fixed seeds. These tests are evidence that a pack reports
//! what its rows say, and that it refuses a pack that cannot be handed to a stranger. They are no evidence
//! that a release authority exists: no human reviewed anything here, and the approval row is a row this test
//! inserted (addendum 7.4, 9, 12.1).

use serde_json::json;
use sqlx::PgPool;
use std::collections::BTreeSet;
use tandem_manifest::{Signed, SigningKey, TrustStore};
use tandem_research::MIGRATOR;
use tandem_research::candidate::{Config, OutputDiff, derive_class};
use tandem_research::evaluation::{Claim, Gate, GateReport, evaluate_pair};
use tandem_research::holdout::{
    Dimension, Draft, Member, Provenance, Purpose, SourceKind, register,
};
use tandem_research::privacy::check_person_free;
use tandem_research::registry::{
    self, Candidate, CandidateState, CycleClose, CycleOutcome, NewCandidate, NewCounterexample,
    NewCycle, NewEvaluationRun, NewHypothesis,
};
use tandem_research_jobs::evidence::{self, CAVEATS, Check, Pack};
use tandem_research_jobs::release::{self, Approval, Measured};
use tandem_research_jobs::runner::Limits;
use tandem_research_jobs::worker::Proof;
use uuid::Uuid;

const NOW: i64 = 1_795_908_000_000;
const DAY_MS: i64 = 86_400_000;
/// Big enough to clear every gate floor.
const PAIRS: u32 = 50;
/// The engine version the reference was measured under, so the row is a real string rather than a stub.
const ENGINE: &str = "3.4.0";

fn digest(c: char) -> String {
    format!("sha256:{:064x}", c as u32)
}

fn namespaced(kind: u8, slot: usize) -> String {
    format!("sha256:{kind:02x}{slot:062x}")
}

/// The key that signs measurements and approvals.
fn evaluator() -> SigningKey {
    SigningKey::from_bytes(&[11u8; 32])
}

/// A second key, so the pack can show two hands on the two sides of the measurement.
fn validator() -> SigningKey {
    SigningKey::from_bytes(&[22u8; 32])
}

/// The reference rule, which is what the candidate is measured against.
fn candidate_config(artifact: char) -> Config {
    let mut config = Config::baseline();
    // The runtime budget carries the artifact letter so two tests register two candidates. The rules, and
    // therefore what the pair measures, are untouched.
    config.cost.max_runtime_ms = 1_000 + u32::from(artifact as u8 % 7) * 500;
    config
}

/// Weaker than the reference on purpose: a rule that fires only when three records share an identity misses
/// the groups the reference catches, so the reference is an honest improvement over it.
fn weaker() -> Config {
    let mut config = Config::baseline();
    config.rules[0].minimum = 3;
    config
}

/// What the child reported from inside its own sandbox: one cpu, no network, no environment, no host paths,
/// and ceilings it did not exceed.
fn proof() -> Proof {
    Proof {
        runner_digest: digest('r'),
        proven_at_ms: NOW - 60_000,
        asked: Limits::CYCLE,
        cpu_seconds: 540,
        address_space_bytes: 900 * 1024 * 1024,
        file_size_bytes: 4_096,
        open_files: 32,
        allowed_cpus: 1,
        network_blocked: true,
        environment_hidden: true,
        host_paths_hidden: true,
    }
}

async fn approver(db: &PgPool) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO users (id, handle) VALUES ($1, $2)")
        .bind(id)
        .bind(format!("rel{}", &Uuid::new_v4().simple().to_string()[..20]))
        .execute(db)
        .await
        .unwrap();
    id
}

/// A release-purpose dataset, registered the way the validator tool would: a signed manifest over synthetic
/// members, held out on participants, with its single use still unspent.
async fn dataset(db: &PgPool, name: &str, signer: &SigningKey) -> Uuid {
    let id = Uuid::new_v4();
    let shift = (name.bytes().last().unwrap_or(b'a') - b'a') as usize * 4;
    let draft = Draft {
        id,
        name: name.into(),
        version: 1,
        purpose: Purpose::Release,
        dimension: Dimension::Participant,
        members: (0..4)
            .map(|slot| Member {
                trace_digest: namespaced(0, shift + slot),
                participant_key: Some(namespaced(1, shift + slot)),
                project_key: Some(namespaced(2, shift + slot)),
                source_family: Some(SourceKind::Synthetic),
                generator_family: Some(format!("family-{}", shift + slot)),
                derived_from: None,
                occurred_at_ms: 1_795_903_200_000 + slot as i64 * 60_000,
            })
            .collect(),
        access_budget: 1,
        expires_at_ms: NOW + DAY_MS,
        provenance: Provenance {
            generator_version: "3.1.0".into(),
            seed_low: 1,
            seed_high: 500,
            source: "synthetic".into(),
            created_at_ms: 1_795_903_200_000,
        },
    };
    register(db, &draft, signer).await.unwrap();
    id
}

/// A cycle that ran, charged itself inside its own budget, and closed through the compare-and-swap a worker
/// closes with. `sandbox` is what it filed about its isolation, which a completed run has to have.
async fn cycle(db: &PgPool, dataset: Uuid, artifact: char, sandbox: bool) -> Uuid {
    let new = NewCycle {
        id: Uuid::new_v4(),
        parent_id: None,
        objective: "counterexample_repair".into(),
        band: "integrity".into(),
        seed: 7,
        selection: json!({"families": ["arrival_order"], "splits": ["held_out"], "dataset": dataset.to_string()}),
        baseline_digest: digest('b'),
        policy_digest: digest('p'),
        engine_version: ENGINE.into(),
        schema_version: 1,
        budget_cpu_ms: 300_000,
        budget_cases: 400,
    };
    let (row, _) = registry::enqueue_cycle(db, &new).await.unwrap();
    // The lease a worker would hold: the spend and the close below both check the fence they are given.
    sqlx::query(
        "UPDATE research_cycles SET state = 'running', fence = 1,
                lease_until = clock_timestamp() + interval '10 minutes'
         WHERE id = $1",
    )
    .bind(row.id)
    .execute(db)
    .await
    .unwrap();
    assert!(
        registry::record_spend(db, row.id, 1, 90_000, 100)
            .await
            .unwrap(),
        "the cycle still held its lease"
    );
    let result = json!({
        "artifact_digest": digest(artifact),
        "counterexamples": 1,
        "sandbox": sandbox.then(proof),
        "hypotheses_tested": 3,
    });
    let outcome = CycleOutcome::completed(90_000, 100, result);
    assert!(
        registry::commit_cycle(db, row.id, 1, CycleClose::Completed, &outcome)
            .await
            .unwrap(),
        "the row moved out from under the close"
    );
    row.id
}

/// Which links of the chain a test wants present. Every field is a link the pack reads.
struct Setup {
    /// The key that signs the dataset manifest. The evaluator's own key here means one hand on both sides.
    validator: SigningKey,
    cycle: bool,
    sandbox: bool,
    counterexample: bool,
    approval: Option<&'static str>,
}

impl Setup {
    /// The chain as a ready pack needs it: cycle, sandbox proof, filed failure, human approval.
    fn whole() -> Self {
        Self {
            validator: validator(),
            cycle: true,
            sandbox: true,
            counterexample: true,
            approval: Some("human"),
        }
    }
}

struct Chain {
    store: TrustStore,
    artifact: String,
    candidate: Candidate,
    cycle_id: Option<Uuid>,
    dataset: Uuid,
    run_id: Uuid,
    report: GateReport,
    measured: Measured,
    derived: String,
}

/// The whole chain, in the order the loop would produce it.
async fn chain(db: &PgPool, artifact: char, setup: &Setup) -> Chain {
    let evaluator = evaluator();
    let mut store = TrustStore::empty();
    store
        .add(&evaluator.verifying_key(), "evaluator", NOW - 1_000, None)
        .unwrap();
    if setup.validator.key_id() != evaluator.key_id() {
        store
            .add(
                &setup.validator.verifying_key(),
                "validator",
                NOW - 1_000,
                None,
            )
            .unwrap();
    }

    let dataset = dataset(db, &format!("holdout-{artifact}"), &setup.validator).await;
    let cycle_id = if setup.cycle {
        Some(cycle(db, dataset, artifact, setup.sandbox).await)
    } else {
        None
    };

    let config = candidate_config(artifact);
    let base =
        NewCandidate::from_rules(&config, &digest(artifact), "rule_search", "strict").unwrap();
    // `from_rules` labels the candidate with the ceiling its configuration implies, which for a read-only
    // rule is C0. What the pair measures is a finding difference, so the candidate that will stand as
    // evidence labels itself C2 and the controller has to agree.
    let new = NewCandidate {
        declared_class: "C2".into(),
        research_cycle_id: cycle_id,
        ..base
    };
    let (candidate, _) = registry::insert_candidate(db, &new).await.unwrap();

    let pair = evaluate_pair(&weaker(), &config, 7, PAIRS).unwrap();
    let outcome = pair.gate(&Gate::STANDARD).unwrap();
    let report = GateReport::build(&pair, &outcome, &candidate.artifact_digest, NOW).unwrap();
    let seal = report.sign(&evaluator).unwrap();
    let run = NewEvaluationRun {
        id: Uuid::new_v4(),
        candidate_id: candidate.id,
        baseline_digest: pair.baseline_digest.clone(),
        dataset_manifest_id: dataset,
        policy_digest: pair.policy_digest.clone(),
        metric_definition: "paired_credit_ms_v1".into(),
        seed: pair.seed as i64,
        case_count: pair.cases() as i32,
        results: json!({"wins": report.wins, "losses": report.losses}),
        resource: json!({"cpu_ms": 4_000, "cases": report.cases}),
    };
    let (run, _) = registry::insert_evaluation_run(db, &run).await.unwrap();
    let state = match report.claim {
        Claim::Improvement => "passed",
        Claim::Regression => "failed",
        _ => "inconclusive",
    };
    registry::finish_evaluation_run(
        db,
        run.id,
        state,
        &seal,
        &store,
        NOW,
        Some((report.ci_low, report.ci_high)),
    )
    .await
    .unwrap()
    .unwrap();

    let diff = OutputDiff {
        cases: report.cases,
        credit_changed: report.protected_output_changed,
        findings_changed: report.differing,
        digest_changed: report.differing,
    };
    let derived = derive_class(&config, &diff).unwrap();
    let classified =
        registry::classify_candidate(db, candidate.id, derived, CandidateState::Validated)
            .await
            .unwrap()
            .unwrap();
    let measured = Measured::of(&report, &classified);

    if let Some(cycle_id) = cycle_id {
        // What the cycle tested and rejected. A refuted claim is a row like any other, and the pack carries
        // it: a record of only the wins is the loop the addendum refuses to build (addendum 9).
        let claim = NewHypothesis {
            id: Uuid::new_v4(),
            claim: format!("gap_tolerance_{artifact}"),
            cycle_id: Some(cycle_id),
            status: "refuted".into(),
            sample_count: 40,
            ci_low: Some(-0.02),
            ci_high: Some(0.05),
            method: Some("rule_of_three".into()),
            evidence: json!({"pairs": PAIRS, "refuted_on": "held_out"}),
        };
        registry::record_hypothesis(db, &claim).await.unwrap();
    }

    if setup.counterexample {
        let case = NewCounterexample {
            id: Uuid::new_v4(),
            failure_digest: digest('c'),
            signature: "credit_undercount".into(),
            reproduction: json!({
                "seed": 7,
                "family": "arrival_order",
                "generator_version": "3.1.0",
                "control": "reference",
                "reduced_from": 12,
            }),
            minimized: true,
            split: "held_out".into(),
            cycle_id,
            expires_at_ms: NOW + DAY_MS,
        };
        assert!(
            registry::file_counterexample(db, &case)
                .await
                .unwrap()
                .is_some(),
            "the failure has to be on file for the pack to read it"
        );
    }

    if let Some(kind) = setup.approval {
        let body = Approval {
            artifact_digest: classified.artifact_digest.clone(),
            policy_digest: report.policy_digest.clone(),
            gate_report_digest: report.digest().unwrap(),
            evaluation_run_id: run.id,
            dataset_manifest_id: dataset,
            effect_class: classified.derived_class.clone().unwrap(),
            changes_credit: measured.changes_credit,
            changes_status: measured.changes_status,
            changes_policy: measured.changes_policy,
            approver_kind: kind.into(),
            approver_id: Some(approver(db).await),
            authorized_at_ms: NOW - 1_000,
            expires_at_ms: NOW + 600_000,
        };
        release::approve(db, &store, NOW, &Signed::sign(&body, &evaluator).unwrap())
            .await
            .unwrap();
    }

    Chain {
        store,
        artifact: digest(artifact),
        candidate: classified,
        cycle_id,
        dataset,
        run_id: run.id,
        report,
        measured,
        derived: derived.as_str().to_owned(),
    }
}

fn named<'a>(pack: &'a Pack, name: &str) -> &'a Check {
    pack.checks
        .iter()
        .find(|check| check.name == name)
        .unwrap_or_else(|| panic!("{} is not one of the pack's checks", name))
}

/// Which checks a pack is refusing, sorted so a test can name the whole set rather than one of them.
fn blocked(pack: &Pack) -> Vec<&str> {
    pack.blocking()
        .iter()
        .map(|check| check.name.as_str())
        .collect::<BTreeSet<&str>>()
        .into_iter()
        .collect()
}

/// The whole chain, end to end: every check passes, and each one passes for the reason the rows say.
#[sqlx::test(migrator = "MIGRATOR")]
async fn a_complete_chain_produces_a_ready_pack(db: PgPool) {
    let c = chain(&db, 'a', &Setup::whole()).await;
    let pack = evidence::build(&db, &c.store, &c.artifact, NOW)
        .await
        .unwrap();

    let names: Vec<&str> = pack
        .checks
        .iter()
        .map(|check| check.name.as_str())
        .collect();
    assert_eq!(
        names,
        [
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
        ],
        "the pack runs twelve checks, in this order"
    );
    assert!(
        pack.ready(),
        "blocking: {:?}",
        pack.blocking()
            .iter()
            .map(|check| (&check.name, &check.detail))
            .collect::<Vec<_>>()
    );
    assert!(pack.blocking().is_empty());
    assert_eq!(pack.caveats.as_slice(), CAVEATS);

    // The candidate, as its own rows describe it.
    assert_eq!(pack.candidate_id, c.candidate.id);
    assert_eq!(pack.artifact_digest, c.artifact);
    assert_eq!(pack.declared_class, "C2");
    assert_eq!(pack.derived_class.as_deref(), Some(c.derived.as_str()));
    assert_eq!(pack.state, CandidateState::Validated.as_str());
    assert_eq!(pack.blocked, None);
    assert_eq!(pack.generated_by, "rule_search");

    // One closed cycle, charged twice and inside what it was given, with the isolation it measured.
    assert_eq!(pack.cycles.len(), 1);
    assert_eq!(pack.cycles[0].id, c.cycle_id.unwrap());
    assert_eq!(pack.cycles[0].state, "completed");
    assert_eq!(pack.cycles[0].failure, None);
    assert_eq!(pack.cycles[0].spent_cpu_ms, 180_000);
    assert_eq!(pack.cycles[0].spent_cases, 200);
    assert!(pack.cycles[0].spent_cpu_ms <= pack.cycles[0].budget_cpu_ms);
    assert_eq!(
        pack.cycles[0].artifact_digest.as_deref(),
        Some(c.artifact.as_str())
    );
    let sandbox = pack.cycles[0].sandbox.as_ref().unwrap();
    assert_eq!(sandbox.allowed_cpus, 1);
    assert!(sandbox.network_blocked && sandbox.environment_hidden && sandbox.host_paths_hidden);
    assert!(sandbox.cpu_seconds <= sandbox.asked.cpu_seconds);

    assert_eq!(pack.counterexamples.len(), 1);
    assert!(pack.counterexamples[0].minimized);
    assert_eq!(pack.counterexamples[0].cycle_id, c.cycle_id);
    // The claim the cycle rejected, in the pack beside the ones it did not.
    assert_eq!(pack.hypotheses.len(), 1);
    assert_eq!(pack.hypotheses[0].status, "refuted");
    assert_eq!(pack.hypotheses[0].cycle_id, c.cycle_id);
    assert_eq!(pack.hypotheses[0].method.as_deref(), Some("rule_of_three"));
    assert_eq!(pack.hypotheses[0].sample_count, 40);

    // The gate report re-verified from its own signature, and the two keys the pack can name.
    assert_eq!(pack.gates.len(), 1);
    assert_eq!(pack.gates[0].run_id, c.run_id);
    assert!(pack.gates[0].verified, "{:?}", pack.gates[0].error);
    assert_eq!(pack.gates[0].claim.as_deref(), Some("improvement"));
    // The row froze its own case count and the sealed report agrees with it, which is what `finish` checked.
    assert_eq!(pack.gates[0].case_count, c.report.cases as i32);
    assert!(pack.gates[0].case_count >= 2, "a case and its control");
    assert_eq!(
        pack.gates[0].corpus_digest,
        Some(c.report.corpus_digest.clone())
    );
    assert_eq!(
        pack.gates[0].changes_status,
        Some(c.measured.changes_status)
    );
    assert_eq!(
        pack.gates[0].changes_credit,
        Some(c.measured.changes_credit)
    );
    assert_ne!(
        pack.gates[0].evaluator_key_id,
        pack.attestation.validator_key_id
    );

    assert_eq!(pack.attestation.dataset_manifest_id, Some(c.dataset));
    assert_eq!(pack.attestation.purpose.as_deref(), Some("release"));
    assert!(!pack.attestation.contaminated);
    assert_eq!(pack.cost.cycles, 1);
    assert_eq!(pack.cost.cpu_ms, 180_000);
    assert_eq!(pack.cost.by_band.len(), 1);
    assert!(pack.cost.cpu_ms < pack.cost.day_cpu_ceiling_ms);
    assert!(pack.pointer.is_none(), "nothing was promoted here");

    let approval = pack.approval.as_ref().unwrap();
    assert!(approval.verifies, "{:?}", approval.error);
    assert_eq!(approval.approver_kind, "human");
    assert!(approval.needs_human);
    assert_eq!(approval.gate_report_digest, c.report.digest().unwrap());

    // What a pack can never establish stays written into it, whoever forwards it.
    assert!(
        pack.caveats
            .iter()
            .any(|caveat| caveat.contains("not proof of improvement"))
    );
    assert!(
        pack.caveats
            .iter()
            .any(|caveat| caveat.contains("release authority"))
    );
    assert!(pack.digest().unwrap().starts_with("sha256:"));
    check_person_free("pack", &serde_json::to_value(&pack).unwrap()).unwrap();
}

/// The pack is meant to be filed and compared, so two reads of the same rows are one document.
#[sqlx::test(migrator = "MIGRATOR")]
async fn the_same_rows_build_the_same_pack(db: PgPool) {
    let c = chain(&db, 'b', &Setup::whole()).await;
    let first = evidence::build(&db, &c.store, &c.artifact, NOW)
        .await
        .unwrap();
    let second = evidence::build(&db, &c.store, &c.artifact, NOW)
        .await
        .unwrap();
    assert_eq!(first.digest().unwrap(), second.digest().unwrap());
    assert_eq!(first.to_json().unwrap(), second.to_json().unwrap());
    assert!(first.ready() && second.ready());

    // A later instant is a different document: every window is measured against the clock it was built at.
    let later = evidence::build(&db, &c.store, &c.artifact, NOW + 60_000)
        .await
        .unwrap();
    assert_ne!(first.digest().unwrap(), later.digest().unwrap());
    assert!(later.ready(), "{:?}", blocked(&later));
    assert_eq!(later.built_at_ms, NOW + 60_000);
}

/// A candidate the loop did not produce is not a research finding, whatever was measured after it.
#[sqlx::test(migrator = "MIGRATOR")]
async fn a_candidate_with_no_cycle_behind_it_is_named_as_engineering(db: PgPool) {
    let setup = Setup {
        validator: validator(),
        cycle: false,
        sandbox: false,
        counterexample: false,
        approval: None,
    };
    let c = chain(&db, 'c', &setup).await;
    let pack = evidence::build(&db, &c.store, &c.artifact, NOW)
        .await
        .unwrap();
    assert!(!pack.ready());
    assert!(pack.cycles.is_empty());
    assert!(pack.counterexamples.is_empty());
    assert!(pack.hypotheses.is_empty());
    assert!(pack.approval.is_none());

    let research = named(&pack, "research_ran");
    assert!(!research.passed);
    assert!(
        research.detail.contains("engineering patch"),
        "{}",
        research.detail
    );
    // A cycle that never ran means there is no measured run either, and nothing was filed to fix.
    assert!(!named(&pack, "sandbox_measured").passed);
    assert!(!named(&pack, "counterexample_filed").passed);
    // The measurement and the class still stand on their own rows, so those checks keep their pass.
    assert!(named(&pack, "gate_measured").passed);
    assert!(named(&pack, "class_derived").passed);
    assert!(named(&pack, "class_declared_matches").passed);
}

/// The only independence a pack can show is two keys. One key signing both sides is the thing itself.
#[sqlx::test(migrator = "MIGRATOR")]
async fn one_key_on_both_sides_is_not_independent_validation(db: PgPool) {
    let setup = Setup {
        validator: evaluator(),
        ..Setup::whole()
    };
    let c = chain(&db, 'd', &setup).await;
    let pack = evidence::build(&db, &c.store, &c.artifact, NOW)
        .await
        .unwrap();
    assert!(!pack.ready());
    assert_eq!(blocked(&pack), vec!["independent_validation"]);

    let check = named(&pack, "independent_validation");
    assert!(
        check.detail.contains("both signed by key"),
        "{}",
        check.detail
    );
    // Everything else holds: one key is the only problem with this chain, and the pack says so alone.
    assert_eq!(
        pack.gates[0].evaluator_key_id,
        pack.attestation.validator_key_id
    );
    assert!(named(&pack, "holdout_discipline").passed);
    assert!(named(&pack, "approval_current").passed);
}

/// A completed cycle that filed nothing about its isolation is a run nobody can bound, even though every
/// other row in the chain is in order.
#[sqlx::test(migrator = "MIGRATOR")]
async fn a_completed_cycle_without_a_sandbox_measurement_is_refused(db: PgPool) {
    let setup = Setup {
        sandbox: false,
        ..Setup::whole()
    };
    let c = chain(&db, 'e', &setup).await;
    let pack = evidence::build(&db, &c.store, &c.artifact, NOW)
        .await
        .unwrap();
    assert!(!pack.ready());
    assert_eq!(blocked(&pack), vec!["sandbox_measured"]);

    let check = named(&pack, "sandbox_measured");
    assert!(
        check.detail.contains("filed no sandbox measurement"),
        "{}",
        check.detail
    );
    // The row still reads as closed and charged: the refusal is about the proof, not the bookkeeping.
    assert_eq!(pack.cycles[0].state, "completed");
    assert!(pack.cycles[0].sandbox.is_none());
    assert!(named(&pack, "cycles_closed").passed);
    assert!(named(&pack, "spend_within_budget").passed);
}

/// A revoked key cannot carry an approval forward. The rows do not change; the pack reads the trust as it
/// stands now and says which checks that breaks.
#[sqlx::test(migrator = "MIGRATOR")]
async fn a_revoked_evaluator_key_is_not_carrying_the_approval_forward(db: PgPool) {
    let mut c = chain(&db, 'f', &Setup::whole()).await;
    let ready = evidence::build(&db, &c.store, &c.artifact, NOW)
        .await
        .unwrap();
    assert!(ready.ready());

    c.store.revoke(&evaluator().key_id(), NOW - 1_000).unwrap();
    let pack = evidence::build(&db, &c.store, &c.artifact, NOW)
        .await
        .unwrap();
    assert!(!pack.ready());

    // The measurement no longer verifies, so nothing downstream of it can stand: not the dataset it named,
    // not the second signature beside it, not the approval signed with the same key.
    assert_eq!(
        blocked(&pack),
        vec![
            "approval_current",
            "gate_measured",
            "holdout_discipline",
            "independent_validation",
        ]
    );
    assert!(
        named(&pack, "gate_measured")
            .detail
            .contains("fails to verify"),
        "{}",
        named(&pack, "gate_measured").detail
    );
    assert!(!pack.gates[0].verified);
    assert!(pack.gates[0].error.is_some());
    // The approval row is still there and the pack says so, with the reason it no longer stands, rather
    // than reporting that nobody ever filed one.
    let approval = pack.approval.as_ref().unwrap();
    assert!(!approval.verifies);
    assert!(
        approval
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("was revoked at"),
        "{:?}",
        approval.error
    );
    assert!(
        named(&pack, "approval_current")
            .detail
            .contains("does not stand now"),
        "{}",
        named(&pack, "approval_current").detail
    );
    // With no verified gate there is no dataset the pack can vouch for either, and it says that instead of
    // inventing one from the run row.
    assert_eq!(pack.attestation.dataset_manifest_id, None);
    assert!(
        named(&pack, "holdout_discipline")
            .detail
            .contains("not vouched for"),
        "{}",
        named(&pack, "holdout_discipline").detail
    );
    // What the candidate's own rows still establish is unaffected.
    assert!(named(&pack, "class_derived").passed);
    assert!(named(&pack, "research_ran").passed);
    assert!(named(&pack, "counterexample_filed").passed);
}

/// A pack is handed to a stranger, so participant detail in it is a breach rather than a finding. The
/// writer's constraint is the first gate; this is the second, and it refuses instead of reporting.
#[sqlx::test(migrator = "MIGRATOR")]
async fn participant_detail_in_a_pack_refuses_the_whole_document(db: PgPool) {
    let c = chain(&db, 'g', &Setup::whole()).await;
    // The database normally refuses this row. Dropped here, so the pack has to be the thing that stops it.
    sqlx::query("ALTER TABLE counterexamples DROP CONSTRAINT counterexamples_reproduction_check")
        .execute(&db)
        .await
        .unwrap();
    let leak = NewCounterexample {
        id: Uuid::new_v4(),
        failure_digest: digest('x'),
        signature: "unresolved".into(),
        reproduction: json!({
            "seed": 7,
            "family": "arrival_order",
            "generator_version": "3.1.0",
            "handle": "someone.who.did.not.consent",
        }),
        minimized: false,
        split: "development".into(),
        cycle_id: c.cycle_id,
        expires_at_ms: NOW + DAY_MS,
    };
    registry::file_counterexample(&db, &leak)
        .await
        .unwrap()
        .unwrap();

    let err = evidence::build(&db, &c.store, &c.artifact, NOW)
        .await
        .unwrap_err();
    let message = format!("{err:#}");
    assert!(message.contains("cannot be published"), "{message}");
    assert!(message.contains("handle"), "{message}");
    assert!(message.contains("evidence pack"), "{message}");
    // No pack came back at all: a reader cannot be handed the clean checks and told the rest was dropped.
    assert!(
        evidence::build(&db, &c.store, &c.artifact, NOW)
            .await
            .is_err()
    );
}

/// A pack for an artifact nobody registered is a refusal with a name in it, not an empty document.
#[sqlx::test(migrator = "MIGRATOR")]
async fn an_unknown_artifact_builds_nothing(db: PgPool) {
    let c = chain(&db, 'h', &Setup::whole()).await;
    let err = evidence::build(&db, &c.store, &digest('q'), NOW)
        .await
        .unwrap_err();
    let message = format!("{err:#}");
    assert!(message.contains("no candidate is registered"), "{message}");
    assert!(message.contains(&digest('q')), "{message}");
}
