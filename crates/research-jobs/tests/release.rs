// SPDX-License-Identifier: AGPL-3.0-only

//! Item 6, the release controller, against a real Postgres: no promotion without an approval whose
//! signature still verifies, no preauthorization for a change the measurement calls material, no promotion
//! of a candidate the evidence says is worse, and a pointer that only moves under a compare-and-swap a stale
//! writer cannot pass.
//!
//! Every input here is synthetic: the corpus is the seeded and edge-case fixtures from `crates/research`, the
//! approver is a row this test inserts, and the signing key is a fixed seed. These tests are evidence for the
//! refusals they name (I31-I34, M66, M69, M70). They are no evidence that a real release authority exists,
//! because none is being used: nothing here was decided by a human who reviewed anything.

use serde_json::{Value, json};
use sqlx::PgPool;
use std::collections::BTreeMap;
use tandem_manifest::{Domain, Signed, SigningKey, TrustStore};
use tandem_research::MIGRATOR;
use tandem_research::candidate::{Capability, Config, EffectClass, OutputDiff, derive_class};
use tandem_research::evaluation::{Claim, Gate, GateReport, evaluate_pair};
use tandem_research::holdout::{
    Dimension, Draft, Member, Provenance, Purpose, SourceKind, register,
};
use tandem_research::registry::{
    self, Candidate, CandidateState, NewApproval, NewCandidate, NewCycle, NewEvaluationRun,
    ReleaseApproval, ReleaseHistoryEntry, ReleasePointer,
};
use tandem_research_jobs::release::{
    self, Approval, CycleFence, Measured, Promoted, Promotion, Rollback, RolledBack,
};
use uuid::Uuid;

const NOW: i64 = 1_795_908_000_000;
const DAY_MS: i64 = 86_400_000;
/// Big enough to clear every gate floor.
const PAIRS: u32 = 50;
/// Small enough to fall under the predeclared case floor.
const THIN: u32 = 4;

fn digest(c: char) -> String {
    format!("sha256:{:064x}", c as u32)
}

fn namespaced(kind: u8, slot: usize) -> String {
    format!("sha256:{kind:02x}{slot:062x}")
}

fn key() -> SigningKey {
    SigningKey::from_bytes(&[11u8; 32])
}

fn signed(key: &SigningKey, body: &Approval) -> Signed {
    Signed::sign(body, key).unwrap()
}

/// The reference rule, which is what a candidate is measured against here.
fn candidate_config(artifact: char) -> Config {
    let mut config = Config::baseline();
    // A second candidate needs a second config digest, so the runtime budget carries the difference. The
    // rules, and therefore what the pair measures, are untouched.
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

/// A rule that fires on a single record sharing an identity: right about real conflicts, wrong about
/// everything else, so paired against the reference it over-flags and the claim comes out a regression.
fn over_flagging(artifact: char) -> Config {
    let mut config = candidate_config(artifact);
    config.rules[0].minimum = 1;
    config
}

/// A release-purpose dataset, registered the way the validator tool would: a signed manifest over synthetic
/// members, held out on participants, with its single use still unspent.
async fn dataset(db: &PgPool, name: &str) -> Uuid {
    let id = Uuid::new_v4();
    // The members shift with the name. A test that builds two fixtures registers two datasets, and the
    // holdout registry refuses a second manifest over the exact same membership, so identical members
    // would fail for a reason that has nothing to do with what the test is about.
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
    register(db, &draft, &key()).await.unwrap();
    id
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

/// What one test needs: a registered candidate, an evaluation row closed with a signed gate report, and a
/// trust store that knows the key that signed both.
struct Fixture {
    store: TrustStore,
    signing: SigningKey,
    approver: Uuid,
    dataset: Uuid,
    candidate: Candidate,
    run_id: Uuid,
    report: GateReport,
    measured: Measured,
    derived: EffectClass,
}

/// Register a candidate, pair it against `baseline`, and close its evaluation row with the signed report.
/// `state` overrides the verdict the report would otherwise carry, for the tests that need a run whose row
/// disagrees with its evidence.
async fn build(
    db: &PgPool,
    artifact: char,
    pairs: u32,
    extras: &[Capability],
    baseline: &Config,
    override_state: Option<&str>,
) -> Fixture {
    let mut config = candidate_config(artifact);
    for extra in extras {
        if !config.capabilities.contains(extra) {
            config.capabilities.push(*extra);
        }
    }
    build_rule(db, artifact, &config, baseline, pairs, override_state).await
}

/// The same fixture with the candidate rule spelled out rather than derived from the artifact letter, for
/// the tests that need a candidate the reference is not.
async fn build_rule(
    db: &PgPool,
    artifact: char,
    candidate: &Config,
    baseline: &Config,
    pairs: u32,
    override_state: Option<&str>,
) -> Fixture {
    let signing = key();
    let mut store = TrustStore::empty();
    store
        .add(&signing.verifying_key(), "release", NOW - 1_000, None)
        .unwrap();
    let dataset = dataset(db, &format!("holdout-{artifact}")).await;
    let config = candidate.clone();
    let new =
        NewCandidate::from_rules(&config, &digest(artifact), "hand_written", "strict").unwrap();
    let (candidate, _) = registry::insert_candidate(db, &new).await.unwrap();
    assert_eq!(
        candidate.declared_class, "C0",
        "a read-only rule labels itself C0"
    );
    let pair = evaluate_pair(baseline, &config, 7, pairs).unwrap();
    let outcome = pair.gate(&Gate::STANDARD).unwrap();
    let report = GateReport::build(&pair, &outcome, &candidate.artifact_digest, NOW).unwrap();
    let seal = report.sign(&signing).unwrap();
    let run = NewEvaluationRun {
        id: Uuid::new_v4(),
        candidate_id: candidate.id,
        baseline_digest: pair.baseline_digest.clone(),
        dataset_manifest_id: dataset,
        policy_digest: pair.policy_digest.clone(),
        metric_definition: "paired_credit_ms_v1".into(),
        seed: pair.seed as i64,
        case_count: pair.cases() as i32,
        results: json!({ "wins": report.wins, "losses": report.losses }),
        resource: json!({ "cpu_ms": 4_000, "cases": report.cases }),
    };
    let (run, _) = registry::insert_evaluation_run(db, &run).await.unwrap();
    let state = override_state.unwrap_or(match report.claim {
        Claim::Improvement => "passed",
        Claim::Regression => "failed",
        _ => "inconclusive",
    });
    let closed = registry::finish_evaluation_run(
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
    assert_eq!(closed.state, state);
    // Anything the pair measured as different is a finding difference, which is what makes the class C2
    // rather than the C0 the config labelled itself.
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
    Fixture {
        store,
        signing,
        approver: approver(db).await,
        dataset,
        candidate: classified,
        run_id: run.id,
        report,
        measured,
        derived,
    }
}

/// The reference rule measured over a weaker baseline, on enough pairs to clear every floor: an honest
/// improvement whose gate report says `passed`.
async fn honest(db: &PgPool) -> Fixture {
    build(db, 'a', PAIRS, &[], &weaker(), None).await
}

/// The same rule measured against itself: nothing moved, so the class is C1 and no flag is set.
async fn identical(db: &PgPool) -> Fixture {
    let config = candidate_config('g');
    build(db, 'g', PAIRS, &[], &config, None).await
}

fn body(f: &Fixture, kind: &str, approver: Option<Uuid>) -> Approval {
    Approval {
        artifact_digest: f.candidate.artifact_digest.clone(),
        policy_digest: f.report.policy_digest.clone(),
        gate_report_digest: f.report.digest().unwrap(),
        evaluation_run_id: f.run_id,
        dataset_manifest_id: f.dataset,
        effect_class: f.candidate.derived_class.clone().unwrap(),
        changes_credit: f.measured.changes_credit,
        changes_status: f.measured.changes_status,
        changes_policy: f.measured.changes_policy,
        approver_kind: kind.into(),
        approver_id: approver,
        authorized_at_ms: NOW - 1_000,
        expires_at_ms: NOW + 600_000,
    }
}

/// Sign a body the way a release authority would, file it, and hand back the row.
async fn filed(db: &PgPool, f: &Fixture, kind: &str, approver: Option<Uuid>) -> ReleaseApproval {
    release::approve(
        db,
        &f.store,
        NOW,
        &signed(&f.signing, &body(f, kind, approver)),
    )
    .await
    .unwrap()
    .0
}

fn want(approval: Uuid, candidate: Uuid, revision: i64) -> Promotion {
    Promotion {
        candidate_id: candidate,
        approval_id: approval,
        expected_revision: revision,
        estimator_version: "3.4.0".into(),
        reason_code: "gate_passed".into(),
        effective_epoch_ms: NOW,
        cycle: None,
    }
}

async fn pointer(db: &PgPool) -> Option<ReleasePointer> {
    registry::current_pointer(db).await.unwrap()
}

async fn history(db: &PgPool) -> Vec<ReleaseHistoryEntry> {
    registry::recent_history(db, 50).await.unwrap()
}

/// The promoted artifact, read back through the controller's own surface.
async fn live(db: &PgPool) -> Option<String> {
    pointer(db).await.map(|p| p.artifact_digest)
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn nothing_promotes_without_an_approval_row(db: PgPool) {
    let f = honest(&db).await;
    let err = release::promote(&db, &f.store, NOW, &want(Uuid::new_v4(), f.candidate.id, 0))
        .await
        .unwrap_err();
    assert!(format!("{err}").contains("no approval"), "{err}");
    assert_eq!(
        live(&db).await,
        None,
        "a refusal must not leave a pointer behind"
    );
    // An approval that exists but covers something else is a different refusal: the controller will not take
    // a candidate id on faith.
    let approval = filed(&db, &f, "human", Some(f.approver)).await;
    let err = release::promote(&db, &f.store, NOW, &want(approval.id, Uuid::new_v4(), 0))
        .await
        .unwrap_err();
    assert!(format!("{err}").contains("its approval covers"), "{err}");
    assert_eq!(live(&db).await, None);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_approval_that_understates_what_the_change_does_is_refused(db: PgPool) {
    let f = honest(&db).await;
    assert!(
        f.measured.changes_status,
        "the fixture has to move findings for this to mean anything"
    );
    assert!(!f.measured.changes_credit);
    // The applicant claims nothing moved. The row is storable: the database check is an implication, and
    // all-false with a preauthorization satisfies it. The controller compares the flags against the signed
    // report and refuses, which is what stops I31 being dodged by declaring less than you changed.
    let shy = Approval {
        changes_status: false,
        ..body(&f, "preauthorized_c0", None)
    };
    let err = release::approve(&db, &f.store, NOW, &signed(&f.signing, &shy))
        .await
        .unwrap_err();
    let message = format!("{err}");
    assert!(message.contains("the measurement says"), "{message}");
    assert!(message.contains("status true"), "{message}");
    // The other direction too: overstating the change is also not the measurement.
    let bold = Approval {
        changes_credit: !f.measured.changes_credit,
        ..body(&f, "human", Some(f.approver))
    };
    let err = release::approve(&db, &f.store, NOW, &signed(&f.signing, &bold))
        .await
        .unwrap_err();
    assert!(format!("{err}").contains("the measurement says"), "{err}");
    assert_eq!(live(&db).await, None);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_self_labelled_c0_change_still_needs_a_named_human(db: PgPool) {
    let f = honest(&db).await;
    // The premise, visible in the rows the registry holds: the candidate labelled itself C0 and the
    // controller derived C2 from what the pair measured.
    assert_eq!(f.candidate.declared_class, "C0");
    assert_eq!(f.candidate.derived_class.as_deref(), Some("C2"));
    assert_eq!(f.derived, EffectClass::C2);
    // A preauthorization over the same evidence is refused before any row is written.
    let err = release::approve(
        &db,
        &f.store,
        NOW,
        &signed(&f.signing, &body(&f, "preauthorized_c0", None)),
    )
    .await
    .unwrap_err();
    assert!(format!("{err}").contains("named human"), "{err}");
    assert_eq!(live(&db).await, None);
    assert!(
        registry::recent_history(&db, 10).await.unwrap().is_empty(),
        "a refused approval leaves no trace in the pointer history"
    );
    // A named human promotes it.
    let approval = filed(&db, &f, "human", Some(f.approver)).await;
    assert_eq!(approval.approver_id, Some(f.approver));
    let out = release::promote(&db, &f.store, NOW, &want(approval.id, f.candidate.id, 0))
        .await
        .unwrap();
    let Promoted::Moved(moved) = out else {
        panic!("a human-approved promotion should move the pointer, got {out:?}");
    };
    assert_eq!(moved.revision, 1);
    assert_eq!(moved.artifact_digest, f.candidate.artifact_digest);
    assert_eq!(
        moved.previous_artifact_digest, None,
        "nothing was live before the first promotion"
    );
    assert_eq!(live(&db).await, Some(f.candidate.artifact_digest.clone()));
    let state = registry::read_candidate(&db, f.candidate.id)
        .await
        .unwrap()
        .unwrap()
        .state;
    assert_eq!(state, "promoted");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_candidate_that_reaches_beyond_reading_is_not_preauthorizable(db: PgPool) {
    // Same measurement, one extra capability. What the candidate is allowed to reach makes it a policy
    // change, whatever the paired numbers say (I31, M69).
    let f = build(
        &db,
        'c',
        PAIRS,
        &[Capability::WriteShadowOutput],
        &weaker(),
        None,
    )
    .await;
    assert!(
        f.measured.changes_policy,
        "the capability has to read as a policy change"
    );
    let err = release::approve(
        &db,
        &f.store,
        NOW,
        &signed(&f.signing, &body(&f, "preauthorized_c0", None)),
    )
    .await
    .unwrap_err();
    assert!(format!("{err}").contains("named human"), "{err}");
    let approval = filed(&db, &f, "human", Some(f.approver)).await;
    let out = release::promote(&db, &f.store, NOW, &want(approval.id, f.candidate.id, 0))
        .await
        .unwrap();
    assert!(matches!(out, Promoted::Moved(_)), "{out:?}");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_preauthorization_cannot_borrow_a_lower_class(db: PgPool) {
    // Nothing moved on the paired corpus, so every flag is false and a preauthorization is allowed by the
    // row's own rules. The class is still C1, and that is where the borrow fails: a preauthorization covers
    // a C0 the controller derived, not a C0 the applicant would like.
    let f = identical(&db).await;
    assert_eq!(
        f.candidate.derived_class.as_deref(),
        Some("C1"),
        "an inert rule is measured inert"
    );
    assert!(!f.measured.needs_human());
    let row = release::approve(
        &db,
        &f.store,
        NOW,
        &signed(&f.signing, &body(&f, "preauthorized_c0", None)),
    )
    .await;
    let err = row.unwrap_err();
    assert!(format!("{err}").contains("derived as C0"), "{err}");
    // And the self-label does not work from the other side either: an approval that calls a C1 candidate C0
    // is refused because the registry says otherwise.
    let borrowed = Approval {
        effect_class: "C0".into(),
        ..body(&f, "preauthorized_c0", None)
    };
    let err = release::approve(&db, &f.store, NOW, &signed(&f.signing, &borrowed))
        .await
        .unwrap_err();
    let message = format!("{err}");
    assert!(message.contains("derived"), "{message}");
    assert_eq!(live(&db).await, None);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_regressive_candidate_is_refused(db: PgPool) {
    // The evaluation row knows what the report says, so an approval cannot even be filed for a candidate
    // the pair measured as worse.
    let f = build_rule(
        &db,
        'd',
        &over_flagging('d'),
        &candidate_config('d'),
        PAIRS,
        None,
    )
    .await;
    // Paired against the reference, the extra flags are losses.
    assert_eq!(
        f.report.claim,
        Claim::Regression,
        "the fixture has to measure a regression"
    );
    let err = release::approve(
        &db,
        &f.store,
        NOW,
        &signed(&f.signing, &body(&f, "human", Some(f.approver))),
    )
    .await
    .unwrap_err();
    assert!(format!("{err}").contains("closed as failed"), "{err}");

    // The lie that has to be refused anyway: a row whose state says passed while the signed report under it
    // says Regression. The writer will not produce that (see the assertion above), so it is set directly,
    // which is exactly why the controller reads the verdict out of the report rather than the state column.
    let f = build_rule(
        &db,
        'h',
        &over_flagging('h'),
        &candidate_config('h'),
        PAIRS,
        None,
    )
    .await;
    sqlx::query("UPDATE evaluation_runs SET state = 'passed' WHERE id = $1")
        .bind(f.run_id)
        .execute(&db)
        .await
        .unwrap();
    let approval = filed(&db, &f, "human", Some(f.approver)).await;
    let err = release::promote(&db, &f.store, NOW, &want(approval.id, f.candidate.id, 0))
        .await
        .unwrap_err();
    assert!(
        format!("{err}").contains("worse than the baseline"),
        "{err}"
    );
    assert_eq!(live(&db).await, None);
    assert!(history(&db).await.is_empty());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_inconclusive_gate_cannot_carry_a_promotion(db: PgPool) {
    // Four pairs: under the predeclared floor, so the gate blocks and the claim is Inconclusive. The report
    // is honestly signed, the row is honestly closed, and an approval can even be filed for it. What it
    // cannot do is move a pointer.
    let f = build(&db, 'e', THIN, &[], &weaker(), None).await;
    assert_eq!(
        f.report.claim,
        Claim::Inconclusive,
        "the fixture has to be too thin to claim anything"
    );
    assert!(!f.report.automatic);
    let approval = filed(&db, &f, "human", Some(f.approver)).await;
    let err = release::promote(&db, &f.store, NOW, &want(approval.id, f.candidate.id, 0))
        .await
        .unwrap_err();
    assert!(format!("{err}").contains("inconclusive"), "{err}");
    assert_eq!(live(&db).await, None);
    assert!(history(&db).await.is_empty());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_revoked_key_stops_carrying_an_old_approval(db: PgPool) {
    let mut f = honest(&db).await;
    let approval = filed(&db, &f, "human", Some(f.approver)).await;
    let after = NOW + 60_000;
    f.store.revoke(&f.signing.key_id(), after).unwrap();
    let err = release::promote(&db, &f.store, after, &want(approval.id, f.candidate.id, 0))
        .await
        .unwrap_err();
    let message = format!("{err}");
    assert!(
        message.contains("revoked") || message.contains("signature"),
        "{message}"
    );
    assert_eq!(
        live(&db).await,
        None,
        "a revoked key must not move the pointer"
    );
    // The same approval, checked before the revocation instant, still verifies: retiring a key is not the
    // same as reacting to a leak, and history reads as it was decided.
    let evidence = release::verify(&db, &f.store, NOW, &approval)
        .await
        .unwrap();
    assert_eq!(evidence.candidate.id, f.candidate.id);
    assert_eq!(
        evidence.report.digest().unwrap(),
        approval.gate_report_digest
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_expired_approval_cannot_promote(db: PgPool) {
    let f = honest(&db).await;
    let short = Approval {
        expires_at_ms: NOW + 1_000,
        ..body(&f, "human", Some(f.approver))
    };
    let approval = release::approve(&db, &f.store, NOW, &signed(&f.signing, &short))
        .await
        .unwrap()
        .0;
    let err = release::promote(
        &db,
        &f.store,
        NOW + 5_000,
        &want(approval.id, f.candidate.id, 0),
    )
    .await
    .unwrap_err();
    assert!(format!("{err}").contains("expired"), "{err}");
    assert_eq!(live(&db).await, None);
    // Filing one after its own window is refused too, so an expired authority cannot be recorded at all.
    let err = release::approve(&db, &f.store, NOW + 5_000, &signed(&f.signing, &short))
        .await
        .unwrap_err();
    assert!(format!("{err}").contains("window"), "{err}");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_approval_row_matches_the_bytes_it_was_signed_over(db: PgPool) {
    // A row whose columns name this candidate, signed over a body naming a different artifact. The database
    // stores either: its check is on the envelope's shape, not its meaning. The controller compares the two,
    // which is what stops an approval being filed under somebody else's evidence.
    let f = honest(&db).await;
    let body = Approval {
        artifact_digest: digest('f'),
        ..body(&f, "human", Some(f.approver))
    };
    let seal = signed(&f.signing, &body);
    let row = registry::insert_approval(
        &db,
        &NewApproval {
            id: Uuid::new_v4(),
            artifact_digest: f.candidate.artifact_digest.clone(),
            policy_digest: f.report.policy_digest.clone(),
            gate_report_digest: f.report.digest().unwrap(),
            evaluation_run_id: Some(f.run_id),
            dataset_manifest_id: Some(f.dataset),
            effect_class: f.candidate.derived_class.clone().unwrap(),
            changes_credit: f.measured.changes_credit,
            changes_status: f.measured.changes_status,
            changes_policy: f.measured.changes_policy,
            approver_kind: "human".into(),
            approver_id: Some(f.approver),
            authorized_at_ms: NOW - 1_000,
            expires_at_ms: NOW + 600_000,
            signature: registry::envelope(&seal).unwrap(),
        },
    )
    .await
    .unwrap()
    .0;
    let err = release::verify(&db, &f.store, NOW, &row).await.unwrap_err();
    assert!(
        format!("{err}").contains("does not match the bytes"),
        "{err}"
    );
    assert_eq!(live(&db).await, None);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_duplicate_promotion_writes_nothing(db: PgPool) {
    let f = honest(&db).await;
    let approval = filed(&db, &f, "human", Some(f.approver)).await;
    // Re-approving the same evidence is one row (I33).
    let (again, created) = release::approve(
        &db,
        &f.store,
        NOW,
        &signed(&f.signing, &body(&f, "human", Some(f.approver))),
    )
    .await
    .unwrap();
    assert!(
        !created,
        "the same artifact, policy and gate report is one approval"
    );
    assert_eq!(again.id, approval.id);
    let first = release::promote(&db, &f.store, NOW, &want(approval.id, f.candidate.id, 0))
        .await
        .unwrap();
    let Promoted::Moved(moved) = first else {
        panic!("expected a move, got {first:?}");
    };
    // The same request again, carrying the revision it expected before it won, is already done.
    let out = release::promote(&db, &f.store, NOW, &want(approval.id, f.candidate.id, 0))
        .await
        .unwrap();
    let Promoted::Already(current) = out else {
        panic!("a replay of a promotion already in place should change nothing, got {out:?}");
    };
    assert_eq!(current.revision, moved.revision);
    assert_eq!(current.artifact_digest, moved.artifact_digest);
    let rows = history(&db).await;
    assert_eq!(rows.len(), 1, "a replay must not add a second history row");
    assert_eq!(rows[0].action, "promote");
    assert_eq!(pointer(&db).await.unwrap().revision, 1);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_stale_expectation_loses_the_race(db: PgPool) {
    let f = honest(&db).await;
    let approval = filed(&db, &f, "human", Some(f.approver)).await;
    // An expectation of revision 7 against an empty registry has nothing to compare against.
    let out = release::promote(&db, &f.store, NOW, &want(approval.id, f.candidate.id, 7))
        .await
        .unwrap();
    let Promoted::Lost(current) = out else {
        panic!("a stale expectation against no pointer should lose, got {out:?}");
    };
    assert!(current.is_none(), "nothing was promoted yet");
    assert_eq!(live(&db).await, None);
    assert!(history(&db).await.is_empty());
    // After a real promotion, a stale expectation still cannot move it.
    release::promote(&db, &f.store, NOW, &want(approval.id, f.candidate.id, 0))
        .await
        .unwrap();
    let other = build(&db, 'b', PAIRS, &[], &weaker(), None).await;
    let second = filed(&db, &other, "human", Some(other.approver)).await;
    let out = release::promote(&db, &f.store, NOW, &want(second.id, other.candidate.id, 0))
        .await
        .unwrap();
    let Promoted::Lost(current) = out else {
        panic!("a stale revision must lose, got {out:?}");
    };
    assert_eq!(current.map(|p| p.revision), Some(1));
    assert_eq!(live(&db).await, Some(f.candidate.artifact_digest.clone()));
}

/// Give a cycle a running lease at the given fence, and return its id.
async fn leased(db: &PgPool, f: &Fixture, fence: i64) -> Uuid {
    let cycle = NewCycle {
        id: Uuid::new_v4(),
        parent_id: None,
        objective: "integrity".into(),
        band: "integrity".into(),
        seed: 7,
        selection: json!({ "families": ["quiet_reading"], "dataset": f.dataset }),
        baseline_digest: f.report.baseline_digest.clone(),
        policy_digest: f.report.policy_digest.clone(),
        engine_version: f.report.engine_version.clone(),
        schema_version: 1,
        budget_cpu_ms: 60_000,
        budget_cases: 200,
    };
    let (cycle, _) = registry::enqueue_cycle(db, &cycle).await.unwrap();
    sqlx::query(
        "UPDATE research_cycles SET state = 'running', fence = $2,
                lease_until = clock_timestamp() + interval '30 seconds'
         WHERE id = $1",
    )
    .bind(cycle.id)
    .bind(fence)
    .execute(db)
    .await
    .unwrap();
    cycle.id
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_live_lease_authorizes_the_commit(db: PgPool) {
    let f = honest(&db).await;
    let approval = filed(&db, &f, "human", Some(f.approver)).await;
    let id = leased(&db, &f, 3).await;
    let request = Promotion {
        cycle: Some(CycleFence { id, fence: 3 }),
        ..want(approval.id, f.candidate.id, 0)
    };
    let out = release::promote(&db, &f.store, NOW, &request)
        .await
        .unwrap();
    assert!(matches!(out, Promoted::Moved(_)), "{out:?}");
    assert_eq!(live(&db).await, Some(f.candidate.artifact_digest.clone()));
    let spent = registry::read_cycle(&db, id).await.unwrap().unwrap();
    assert_eq!(
        spent.fence, 3,
        "the fence is the token, not a counter the controller bumps"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_expired_lease_or_stale_fence_refuses_the_commit(db: PgPool) {
    let f = honest(&db).await;
    let approval = filed(&db, &f, "human", Some(f.approver)).await;
    let id = leased(&db, &f, 3).await;
    let request = Promotion {
        cycle: Some(CycleFence { id, fence: 3 }),
        ..want(approval.id, f.candidate.id, 0)
    };

    // A worker whose lease ran out is a worker nobody handed this cycle to.
    sqlx::query("UPDATE research_cycles SET lease_until = clock_timestamp() - interval '1 second' WHERE id = $1")
        .bind(id)
        .execute(&db)
        .await
        .unwrap();
    let err = release::promote(&db, &f.store, NOW, &request)
        .await
        .unwrap_err();
    assert!(format!("{err}").contains("lease is not held"), "{err}");
    assert_eq!(
        live(&db).await,
        None,
        "a refused commit must leave nothing behind (I32, M66)"
    );

    // The lease is back, but the cycle was handed to somebody else since: the fence moved.
    sqlx::query(
        "UPDATE research_cycles SET lease_until = clock_timestamp() + interval '30 seconds', fence = 4 WHERE id = $1",
    )
    .bind(id)
    .execute(&db)
    .await
    .unwrap();
    let err = release::promote(&db, &f.store, NOW, &request)
        .await
        .unwrap_err();
    assert!(format!("{err}").contains("lease is not held"), "{err}");
    assert!(history(&db).await.is_empty());

    // A cancelled cycle does not get to release anything either, even with its lease intact.
    sqlx::query("UPDATE research_cycles SET cancelled = true, cancellation_reason = 'operator' WHERE id = $1")
        .bind(id)
        .execute(&db)
        .await
        .unwrap();
    let current = Promotion {
        cycle: Some(CycleFence { id, fence: 4 }),
        ..request.clone()
    };
    let err = release::promote(&db, &f.store, NOW, &current)
        .await
        .unwrap_err();
    assert!(format!("{err}").contains("lease is not held"), "{err}");
    assert_eq!(live(&db).await, None);
    assert!(history(&db).await.is_empty());
    // A cycle that is merely paused for the scheduler is not running, so it authorizes nothing either.
    sqlx::query("UPDATE research_cycles SET cancelled = false, cancellation_reason = NULL, state = 'paused' WHERE id = $1")
        .bind(id)
        .execute(&db)
        .await
        .unwrap();
    let err = release::promote(&db, &f.store, NOW, &current)
        .await
        .unwrap_err();
    assert!(format!("{err}").contains("lease is not held"), "{err}");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_rollback_moves_the_pointer_and_leaves_pins_and_history_alone(db: PgPool) {
    let first = honest(&db).await;
    let a = filed(&db, &first, "human", Some(first.approver)).await;
    release::promote(&db, &first.store, NOW, &want(a.id, first.candidate.id, 0))
        .await
        .unwrap();
    let second = build(&db, 'b', PAIRS, &[], &weaker(), None).await;
    let b = filed(&db, &second, "human", Some(second.approver)).await;
    let out = release::promote(
        &db,
        &first.store,
        NOW + 1,
        &want(b.id, second.candidate.id, 1),
    )
    .await
    .unwrap();
    assert!(matches!(out, Promoted::Moved(_)), "{out:?}");
    assert_eq!(
        live(&db).await,
        Some(second.candidate.artifact_digest.clone())
    );

    // Pinned output, written by the ordinary measurement path, under the old pointer.
    let pins = seed_pins(&db, &first).await;
    let before = history(&db).await;
    assert_eq!(before.len(), 2);
    // The retired predecessor is recorded, not deleted, so the pointer history is the whole story.
    assert_eq!(
        registry::read_candidate(&db, first.candidate.id)
            .await
            .unwrap()
            .unwrap()
            .state,
        "retired"
    );

    let out = release::rollback(
        &db,
        &Rollback {
            expected_revision: 2,
            reason_code: "slo_regression".into(),
            effective_epoch_ms: NOW + 2,
            approval_id: None,
        },
    )
    .await
    .unwrap();
    let RolledBack::Moved(pointer) = out else {
        panic!("a rollback with the current revision should move the pointer, got {out:?}");
    };
    assert_eq!(pointer.revision, 3);
    assert_eq!(pointer.artifact_digest, first.candidate.artifact_digest);
    assert_eq!(
        pointer.previous_artifact_digest.as_deref(),
        Some(second.candidate.artifact_digest.as_str())
    );
    assert_eq!(
        pointer.approval_id,
        Some(a.id),
        "the rollback restores under the approval that covered the artifact it restores (I34)"
    );

    // History grew by exactly one row, and every row that was there is unchanged and in place.
    let after = history(&db).await;
    assert_eq!(after.len(), 3);
    for (was, now) in before.iter().zip(after.iter().skip(1)) {
        assert_eq!(was.seq, now.seq, "history was reordered");
        assert_eq!(was.action, now.action, "a recorded move was rewritten");
        assert_eq!(
            was.to_artifact_digest, now.to_artifact_digest,
            "a recorded move was rewritten"
        );
    }
    let rolled = &after[0];
    assert_eq!(rolled.action, "rollback");
    assert_eq!(rolled.reason_code, "slo_regression");
    assert_eq!(rolled.pointer_revision, 3);
    assert!(
        rolled.pinned_references_kept,
        "the history row says the pins were kept (M70)"
    );
    assert_eq!(
        rolled.from_artifact_digest.as_deref(),
        Some(second.candidate.artifact_digest.as_str())
    );
    assert_eq!(rolled.to_artifact_digest, first.candidate.artifact_digest);

    // The pinned rows themselves: same count, same contents, byte for byte (I34, M70).
    assert_eq!(
        snapshot(&db).await,
        pins,
        "a rollback must not touch pinned output"
    );
    assert_eq!(
        registry::read_candidate(&db, first.candidate.id)
            .await
            .unwrap()
            .unwrap()
            .state,
        "promoted"
    );
    assert_eq!(
        registry::read_candidate(&db, second.candidate.id)
            .await
            .unwrap()
            .unwrap()
            .state,
        "retired"
    );

    // A replay of the same rollback is a no-op, and it says so (I33).
    let out = release::rollback(
        &db,
        &Rollback {
            expected_revision: 2,
            reason_code: "slo_regression".into(),
            effective_epoch_ms: NOW + 3,
            approval_id: None,
        },
    )
    .await
    .unwrap();
    let RolledBack::Already(current) = out else {
        panic!("a replayed rollback is already done, got {out:?}");
    };
    assert_eq!(current.revision, 3);
    assert_eq!(history(&db).await.len(), 3, "the replay wrote nothing");
    assert_eq!(snapshot(&db).await, pins);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_rollback_needs_something_behind_the_pointer(db: PgPool) {
    let f = honest(&db).await;
    let a = filed(&db, &f, "human", Some(f.approver)).await;
    // With nothing promoted yet there is no pointer to move, and the refusal writes no history.
    let err = release::rollback(
        &db,
        &Rollback {
            expected_revision: 0,
            reason_code: "operator_decision".into(),
            effective_epoch_ms: NOW,
            approval_id: None,
        },
    )
    .await
    .unwrap_err();
    assert!(
        format!("{err}").contains("nothing has been promoted"),
        "{err}"
    );
    assert!(history(&db).await.is_empty());
    release::promote(&db, &f.store, NOW, &want(a.id, f.candidate.id, 0))
        .await
        .unwrap();
    // The first promotion has nothing behind it. Rolling back is refused rather than dropping the pointer.
    let err = release::rollback(
        &db,
        &Rollback {
            expected_revision: 1,
            reason_code: "operator_decision".into(),
            effective_epoch_ms: NOW + 1,
            approval_id: None,
        },
    )
    .await
    .unwrap_err();
    assert!(format!("{err}").contains("first promotion"), "{err}");
    assert_eq!(live(&db).await, Some(f.candidate.artifact_digest.clone()));
    assert!(
        history(&db).await.iter().all(|row| row.action == "promote"),
        "a refused rollback records nothing"
    );
    // And the reason vocabulary stays closed.
    let err = release::check_reason("made_it_up").unwrap_err();
    assert!(format!("{err}").contains("reason_code"), "{err}");
    for reason in release::REASONS {
        assert!(
            release::check_reason(reason).is_ok(),
            "{reason} is a listed reason"
        );
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_approver_that_does_not_exist_cannot_authorize_a_release(db: PgPool) {
    // The row's foreign key is the mechanism: there is no way to record a human approval from somebody who
    // is not a member, whatever the signed body claims (I31).
    let f = honest(&db).await;
    let err = release::approve(
        &db,
        &f.store,
        NOW,
        &signed(&f.signing, &body(&f, "human", Some(Uuid::new_v4()))),
    )
    .await
    .unwrap_err();
    let message = format!("{err}");
    assert!(
        message.contains("foreign key") || message.contains("users"),
        "{message}"
    );
    assert_eq!(live(&db).await, None);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_approval_and_its_history_cannot_be_edited_afterwards(db: PgPool) {
    let f = honest(&db).await;
    let approval = filed(&db, &f, "human", Some(f.approver)).await;
    release::promote(&db, &f.store, NOW, &want(approval.id, f.candidate.id, 0))
        .await
        .unwrap();
    for sql in [
        "UPDATE release_approvals SET approver_kind = 'preauthorized_c0' WHERE id = $1",
        "UPDATE release_approvals SET changes_status = false WHERE id = $1",
        "UPDATE release_approvals SET expires_at_ms = 9999999999999 WHERE id = $1",
        "DELETE FROM release_approvals WHERE id = $1",
    ] {
        let err = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(approval.id)
            .execute(&db)
            .await
            .unwrap_err();
        assert!(
            format!("{err}").contains("immutable"),
            "{sql} was allowed: {err}"
        );
    }
    let row = history(&db).await.remove(0);
    for sql in [
        "UPDATE release_history SET reason_code = 'operator_decision' WHERE seq = $1",
        "UPDATE release_history SET pointer_revision = 99 WHERE seq = $1",
        "DELETE FROM release_history WHERE seq = $1",
    ] {
        let err = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(row.seq)
            .execute(&db)
            .await
            .unwrap_err();
        assert!(
            format!("{err}").contains("immutable"),
            "{sql} was allowed: {err}"
        );
    }
    // The pointer is the one row a release may change, and only through the controller.
    assert_eq!(live(&db).await, Some(f.candidate.artifact_digest.clone()));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_controller_surfaces_what_an_operator_needs(db: PgPool) {
    let f = honest(&db).await;
    let approval = filed(&db, &f, "human", Some(f.approver)).await;
    release::promote(&db, &f.store, NOW, &want(approval.id, f.candidate.id, 0))
        .await
        .unwrap();
    let (pointer, current) = release::active(&db, NOW).await.unwrap().unwrap();
    assert_eq!(pointer.revision, 1);
    assert_eq!(current.unwrap().id, approval.id);
    // After the approval window closes, the pointer is still live but nothing stands behind it.
    let (_, expired) = release::active(&db, NOW + 1_200_000)
        .await
        .unwrap()
        .unwrap();
    assert!(
        expired.is_none(),
        "an expired approval reads as no authority, not as a silent pass"
    );
    let audit = release::audit(&db, 10).await.unwrap();
    assert_eq!(audit.len(), 1);
    assert_eq!(audit[0]["action"], "promote");
    assert_eq!(audit[0]["reason"], "gate_passed");
    assert_eq!(audit[0]["pins_kept"], "true");
    assert_eq!(
        audit[0]["to"], f.candidate.artifact_digest,
        "the audit names the artifact, never a person"
    );
    let text = serde_json::to_string(&audit).unwrap();
    for word in [
        "prompt",
        "handle",
        "email",
        "device_id",
        "participant",
        "command",
        "free_text",
    ] {
        assert!(!text.contains(word), "the audit surfaced {word}: {text}");
    }
    // The domain the envelope must carry is the one the column check expects.
    assert_eq!(Domain::RELEASE.0, NewApproval::DOMAIN);
}

/// A person with a pinned measurement, a materialized ledger and credited spans, all made under the pointer
/// the rollback is about to move.
async fn seed_pins(db: &PgPool, f: &Fixture) -> BTreeMap<String, String> {
    let user = Uuid::new_v4();
    sqlx::query("INSERT INTO users (id, handle) VALUES ($1, $2)")
        .bind(user)
        .bind(format!("pin{}", &Uuid::new_v4().simple().to_string()[..21]))
        .execute(db)
        .await
        .unwrap();
    let project = Uuid::new_v4();
    sqlx::query("INSERT INTO projects (id, user_id, name) VALUES ($1, $2, $3)")
        .bind(project)
        .bind(user)
        .bind("pinned-work")
        .execute(db)
        .await
        .unwrap();
    let detail: Value = json!({ "total_ms": 5_400_000_i64, "spans": 3 });
    sqlx::query(
        "INSERT INTO ledgers (user_id, policy_id, revision, policy_digest, engine_version, content_digest,
                ledger_digest, cutoff_ms, detail)
         VALUES ($1, 'strict', 7, $2, 'test-engine', decode('00', 'hex'), $3, 1795908000000, $4)",
    )
    .bind(user)
    .bind(&f.report.policy_digest)
    .bind(digest('9'))
    .bind(&detail)
    .execute(db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO current_ledgers (user_id, policy_id, revision) VALUES ($1, 'strict', 7)",
    )
    .bind(user)
    .execute(db)
    .await
    .unwrap();
    // `credit_spans` is a view over the per-day chunks since 0011, so the pinned span is written the way a
    // publish writes it: an open chunk for the day the span starts on, with the span inside it.
    sqlx::query(
        "INSERT INTO credit_chunks (user_id, policy_id, day, from_revision, to_revision, digest)
         VALUES ($1, 'strict', 1795824000000, 7, NULL, sha256('seeded chunk'::bytea))",
    )
    .bind(user)
    .execute(db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO credit_chunk_spans (user_id, policy_id, day, from_revision, project_id, span, kind, reason)
         VALUES ($1, 'strict', 1795824000000, 7, $2, int8range(1795900000000, 1795903600000), 'direct', 'activity')",
    )
    .bind(user)
    .bind(project)
    .execute(db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO measurements (id, user_id, project_id, from_ms, to_ms, policy_id, revision, response,
                request_digest, expires_at)
         VALUES ($1, $2, $3, 1795900000000, 1795903600000, 'strict', 7, $4, decode('01020304', 'hex'),
                 to_timestamp(1893456000))",
    )
    .bind(Uuid::new_v4())
    .bind(user)
    .bind(project)
    .bind(&detail)
    .execute(db)
    .await
    .unwrap();
    snapshot(db).await
}

/// Every pinned row, as one comparable string per table. The digest runs over the whole row text, so a
/// rollback that edited a span, a revision or a response body shows up here.
async fn snapshot(db: &PgPool) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for table in [
        "measurements",
        "ledgers",
        "current_ledgers",
        "credit_spans",
        "credit_chunks",
        "credit_chunk_spans",
        "events",
    ] {
        let row: (i64, Option<String>) = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT count(*)::bigint, md5(coalesce(string_agg(t::text, '|' ORDER BY t::text), ''))
             FROM {table} t"
        )))
        .fetch_one(db)
        .await
        .unwrap();
        out.insert(
            table.into(),
            format!("{}:{}", row.0, row.1.unwrap_or_default()),
        );
    }
    out
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_approval_binds_the_report_to_the_evidence_it_measured(db: PgPool) {
    let f = honest(&db).await;
    let other = build(&db, 'b', PAIRS, &[], &weaker(), None).await;
    // The same signed report, offered for a second artifact: the row it names belongs to the first candidate,
    // so the approval cannot be read as covering the second (I29).
    let stolen = Approval {
        artifact_digest: other.candidate.artifact_digest.clone(),
        ..body(&f, "human", Some(f.approver))
    };
    let err = release::approve(&db, &f.store, NOW, &signed(&f.signing, &stolen))
        .await
        .unwrap_err();
    let message = format!("{err}");
    assert!(
        message.contains("different candidate") || message.contains("digests a gate report"),
        "{message}"
    );
    // A report signed for another policy is refused the same way, because the run's policy is what the row froze.
    let moved = Approval {
        policy_digest: digest('c'),
        ..body(&f, "human", Some(f.approver))
    };
    let err = release::approve(&db, &f.store, NOW, &signed(&f.signing, &moved))
        .await
        .unwrap_err();
    assert!(format!("{err}").contains("different policy"), "{err}");
    // And the domain is its own: a gate report signed in the gate domain is not an approval at all.
    let gate_signed = f.report.sign(&f.signing).unwrap();
    assert_eq!(gate_signed.domain, Domain::GATE_REPORT.0);
    let err = release::approve(&db, &f.store, NOW, &gate_signed)
        .await
        .unwrap_err();
    let message = format!("{err}");
    assert!(
        message.contains("domain") || message.contains("signature"),
        "{message}"
    );
    assert_eq!(live(&db).await, None);
}
