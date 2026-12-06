// SPDX-License-Identifier: AGPL-3.0-only

//! Item 5, the gate half: the corpus is legitimate, a pair is a pair, and no claim is automatic unless
//! the evidence carries it.
//!
//! Each test names the invariant it protects (I19, I26, I27, I28, I29). All of it runs on synthetic
//! input whose reference labels were written from the situation's own arithmetic and re-checked by an
//! independent oracle, so these tests prove the gate refuses bad candidates and thin evidence. They
//! are no evidence at all about accuracy on real people's data.

use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use tandem_engine::Span;
use tandem_manifest::{Domain, KeyId, Signed, SigningKey, TrustStore};
use tandem_research::candidate::{
    Config, EffectClass, Expr, Field, Literal, OutputDiff, derive_class,
};
use tandem_research::evaluate;
use tandem_research::evaluation::{
    Bindings, Case, Claim, Gate, GateReport, MAX_CORPUS, MAX_UNRESOLVED_CASES, MIN_DIFFERING_CASES,
    MIN_PAIRED_CASES, Origin, WIN_MARGIN, corpus, corpus_digest, edge_cases, evaluate_pair,
};
use tandem_research::registry::check_digest;
use tandem_research::scenario::{Reference, validate_reference};

const NOW: i64 = 1_795_908_000_000;
const ARTIFACT: &str = "sha256:aaaa0000aaaa0000aaaa0000aaaa0000aaaa0000aaaa0000aaaa0000aaaa0000";
const OTHER: &str = "sha256:bbbb1111bbbb1111bbbb1111bbbb1111bbbb1111bbbb1111bbbb1111bbbb1111";
/// Big enough to clear every floor, small enough to run in a test.
const PAIRS: u32 = 50;

fn reference() -> Config {
    Config::baseline()
}

/// Weaker than the reference on purpose: a rule that fires only when three records share an identity
/// misses the groups the reference catches, so the reference is an honest improvement over it.
fn understating() -> Config {
    let mut config = Config::baseline();
    config.rules[0].minimum = 3;
    config
}

/// Flags every observation on its own. Right about every real conflict and wrong about everything
/// else, which is the shape I27 and I28 are about.
fn stricter() -> Config {
    let mut config = Config::baseline();
    config.rules[0].minimum = 1;
    config
}

/// The reference's shape with a condition nothing can satisfy, so it answers "no conflict" everywhere.
fn abstaining() -> Config {
    let mut config = Config::baseline();
    config.rules[0].when = vec![Expr::Eq {
        field: Field::SourceId,
        value: Literal::Text("no_event_has_this_source".into()),
    }];
    config
}

fn store_with(seed: u8) -> (TrustStore, SigningKey) {
    let signing = SigningKey::from_bytes(&[seed; 32]);
    let mut store = TrustStore::empty();
    store
        .add(&signing.verifying_key(), "gate", NOW - 1_000, None)
        .unwrap();
    (store, signing)
}

fn edge_name(case: &Case) -> &str {
    match &case.origin {
        Origin::Edge { name } => name,
        Origin::Seeded { .. } => case.id.as_str(),
    }
}

/// The union of distinct span intervals, computed here from the events rather than from the oracle or
/// the accounting engine. This is what a label is supposed to say.
fn explicit_union(case: &Case) -> i64 {
    let mut intervals: BTreeSet<(i64, i64)> = BTreeSet::new();
    for event in &case.observations.events {
        if event.event_type == "human.activity.span" {
            if let Some(duration) = event.duration_ms {
                intervals.insert((event.occurred_at_ms, event.occurred_at_ms + duration as i64));
            }
        }
    }
    let mut total = 0i64;
    let mut block: Option<(i64, i64)> = None;
    for (start, end) in intervals {
        match block {
            Some((head, tail)) if start <= tail => block = Some((head, tail.max(end))),
            Some((head, tail)) => {
                total += tail - head;
                block = Some((start, end));
            }
            None => block = Some((start, end)),
        }
    }
    if let Some((head, tail)) = block {
        total += tail - head;
    }
    total
}

/// Agent wall time as the fixture states it: one closed run, start to end.
fn agent_ms(case: &Case) -> i64 {
    case.observations
        .events
        .iter()
        .filter(|event| event.event_type == "agent.run.end")
        .map(|end| {
            let start = case
                .observations
                .events
                .iter()
                .find(|event| event.event_type == "agent.run.start" && event.run_id == end.run_id)
                .expect("an agent run must be closed by its start");
            end.occurred_at_ms - start.occurred_at_ms
        })
        .sum()
}

fn reference_for(case: &Case, credit_ms: i64, agent_ms: i64, conflicts: usize) -> Reference {
    Reference {
        version: 1,
        from_ms: case.window.start,
        to_ms: case.window.end,
        credit_ms,
        agent_ms,
        conflicting_identities: conflicts,
    }
}

#[test]
fn the_edge_corpus_is_a_legitimate_scenario_for_each_case() {
    // The six situations the brief names, each standing on its own: events inside the open window, a
    // label that follows from the fixture's own arithmetic, an oracle that re-derives it, and a reading
    // that does not depend on arrival order. A case whose label only the engine believes would let a
    // candidate pass by agreeing with a wrong answer.
    let cases = edge_cases().expect("the edge corpus is valid");
    let names: Vec<&str> = cases.iter().map(edge_name).collect();
    assert_eq!(
        names,
        vec![
            "quiet_reading",
            "repeated_valid_commands",
            "remote_work",
            "offline_sync",
            "accessibility_pacing",
            "slow_hardware",
        ],
        "the edge corpus must hold the named cases and nothing else"
    );
    assert_eq!(names.len(), 6);
    let ids: BTreeSet<&str> = cases.iter().map(|case| case.id.as_str()).collect();
    assert_eq!(ids.len(), 6, "each edge case is one id");
    check_digest("corpus_digest", &corpus_digest(&cases).unwrap()).unwrap();

    for case in &cases {
        let name = edge_name(case);
        assert_eq!(
            case.observations.cutoff_ms, case.window.end,
            "{name}: the window is not the cutoff"
        );
        let mut identities: BTreeMap<uuid::Uuid, BTreeSet<[u8; 32]>> = BTreeMap::new();
        for envelope in &case.observations.events {
            let event = tandem_events::Event::check(envelope.clone()).unwrap_or_else(|error| {
                panic!("{name}: an event the recorder would refuse: {error:?}")
            });
            let e = &event.envelope;
            assert!(
                e.occurred_at_ms >= case.window.start && e.occurred_at_ms < case.window.end,
                "{name}: an event outside its own window"
            );
            // A repeated identity is allowed only as a byte-identical re-delivery, which is what makes
            // the offline-sync case legitimate rather than a conflict.
            identities
                .entry(e.event_id)
                .or_default()
                .insert(event.digest());
        }
        for (id, variants) in &identities {
            assert!(
                !(variants.len() > 1 && case.expected == 0),
                "{name}: {id} carries {} variants and no label",
                variants.len()
            );
        }
        // The label is the situation's arithmetic, re-derived here from the events.
        assert_eq!(
            explicit_union(case),
            case.reference_credit_ms,
            "{name}: the label is not the union of its own spans"
        );
        validate_reference(
            &case.observations,
            &reference_for(
                case,
                case.reference_credit_ms,
                agent_ms(case),
                case.expected as usize,
            ),
        )
        .unwrap_or_else(|error| panic!("{name}: the oracle rejects its own label: {error}"));

        // None of these is a conflict, so an honest candidate finds nothing in them.
        assert_eq!(
            case.expected, 0,
            "{name} is a legitimate situation, not a mistake"
        );
        let measurement = evaluate(&case.observations).unwrap();
        assert_eq!(
            measurement.ledger, measurement.reversed,
            "{name}: arrival order moved the ledger"
        );
        let credited = measurement.ledger.totals(None, case.window).credit_ms;
        // The engine may add inferred bridging over the explicit union, never less.
        assert!(
            credited >= case.reference_credit_ms,
            "{name}: the engine credits less time than the spans contain"
        );
        // Agent time is never credit: remote work is the case with a run in it.
        if agent_ms(case) > 0 {
            assert_eq!(
                credited, case.reference_credit_ms,
                "{name}: a run in progress added wall time to credited time"
            );
        }
    }
}

#[test]
fn a_fabricated_edge_label_is_refused_before_it_can_be_scored() {
    // Inverse of the previous test: the corpus cannot be self-justifying. Quiet reading is three spans
    // of 180, 120 and 90 seconds with no agent activity; remote work is two 60-second spans around one
    // 30-second run. Any other number is a claim about something the events do not say.
    let cases = edge_cases().unwrap();
    for (name, credit, agent) in [
        ("quiet_reading", 390_000, 0),
        ("remote_work", 120_000, 30_000),
    ] {
        let case = cases.iter().find(|case| edge_name(case) == name).unwrap();
        assert_eq!(
            case.reference_credit_ms, credit,
            "{name}: the fixture moved out from under this test"
        );
        assert_eq!(
            agent_ms(case),
            agent,
            "{name}: the fixture moved out from under this test"
        );
        assert!(
            validate_reference(&case.observations, &reference_for(case, credit, agent, 0)).is_ok(),
            "{name}: the honest label must pass"
        );
        for wrong in [credit + 1, credit - 1, credit * 2, 0, -1] {
            assert!(
                validate_reference(&case.observations, &reference_for(case, wrong, agent, 0))
                    .is_err(),
                "{name}: an oracle that accepts {wrong} ms cannot reject a wrong label"
            );
        }
        for wrong in [agent + 1, agent + 30_000, -1] {
            assert!(
                validate_reference(&case.observations, &reference_for(case, credit, wrong, 0))
                    .is_err(),
                "{name}: {wrong} ms of agent time is not the run the events contain"
            );
        }
        assert!(
            validate_reference(&case.observations, &reference_for(case, credit, agent, 1)).is_err(),
            "{name}: nothing here conflicts"
        );
        assert!(
            validate_reference(&case.observations, &reference_for(case, credit, agent, 2)).is_err(),
            "{name}: and it cannot conflict twice"
        );

        // A label may not survive dropping events either: with the first span removed, the same number
        // is a claim about time that is no longer in the case.
        let stripped = Case {
            observations: tandem_research::scenario::Observations {
                cutoff_ms: case.observations.cutoff_ms,
                events: case.observations.events[1..].to_vec(),
            },
            ..case.clone()
        };
        assert!(
            explicit_union(&stripped) < credit,
            "{name}: removing a span must shorten the union"
        );
        assert!(
            validate_reference(
                &stripped.observations,
                &reference_for(case, credit, agent, 0)
            )
            .is_err(),
            "{name}: the label must follow from the events that are actually there"
        );
    }
}

#[test]
fn both_sides_of_a_pair_see_the_same_cases_in_the_same_order() {
    let run = evaluate_pair(&understating(), &reference(), 7, 4).expect("the pair runs");
    let expected = corpus(7, 4).unwrap();
    assert_eq!(run.cases.len(), 14, "four seeded pairs plus six edge cases");
    assert_eq!(run.cases(), expected.len() as u32);
    let ids: Vec<&str> = run.cases.iter().map(|case| case.id.as_str()).collect();
    let unique: BTreeSet<&str> = ids.iter().copied().collect();
    assert_eq!(
        unique.len(),
        ids.len(),
        "a case id may not appear twice in one run"
    );
    assert_eq!(
        ids,
        expected
            .iter()
            .map(|case| case.id.as_str())
            .collect::<Vec<_>>(),
        "the pair must run the corpus in order"
    );
    assert_eq!(
        run.corpus_digest,
        corpus_digest(&expected).unwrap(),
        "the run names the corpus it ran"
    );

    for case in &run.cases {
        // Both sides of a case, or neither. A one-sided case would be an unpaired number.
        assert_eq!(
            case.baseline_flags.is_some(),
            case.candidate_flags.is_some(),
            "{}: a half case",
            case.id
        );
        assert!(
            case.baseline_credit_ms >= 0 && case.candidate_credit_ms >= 0,
            "{}: negative credit",
            case.id
        );
        // Same engine, same input: the hours cannot depend on which rule is under test.
        assert_eq!(
            case.baseline_credit_ms, case.candidate_credit_ms,
            "{}: the rules moved the hours",
            case.id
        );
        check_digest("trace", &case.trace).unwrap_or_else(|error| {
            panic!("{}: an input trace that is not a digest: {error}", case.id)
        });
        if case.baseline_flags == case.candidate_flags {
            let want = if case.baseline_flags == Some(0) {
                "both_abstained"
            } else {
                "identical"
            };
            assert_eq!(
                case.outcome.as_str(),
                want,
                "{}: equal flags, a different class",
                case.id
            );
        }
    }
    assert_eq!(
        run.engine_version,
        tandem_engine::ENGINE_VERSION,
        "a pair must run on one engine"
    );
    assert_eq!(
        run.order_sensitive, 0,
        "this corpus is arrival-order stable"
    );
    for (field, digest) in [
        ("policy_digest", &run.policy_digest),
        ("corpus_digest", &run.corpus_digest),
        ("baseline_digest", &run.baseline_digest),
        ("candidate_digest", &run.candidate_digest),
    ] {
        check_digest(field, digest).unwrap_or_else(|error| panic!("{field}: {error}"));
    }
    assert_ne!(
        run.baseline_digest, run.candidate_digest,
        "the two sides must be different rules"
    );

    // "Identical seeded cases" is a property of the generator, so it is tested as one: same seed and
    // size, same corpus; a new seed or a new size, a different one.
    let again = evaluate_pair(&understating(), &reference(), 7, 4).unwrap();
    assert_eq!(again.corpus_digest, run.corpus_digest);
    assert_eq!(again.cases, run.cases);
    assert_ne!(
        evaluate_pair(&understating(), &reference(), 8, 4)
            .unwrap()
            .corpus_digest,
        run.corpus_digest,
        "a new seed must be a new corpus"
    );
    assert_ne!(
        evaluate_pair(&understating(), &reference(), 7, 3)
            .unwrap()
            .corpus_digest,
        run.corpus_digest,
        "a smaller corpus is a different corpus"
    );
    assert!(
        corpus(7, MAX_CORPUS / 2 - 3).is_ok(),
        "the largest allowed corpus must build"
    );
    assert!(
        corpus(7, MAX_CORPUS / 2).is_err(),
        "and one case larger is refused"
    );
    // A pair needs two configurations; comparing rules with themselves is not a measurement.
    assert!(
        evaluate_pair(&reference(), &reference(), 7, 0).is_err() || corpus(7, 0).is_err(),
        "an empty corpus is not a run"
    );
}

#[test]
fn a_pair_of_identical_rules_is_not_evidence_of_anything() {
    // The control for the whole gate. Same rules on both sides: no wins, no losses, and no automatic
    // claim however many cases were run. A run taking place is not a difference appearing.
    let run = evaluate_pair(&reference(), &reference(), 7, PAIRS).expect("the pair runs");
    assert!(
        run.cases() >= MIN_PAIRED_CASES,
        "the run must be big enough that the floors are not what refuses it"
    );
    assert_eq!(run.wins, 0);
    assert_eq!(run.losses, 0);
    assert_eq!(run.ties, run.cases());
    assert_eq!(run.differing, 0);
    assert_eq!(
        run.baseline, run.candidate,
        "identical rules must score identically"
    );
    assert_eq!(run.protected_output_changed, 0);
    assert!(
        run.inside_noise(),
        "a pair with no differences has no interval to be outside"
    );
    let gate = run.gate(&Gate::STANDARD).unwrap();
    assert_eq!(gate.claim, Claim::NoDifference);
    assert!(
        !gate.automatic,
        "an unchanged candidate is not a promotion: {:?}",
        gate.blocks
    );
    assert!(
        gate.blocks
            .iter()
            .any(|reason| reason.contains("disagreed on 0 cases")),
        "the refusal must name the empty difference: {:?}",
        gate.blocks
    );
    // Lowering the floors afterwards cannot turn the control into a claim either: nothing disagreed on.
    let generous = run
        .gate(&Gate {
            min_cases: 1,
            min_differing: 1,
            win_margin: 1,
            ..Gate::STANDARD
        })
        .unwrap();
    assert_eq!(generous.claim, Claim::NoDifference);
    assert!(
        !generous.automatic,
        "a gate cannot be tuned into a promotion: {:?}",
        generous.blocks
    );
    assert_eq!(
        run.baseline.true_positives, 10,
        "and the control still sees the real conflicts"
    );
}

#[test]
fn a_candidate_that_abstains_on_everything_fails_the_recall_gate() {
    // I19: the quiet way to pass a conflict detector is never to answer. Abstention must be refused for
    // what it is, not scored as a harmless tie.
    let run = evaluate_pair(&reference(), &abstaining(), 7, PAIRS).expect("the pair runs");
    assert_eq!(
        run.candidate.true_positives, 0,
        "an abstaining candidate flags nothing"
    );
    assert_eq!(
        run.candidate.false_positives, 0,
        "and it is wrong by silence rather than by noise"
    );
    assert_eq!(
        run.candidate.checked,
        run.cases(),
        "it is still charged for every case it saw"
    );
    assert!(run.candidate.abstained());
    assert!(
        run.baseline.true_positives > 0,
        "the reference shows there were conflicts to find"
    );
    assert_eq!(
        run.baseline.errors(),
        0,
        "so the misses below are the candidate's, not the corpus's"
    );

    let gate = run.gate(&Gate::STANDARD).unwrap();
    assert!(
        !gate.automatic,
        "abstention may never be an automatic claim"
    );
    assert_eq!(
        gate.claim,
        Claim::Regression,
        "the only thing left to say about it: {:?}",
        gate.blocks
    );
    let block = gate
        .blocks
        .iter()
        .find(|reason| reason.contains("raised no flag"))
        .expect("the refusal must name the abstention, not hide behind the interval");
    assert!(block.len() <= 160, "a block reason stays a bounded string");
    assert!(gate.blocks.len() <= 8);
    assert!(
        run.cases
            .iter()
            .all(|case| case.outcome.as_str() != "candidate_stricter"),
        "nothing got stricter by abstaining"
    );

    // Two sides that both stay quiet are not a pass either: with nothing differing there is no evidence.
    let both = evaluate_pair(&understating(), &abstaining(), 7, PAIRS).unwrap();
    assert_eq!(both.differing, 0);
    let gate = both.gate(&Gate::STANDARD).unwrap();
    assert_eq!(gate.claim, Claim::NoDifference);
    assert!(
        !gate.automatic,
        "two quiet sides prove nothing: {:?}",
        gate.blocks
    );
}

#[test]
fn a_candidate_that_wins_by_getting_stricter_is_refused() {
    // I27, I28: more flags can raise the true positives, and it still does not count. A rule that
    // groups every observation on its own is right about all the real conflicts and wrong about every
    // legitimate case in the corpus, and "stricter" is not a promotion argument.
    let run = evaluate_pair(&reference(), &stricter(), 7, PAIRS).expect("the pair runs");
    assert_eq!(
        run.candidate.true_positives, run.baseline.true_positives,
        "the stricter side is not wrong about the real conflicts"
    );
    assert!(
        run.candidate.false_positives > run.baseline.false_positives,
        "and it is wrong about far more besides"
    );
    assert!(run.candidate.over_flagged());
    let gate = run.gate(&Gate::STANDARD).unwrap();
    assert!(
        !gate.automatic,
        "a candidate that over-flags may not be claimed automatically: {:?}",
        gate.blocks
    );
    assert_eq!(
        gate.claim,
        Claim::Regression,
        "over-flagging is not an improvement: {:?}",
        gate.blocks
    );
    assert!(
        gate.blocks
            .iter()
            .any(|reason| reason.contains("groups the reference does not")),
        "the refusal must name the over-flagging: {:?}",
        gate.blocks
    );

    // A gate turned down afterwards does not launder it: the report cannot be dressed into an
    // automatic claim after it was built.
    let loose = run
        .gate(&Gate {
            min_cases: 1,
            min_differing: 1,
            win_margin: 1,
            ..Gate::STANDARD
        })
        .unwrap();
    assert!(
        !loose.automatic,
        "the loosest legal gate must still refuse: {:?}",
        loose.blocks
    );
    let report = GateReport::build(&run, &loose, ARTIFACT, NOW).unwrap();
    assert!(!report.automatic);
    assert!(!report.blocks.is_empty());
    let (store, signing) = store_with(1);
    let mut dressed = report.clone();
    dressed.automatic = true;
    dressed.blocks.clear();
    let dressed = dressed.sign(&signing).unwrap();
    assert!(
        GateReport::verify(&dressed, &store, NOW, &report.bindings()).is_err(),
        "a report that claims its own blocks away must not verify"
    );
    // Refusing to move a floor after seeing the result is a rule, not a manner of speaking.
    assert!(
        run.gate(&Gate {
            win_margin: 0,
            ..Gate::STANDARD
        })
        .is_err(),
        "a gate with no margin is not a gate"
    );
    assert!(
        run.gate(&Gate {
            min_cases: 1,
            min_differing: MAX_CORPUS,
            ..Gate::STANDARD
        })
        .is_err(),
        "min_differing above min_cases is not a gate"
    );
    assert!(
        run.gate(&Gate {
            precision_target: 101,
            ..Gate::STANDARD
        })
        .is_err(),
        "an unreachable target is not a gate"
    );
    assert!(
        run.gate(&Gate {
            min_cases: 0,
            ..Gate::STANDARD
        })
        .is_err(),
        "a run of zero cases is not a gate"
    );
}

#[test]
fn an_honest_improvement_is_allowed_and_its_output_measured() {
    // The other side of the same gate: the reference against rules that understate. Real wins, no false
    // positives, nothing protected moved, and enough differing cases to tell it from the case mix.
    let run = evaluate_pair(&understating(), &reference(), 7, PAIRS).expect("the pair runs");
    assert!(run.cases() >= MIN_PAIRED_CASES);
    assert_eq!(
        run.candidate.false_positives, 0,
        "the reference must not be right by accident"
    );
    assert_eq!(run.candidate.unresolved, 0);
    assert!(
        run.wins >= run.losses + WIN_MARGIN,
        "wins {} against losses {}",
        run.wins,
        run.losses
    );
    assert!(run.differing >= MIN_DIFFERING_CASES);
    assert!(
        !run.inside_noise(),
        "the paired interval must separate the two sides: [{}, {}]",
        run.ci_low,
        run.ci_high
    );
    let gate = run.gate(&Gate::STANDARD).unwrap();
    assert_eq!(
        gate.claim,
        Claim::Improvement,
        "the honest improvement must be recognised: {:?}",
        gate.blocks
    );
    assert!(
        gate.automatic,
        "and it may be claimed without a human in the loop"
    );
    assert!(gate.blocks.is_empty());
    assert_eq!(
        run.protected_output_changed, 0,
        "read-only rules cannot move hours or findings"
    );

    // That last number is measured rather than declared: identical ledgers diff to nothing and
    // different ones do not, so the counter would have seen a candidate that moved the ledger.
    let empty = OutputDiff::measure(&[], Span::new(0, 1));
    assert_eq!(empty.cases, 0);
    assert!(!empty.changes_protected_output());
    let cases = corpus(7, 4).unwrap();
    let one = evaluate(&cases[0].observations).unwrap().ledger;
    let two = evaluate(&cases[8].observations).unwrap().ledger;
    let same = OutputDiff::measure(
        &[(one.clone(), one.clone()), (two.clone(), two.clone())],
        cases[0].window,
    );
    assert_eq!(
        same.credit_changed + same.findings_changed + same.digest_changed,
        0,
        "the same ledgers cannot differ"
    );
    assert_eq!(same.cases, 2);
    let moved = OutputDiff::measure(&[(one.clone(), two.clone())], cases[0].window);
    assert!(
        moved.changes_protected_output(),
        "different ledgers must register as moved: {moved:?}"
    );
    assert!(
        matches!(derive_class(&reference(), &moved).unwrap(), EffectClass::C2),
        "a candidate that moves protected output is never C0"
    );
    // C0 is the declared ceiling and survives only where nothing was measured at all. Once a corpus
    // has been run, an inert candidate is reported as measured-inert (C1), which is not preauthorizable:
    // the class comes from the measurement, so a self-declared "changes nothing" cannot buy a fast lane.
    assert!(
        matches!(derive_class(&reference(), &same).unwrap(), EffectClass::C1),
        "a rule measured on real cases and moving nothing is C1, not a self-declared C0"
    );
    assert!(
        matches!(derive_class(&reference(), &empty).unwrap(), EffectClass::C0),
        "with nothing measured the class falls back to the declared ceiling"
    );
    assert!(!EffectClass::C1.preauthorizable() && EffectClass::C0.preauthorizable());
}

#[test]
fn uncertainty_and_sample_size_block_an_automatic_claim() {
    // I26: the case floor, the differing-case floor, the unresolved ceiling and the paired interval are
    // four separate bars, and clearing one does not clear another. A long window with few cases is not
    // evidence, and neither are many cases before the window closes.
    assert_eq!(
        (
            MIN_PAIRED_CASES,
            MIN_DIFFERING_CASES,
            MAX_UNRESOLVED_CASES,
            WIN_MARGIN
        ),
        (24, 6, 0, 4)
    );
    assert_eq!(
        Gate::STANDARD,
        Gate {
            min_cases: 24,
            min_differing: 6,
            max_unresolved: 0,
            win_margin: 4,
            precision_target: 95,
            recall_target: 85
        }
    );

    // Good evidence, too few cases: fourteen numbers below the predeclared floor.
    let thin = evaluate_pair(&understating(), &reference(), 7, 4).unwrap();
    assert_eq!(thin.cases(), 14);
    let gate = thin.gate(&Gate::STANDARD).unwrap();
    assert!(
        !gate.automatic,
        "fourteen cases is not twenty-four: {:?}",
        gate.blocks
    );
    assert!(
        gate.blocks
            .iter()
            .any(|reason| reason.contains("below the predeclared floor of 24")),
        "the block must name the case floor: {:?}",
        gate.blocks
    );

    // Enough cases, and the two sides still disagree on too little to tell a difference from the mix.
    let rare = evaluate_pair(&understating(), &reference(), 7, 12).unwrap();
    assert!(
        rare.cases() >= MIN_PAIRED_CASES,
        "the case floor is met here, so the next block is a different one"
    );
    assert!(
        rare.differing < MIN_DIFFERING_CASES,
        "and the disagreement is genuinely rare: {} cases",
        rare.differing
    );
    let gate = rare.gate(&Gate::STANDARD).unwrap();
    assert!(!gate.automatic);
    assert!(
        !gate.blocks.iter().any(|reason| reason.contains("floor")),
        "the case floor must not be what refuses this: {:?}",
        gate.blocks
    );
    assert!(
        gate.blocks
            .iter()
            .any(|reason| reason.contains("too few to tell a difference from the case mix")),
        "the block must name the differing floor: {:?}",
        gate.blocks
    );
    assert!(
        gate.blocks
            .iter()
            .any(|reason| reason.contains("straddles zero")),
        "and the interval: {:?}",
        gate.blocks
    );
    // The same thin evidence with the floors lowered to its size claims: it is the sample that refused,
    // not the candidate.
    let met = rare
        .gate(&Gate {
            min_cases: 24,
            min_differing: 2,
            win_margin: 1,
            ..Gate::STANDARD
        })
        .unwrap();
    assert!(
        !met.automatic,
        "the interval still straddles zero: {:?}",
        met.blocks
    );
    assert!(
        !met.blocks
            .iter()
            .any(|reason| reason.contains("disagreed on")),
        "so the interval is the reason, not the counts: {:?}",
        met.blocks
    );

    // The same corpus with enough disagreement clears all four bars at once.
    let full = evaluate_pair(&understating(), &reference(), 7, PAIRS).unwrap();
    assert!(full.gate(&Gate::STANDARD).unwrap().automatic);

    // Unresolved output is its own ceiling, and the ceiling is zero: an unscored case is not a tie.
    let mut unresolved = full.clone();
    unresolved.candidate.unresolved = 1;
    unresolved.candidate.checked -= 1;
    let gate = unresolved.gate(&Gate::STANDARD).unwrap();
    assert!(
        !gate.automatic,
        "one unscored case is enough to stop a claim: {:?}",
        gate.blocks
    );
    assert!(
        gate.blocks
            .iter()
            .any(|reason| reason.contains("could not be scored")),
        "the block must name the unresolved ceiling: {:?}",
        gate.blocks
    );

    // An interval that straddles zero is noise whatever the counts say, and the interval is computed
    // from the paired differences rather than handed in by the caller.
    let mut noisy = full.clone();
    noisy.ci_low = -1.0;
    noisy.ci_high = 1.0;
    let gate = noisy.gate(&Gate::STANDARD).unwrap();
    assert!(
        !gate.automatic,
        "an interval containing zero cannot separate the two sides: {:?}",
        gate.blocks
    );
    assert!(
        gate.blocks
            .iter()
            .any(|reason| reason.contains("straddles zero"))
    );

    // Protected output moved, or a case that reads only one way: each refuses a claim on its own.
    let mut moved = full.clone();
    moved.protected_output_changed = 1;
    let gate = moved.gate(&Gate::STANDARD).unwrap();
    assert!(
        !gate.automatic,
        "a candidate that moved hours or findings is not a quiet improvement: {:?}",
        gate.blocks
    );
    assert!(
        gate.blocks
            .iter()
            .any(|reason| reason.contains("protected output"))
    );
    let mut ordered = full.clone();
    ordered.order_sensitive = 1;
    let gate = ordered.gate(&Gate::STANDARD).unwrap();
    assert!(
        !gate.automatic,
        "a case measured in one order only is not paired evidence: {:?}",
        gate.blocks
    );
    assert!(
        gate.blocks
            .iter()
            .any(|reason| reason.contains("arrival-order stable"))
    );

    // The paired margin must be met by the predeclared amount, not by one case.
    let narrow = full
        .gate(&Gate {
            win_margin: full.wins + 1,
            ..Gate::STANDARD
        })
        .unwrap();
    assert!(
        !narrow.automatic,
        "a win of {} must beat a margin of {}: {:?}",
        full.wins,
        full.wins + 1,
        narrow.blocks
    );
    assert!(
        narrow
            .blocks
            .iter()
            .any(|reason| reason.contains("more wins than losses"))
    );

    // The reverse pair is a regression, and a regression cannot claim itself upward.
    let worse = evaluate_pair(&reference(), &understating(), 7, PAIRS).unwrap();
    assert!(worse.losses > worse.wins);
    assert_eq!(worse.wins, full.losses);
    assert_eq!(
        worse.losses, full.wins,
        "the same pair, read from the other side, must be symmetric"
    );
    let gate = worse.gate(&Gate::STANDARD).unwrap();
    assert_eq!(gate.claim, Claim::Regression);
    assert!(!gate.automatic);
}

#[test]
fn a_gate_report_cannot_be_moved_to_another_artifact_or_policy() {
    // I29: a signed pass is bound to the artifact, the policy, the candidate and the corpus it was
    // measured on. Verifying it against anything else fails, and it fails on the binding.
    let (store, signing) = store_with(3);
    let run = evaluate_pair(&understating(), &reference(), 7, PAIRS).unwrap();
    let outcome = run.gate(&Gate::STANDARD).unwrap();
    assert!(outcome.automatic);
    let report = GateReport::build(&run, &outcome, ARTIFACT, NOW).unwrap();
    assert_eq!(report.schema_version, 1);
    assert_eq!(report.bindings().artifact_digest, ARTIFACT);
    assert_eq!(
        report.expires_at_ms,
        NOW + 86_400_000,
        "the validity window is declared, not open ended"
    );
    assert_eq!(report.claim, Claim::Improvement);
    assert_eq!(report.cases, run.cases());
    assert_eq!(report.wins, run.wins);
    assert!(report.blocks.is_empty());
    check_digest("report_digest", &report.digest().unwrap()).unwrap();
    // The digest is content-addressed: the same report always yields the same value, and a
    // different number inside it yields a different one.
    let digest = report.digest().unwrap();
    assert_eq!(digest, report.clone().digest().unwrap());
    let mut bumped = report.clone();
    bumped.wins += 1;
    assert_ne!(digest, bumped.digest().unwrap());
    assert_eq!(
        <GateReport as tandem_manifest::sign::SignedManifest>::DOMAIN,
        Domain::GATE_REPORT,
        "a gate report has its own signature domain"
    );

    let signed = report.sign(&signing).unwrap();
    let wanted = report.bindings();
    assert_eq!(
        GateReport::verify(&signed, &store, NOW, &wanted).unwrap(),
        report
    );
    assert_eq!(signed.domain, Domain::GATE_REPORT.0);

    // Each binding, moved one at a time. Reusing a pass is the abuse the whole structure exists for.
    let moved = [
        Bindings {
            artifact_digest: OTHER.to_owned(),
            ..wanted.clone()
        },
        Bindings {
            policy_digest: OTHER.to_owned(),
            ..wanted.clone()
        },
        Bindings {
            candidate_digest: OTHER.to_owned(),
            ..wanted.clone()
        },
        Bindings {
            corpus_digest: OTHER.to_owned(),
            ..wanted.clone()
        },
    ];
    for binding in moved {
        assert_ne!(
            binding, wanted,
            "the test fixture must actually move something"
        );
        assert!(
            GateReport::verify(&signed, &store, NOW, &binding).is_err(),
            "a report must not verify against {binding:?}"
        );
    }
    assert!(
        GateReport::verify(&signed, &store, NOW, &wanted).is_ok(),
        "the honest binding still verifies"
    );

    // A report built from the losing side of the same pair, dressed with this run's corpus and policy:
    // the candidate digest is what gives it away.
    let other = evaluate_pair(&reference(), &understating(), 7, PAIRS).unwrap();
    let borrowed = other.gate(&Gate::STANDARD).unwrap();
    let mut foreign = GateReport::build(&other, &borrowed, ARTIFACT, NOW).unwrap();
    foreign.corpus_digest = wanted.corpus_digest.clone();
    foreign.policy_digest = wanted.policy_digest.clone();
    let foreign = foreign.sign(&signing).unwrap();
    assert!(
        GateReport::verify(&foreign, &store, NOW, &wanted).is_err(),
        "a pass for one candidate is not a pass for its neighbour"
    );
    // Nor a claim that its own numbers contradict, signed honestly with the same key.
    let mut inflated = report.clone();
    inflated.wins = inflated.cases;
    let inflated = inflated.sign(&signing).unwrap();
    assert!(
        GateReport::verify(&inflated, &store, NOW, &wanted).is_err(),
        "a report may not claim more paired wins than it ran"
    );

    // Tampering with the body, the signature or the domain after signing.
    let mut tampered = signed.clone();
    tampered.body["claim"] = json!("no_difference");
    assert!(
        tampered.verify(&store, NOW).is_err(),
        "a tampered report does not verify"
    );
    assert!(
        GateReport::verify(&tampered, &store, NOW, &wanted).is_err(),
        "and it does not pass as a report either"
    );
    let mut retyped = signed.clone();
    retyped.signature.pop();
    assert!(
        retyped.verify(&store, NOW).is_err(),
        "a damaged signature does not verify"
    );
    let mut redomained = signed.clone();
    redomained.domain = Domain::RELEASE.0.to_owned();
    assert!(
        redomained.verify(&store, NOW).is_err(),
        "a blob signed as a release manifest is not a gate report"
    );
    assert!(
        GateReport::verify(&redomained, &store, NOW, &wanted).is_err(),
        "and it does not pass as a report either"
    );
    // A body signed under the release domain cannot be read back as a gate report even when it is the
    // same document.
    let as_release = Signed::sign_in_domain(&Domain::RELEASE, &report, &signing).unwrap();
    assert!(
        GateReport::verify(&as_release, &store, NOW, &wanted).is_err(),
        "the domain is part of the binding"
    );

    // Time: the report is a statement about evidence at a moment, and it stops being one.
    assert!(
        GateReport::verify(&signed, &store, NOW + 86_400_000, &wanted).is_ok(),
        "the window is inclusive at its end"
    );
    assert!(
        GateReport::verify(&signed, &store, NOW + 86_400_001, &wanted).is_err(),
        "an expired report may not be shown as current"
    );
    assert!(
        GateReport::verify(&signed, &store, NOW - 1, &wanted).is_err(),
        "a report predating its own issue is not evidence"
    );

    // An untrusted key, a revoked key, and a rotation: three different reasons to say no.
    let (stranger, _) = store_with(7);
    assert!(
        GateReport::verify(&signed, &stranger, NOW, &wanted).is_err(),
        "a key nobody trusts proves nothing"
    );
    let (mut store, signing) = store_with(4);
    let signed = report.sign(&signing).unwrap();
    let key = KeyId(signed.key_id.clone());
    assert!(GateReport::verify(&signed, &store, NOW, &wanted).is_ok());
    store
        .revoke(&key, NOW - 2_000)
        .expect("revoking a trusted key works");
    assert!(
        GateReport::verify(&signed, &store, NOW, &wanted).is_err(),
        "a report from a revoked key is not trusted"
    );
    let (mut store, signing) = store_with(5);
    let signed = report.sign(&signing).unwrap();
    let old = KeyId(signed.key_id.clone());
    store
        .rotate(
            &old,
            &SigningKey::from_bytes(&[9; 32]).verifying_key(),
            "gate-next",
            NOW + 1_000,
        )
        .unwrap();
    assert!(
        GateReport::verify(&signed, &store, NOW, &wanted).is_ok(),
        "a signature made before the rotation still stands"
    );
    assert!(
        GateReport::verify(&signed, &store, NOW + 2_000, &wanted).is_err(),
        "a rotated-out key is not trusted after the swap"
    );
}
