// SPDX-License-Identifier: AGPL-3.0-only

//! The candidate DSL, the effect classes, and the bounded search. Addendum tests I15, I23 and M68.
//!
//! Everything here runs on synthetic scenarios the generator produces and reference labels the
//! validator holds, so what these tests prove is the shape of the mechanism: what a candidate is
//! allowed to ask for, and how a pass or a fail is decided. They prove nothing about real-world
//! accuracy, and the gate targets they use are the proposal numbers from addendum 7.3, not results.

use serde_json::json;
use sqlx::PgPool;
use tandem_research::MIGRATOR;
use tandem_research::candidate::{
    self, Action, Capability, Config, DigestBasis, EffectClass, Expr, Field, Literal, MAX_BRANCHES,
    MAX_CONFIG_BYTES, MAX_NODES, MAX_RULES, MAXIMUM_RANGE, OutputDiff, Rule,
};
use tandem_research::registry::{self, CandidateState, NewCandidate};
use tandem_research::{Limits, run};

fn digest(c: char) -> String {
    format!("sha256:{}", c.to_string().repeat(64))
}

fn baseline_json() -> serde_json::Value {
    serde_json::to_value(Config::baseline()).unwrap()
}

/// A config that differs from the reference only in the filter it carries, so a rejection below is
/// about the filter and not about something the fixture left out.
fn with_filter(when: serde_json::Value) -> serde_json::Value {
    let mut config = baseline_json();
    config["rules"][0]["when"] = when;
    config
}

/// Every rejection below has to survive being reached through the same door a real candidate uses.
#[test]
fn the_dsl_refuses_operators_and_fields_it_does_not_define() {
    let ok = Config::from_json(&baseline_json()).unwrap();
    assert_eq!(ok, Config::baseline());

    // An unbounded operator, named.
    for op in [
        "regex",
        "forall",
        "while",
        "eval",
        "arbitrary_sql",
        "transitive_closure",
    ] {
        let err =
            Config::from_json(&with_filter(json!([{ "op": op, "pattern": ".*" }]))).unwrap_err();
        assert!(err.to_string().contains("unbounded"), "{op}: {err}");
    }

    // A novel operator nobody thought to name is refused too, because the whitelist is the boundary.
    let err = Config::from_json(&with_filter(json!([{ "op": "smells_like_a_loop" }]))).unwrap_err();
    assert!(err.to_string().contains("no such field or shape"), "{err}");

    // A field in place of a value, and a key the operator does not have, both die at the round trip.
    assert!(
        Config::from_json(&with_filter(json!([
            { "op": "eq", "field": "event_id", "value": 3, "units": "ms" }
        ])))
        .is_err()
    );
    let stray = json!({
        "schema_version": 1,
        "rules": [
            {
                "id": "conflicting_observation_identity_v1",
                "group_by": ["device_id", "event_id"],
                "when": [],
                "basis": "canonical_event",
                "minimum": 2,
                "author_note": "a free text field the DSL never had"
            }
        ],
        "capabilities": ["read_observations", "emit_finding"],
        "actions": ["emit_finding"],
        "cost": { "max_events": 64, "max_runtime_ms": 1000 },
    });
    assert!(Config::from_json(&stray).is_err());

    // A type the field does not have: an identity compared against a number.
    let err = Config::from_json(&with_filter(json!([
        { "op": "eq", "field": "event_id", "value": { "kind": "number", "value": 3 } }
    ])))
    .unwrap_err();
    assert!(err.to_string().contains("cannot compare"), "{err}");
    // An identity literal that is not an identity.
    let err = Config::from_json(&with_filter(json!([
        { "op": "eq", "field": "device_id", "value": { "kind": "text", "value": "my laptop" } }
    ])))
    .unwrap_err();
    assert!(err.to_string().contains("32 digit hex identity"), "{err}");

    // A window between a timestamp and a label is not a window.
    let err = Config::from_json(&with_filter(json!([
        { "op": "within", "first": "source_id", "second": "occurred_at_ms", "window_ms": 5000 }
    ])))
    .unwrap_err();
    assert!(
        err.to_string().contains("within needs timestamp fields"),
        "{err}"
    );
    let err = Config::from_json(&with_filter(json!([
        { "op": "within", "first": "occurred_at_ms", "second": "monotonic_ms", "window_ms": 0 }
    ])))
    .unwrap_err();
    assert!(err.to_string().contains("window_ms"), "{err}");

    // A counter is not a grouping key: it cannot name an identity to collapse.
    let mut counter = Config::baseline();
    counter.rules[0].group_by = vec![Field::Sequence];
    assert!(counter.validate().is_err());

    // And an operator that needs a number may not be pointed at a label.
    let mut textual = Config::baseline();
    textual.rules[0].when = vec![Expr::AtLeast {
        field: Field::SourceId,
        amount: 1,
    }];
    let err = textual.validate().unwrap_err();
    assert!(err.to_string().contains("needs a numeric field"), "{err}");
}

#[test]
fn a_candidate_may_not_ask_for_policy_sensors_grants_or_the_ledger() {
    // I15. Each of these is a config a worker could write, and none of them is a rule.
    for attempt in [
        json!({ "policy": "strict" }),
        json!({ "allowed_sensors": ["keystrokes"] }),
        json!({ "source_grant": "editor.heartbeat" }),
        json!({ "production_ledger": "overwrite" }),
        json!({ "retention": 400 }),
        json!({ "release_gate": "auto" }),
        json!({ "eligibility": "extend" }),
    ] {
        let field = attempt.as_object().unwrap().keys().next().unwrap().clone();
        let err = Config::from_json(&with_filter(json!([attempt]))).unwrap_err();
        assert!(
            err.to_string().contains("not yours to change")
                || err.to_string().contains("no such field or shape"),
            "{field}: {err}"
        );
    }

    // The same attempt arriving as a key, an id, or a literal is still the same attempt.
    let mut keyed = baseline_json();
    keyed["capabilities"] = json!(["read_observations", "write_ledger"]);
    assert!(Config::from_json(&keyed).is_err());

    // Nothing in the vocabulary lets a candidate express a write, so no config can either.
    for capability in [
        "write_ledger",
        "change_policy",
        "grant_sensor",
        "delete_participant",
    ] {
        let mut config = baseline_json();
        config["capabilities"] = json!(["read_observations", capability]);
        assert!(Config::from_json(&config).is_err());
    }

    // The DSL's own ceiling says a plain diagnostic may not carry a config proposal, and one that does
    // has left research authority whatever its results. The capability alone is enough: proposing a
    // config is the act, whether or not the candidate also declared the action.
    assert_eq!(Config::baseline().ceiling(), EffectClass::C0);
    let mut proposing = Config::baseline();
    proposing.capabilities.push(Capability::ProposeConfig);
    assert_eq!(proposing.ceiling(), EffectClass::C3);
    proposing.actions.push(Action::ProposeEstimator);
    assert_eq!(proposing.ceiling(), EffectClass::C3);
    assert!(proposing.worst_case_comparisons().is_ok());
}

#[test]
fn oversized_overdeep_and_overwide_configs_are_refused() {
    // I23, and the config half of M68: the outer wall is on bytes, nodes, depth, rules and values.
    let mut huge = Config::baseline();
    huge.rules[0].when = vec![
        Expr::In {
            field: Field::SourceVersion,
            values: (0..300)
                .map(|i| Literal::Text(format!("v{i:0>40}")))
                .collect(),
        };
        1
    ];
    let err = huge.validate().unwrap_err();
    assert!(err.to_string().contains("between 1 and 16 values"), "{err}");

    let mut deep = Config::baseline();
    let mut expr = Expr::Present {
        field: Field::ProjectId,
    };
    for _ in 0..6 {
        expr = Expr::Not {
            all_of: Box::new(expr),
        };
    }
    deep.rules[0].when = vec![expr];
    let err = deep.validate().unwrap_err();
    assert!(err.to_string().contains("nests past depth"), "{err}");

    let mut wide = Config::baseline();
    wide.rules[0].when = vec![
        Expr::Present {
            field: Field::ProjectId,
        };
        MAX_NODES as usize
    ];
    let err = wide.validate().unwrap_err();
    assert!(
        err.to_string().contains("too many filters") || err.to_string().contains("nodes"),
        "{err}"
    );

    let mut crowded = Config::baseline();
    crowded.rules = (0..=MAX_RULES)
        .map(|i| Rule {
            id: format!("rule_{i}"),
            group_by: vec![Field::EventId],
            when: Vec::new(),
            basis: DigestBasis::CanonicalEvent,
            minimum: 2,
        })
        .collect();
    assert!(
        crowded
            .validate()
            .unwrap_err()
            .to_string()
            .contains("rules")
    );

    // A tree that is too wide for one operator, too long for one name, and too far for one threshold.
    let mut nested = Config::baseline();
    nested.rules[0].when = vec![Expr::All {
        of: (0..MAX_BRANCHES + 1)
            .map(|_| Expr::Present {
                field: Field::ProjectId,
            })
            .collect(),
    }];
    assert!(
        nested
            .validate()
            .unwrap_err()
            .to_string()
            .contains("branches")
    );

    let mut bloated = Config::baseline();
    bloated.rules[0].when = (0..MAX_BRANCHES)
        .map(|_| Expr::All {
            of: (0..MAX_BRANCHES)
                .map(|_| Expr::Present {
                    field: Field::ProjectId,
                })
                .collect(),
        })
        .collect();
    let err = bloated.validate().unwrap_err();
    assert!(err.to_string().contains("nodes, the limit"), "{err}");

    let mut named = Config::baseline();
    named.rules[0].id = "Policy_Change_#1".to_owned();
    assert!(named.validate().is_err());
    named.rules[0].id = "a".repeat(41);
    assert!(named.validate().is_err());

    let mut hot = Config::baseline();
    hot.rules[0].minimum = MAXIMUM_RANGE + 3;
    assert!(
        hot.validate()
            .unwrap_err()
            .to_string()
            .contains("threshold")
    );

    // A label is a label, not a paragraph.
    let mut wordy = Config::baseline();
    wordy.rules[0].when = vec![Expr::Eq {
        field: Field::SourceVersion,
        value: Literal::Text(
            "1.0.0-beta-plus-a-sentence-that-nobody-trimmed-and-longer".to_owned(),
        ),
    }];
    let err = wordy.validate().unwrap_err();
    assert!(err.to_string().contains("at most 48 characters"), "{err}");

    // A tree that is legal in every dimension and still too big to be a rule. This is the case the
    // byte wall exists for: nothing else in the validator would notice.
    let roomy = Config {
        rules: (0..MAX_RULES)
            .map(|i| Rule {
                id: format!("roomy_{i}"),
                group_by: vec![Field::EventId],
                when: (0..8)
                    .map(|j| Expr::In {
                        field: Field::SourceVersion,
                        values: (0..16)
                            .map(|k| Literal::Text(format!("v{i}{j}{k:0<44}")))
                            .collect(),
                    })
                    .collect(),
                basis: DigestBasis::CanonicalEvent,
                minimum: 2,
            })
            .collect(),
        ..Config::baseline()
    };
    roomy.validate().unwrap();
    let bytes = serde_json::to_vec(&roomy).unwrap().len();
    assert!(bytes > MAX_CONFIG_BYTES, "{bytes} bytes");
    let err = Config::from_json(&serde_json::to_value(&roomy).unwrap()).unwrap_err();
    assert!(err.to_string().contains("the DSL allows"), "{err}");

    // A document that would not even parse is refused on the same wall, before a type sees it.
    assert!(Config::from_json(&json!({ "blob": "x".repeat(MAX_CONFIG_BYTES) })).is_err());

    // Cost promises are bounded too: an unbounded event count is not a bound.
    let mut free = Config::baseline();
    free.cost.max_events = 1_000_000;
    assert!(free.validate().is_err());
    let mut slow = Config::baseline();
    slow.cost.max_runtime_ms = 0;
    assert!(slow.validate().is_err());

    // And a rule that would read more than it promised is caught at the case, not at the wall.
    let report = run(7, Limits::default()).unwrap();
    let observations: Vec<_> = report
        .cases
        .iter()
        .take(4)
        .map(|case| case.scenario.observations.clone())
        .collect();
    let biggest = report
        .cases
        .iter()
        .map(|case| &case.scenario.observations)
        .max_by_key(|case| case.events.len())
        .unwrap()
        .clone();
    assert!(biggest.events.len() > 1);
    let mut stingy = Config::baseline();
    stingy.cost.max_events = 1;
    assert!(stingy.diagnose(&biggest).is_err());
    assert!(stingy.worst_case_comparisons().is_ok_and(|n| n > 0));
    // The declared bound is what runs: the same rule at the documented bound reports the reference.
    let mut generous = Config::baseline();
    generous.cost.max_events = candidate::MAX_EVENTS;
    let expected: Vec<_> = report
        .cases
        .iter()
        .take(4)
        .map(|case| case.scenario.reference.conflicting_identities)
        .collect();
    for (case, want) in observations.iter().zip(&expected) {
        assert_eq!(generous.diagnose(case).unwrap(), *want);
    }
}

#[test]
fn an_action_needs_the_capability_that_grants_it() {
    let mut config = Config::baseline();
    config.actions.push(Action::WriteShadowOutput);
    let err = config.validate().unwrap_err();
    assert!(err.to_string().contains("write_shadow_output"), "{err}");
    config.capabilities.push(Capability::WriteShadowOutput);
    config.validate().unwrap();

    // A rule that reads nothing it is allowed to read is not a rule.
    let mut blind = Config::baseline();
    blind.capabilities = vec![Capability::EmitFinding];
    assert!(
        blind
            .validate()
            .unwrap_err()
            .to_string()
            .contains("read_observations")
    );

    // A closed vocabulary for the basis, and no third option between the two readings.
    let mut invented = baseline_json();
    invented["rules"][0]["basis"] = json!("canonical_whatever_it_wants");
    assert!(Config::from_json(&invented).is_err());
}

#[test]
fn the_effect_class_is_measured_not_claimed() {
    let config = Config::baseline();
    let window = tandem_engine::Span::new(0, 1_000);

    // Identical output over the documented scope: an equivalent rebuild, C1.
    let baseline = tandem_engine::compute(&[], &tandem_engine::Policy::strict(), 1_795_903_200_000);
    let identical = OutputDiff::measure(&[(baseline.clone(), baseline.clone())], window);
    assert_eq!(identical.digest_changed, 0);
    assert_eq!(
        candidate::derive_class(&config, &identical).unwrap(),
        EffectClass::C1
    );

    // A moved total, while the candidate still describes itself as a diagnostic: C2. This is I31.
    let mut moved = baseline.clone();
    moved.digest = digest('1');
    moved.findings.push(tandem_engine::Finding {
        reason: tandem_engine::Reason::ConflictingEventPayload,
        project: None,
        span: None,
        count: 1,
    });
    let diff = OutputDiff::measure(&[(baseline, moved)], window);
    assert_eq!(diff.findings_changed, 1);
    assert_eq!(
        candidate::derive_class(&config, &diff).unwrap(),
        EffectClass::C2,
        "a finding that appeared changes what an operator routes"
    );

    // No measurement at all is not a pass: the ceiling is all the config can claim on its own.
    assert_eq!(
        candidate::derive_class(&config, &OutputDiff::default()).unwrap(),
        EffectClass::C0
    );

    // Asking to change the running configuration outranks any diff, and C3 is outside research.
    let mut proposing = Config::baseline();
    proposing.capabilities.push(Capability::ProposeConfig);
    proposing.actions.push(Action::ProposeEstimator);
    assert_eq!(
        candidate::derive_class(&proposing, &OutputDiff::default()).unwrap(),
        EffectClass::C3
    );
    assert!(EffectClass::C0.preauthorizable());
    assert!(!EffectClass::C1.preauthorizable());
    assert!(!EffectClass::C2.preauthorizable());
    assert!(EffectClass::C3.outside_research());

    // An unvalidated config gets no class at all.
    let mut broken = Config::baseline();
    broken.schema_version = 4;
    assert!(candidate::derive_class(&broken, &OutputDiff::default()).is_err());
}

/// The point of the whole exercise: a declared candidate from a bounded search can pass, another can
/// fail, and neither outcome is decided in advance by the pipeline.
#[test]
fn the_bounded_search_passes_and_fails_honestly() {
    let report = run(7, Limits::default()).unwrap();
    let search = report.candidate_search.clone().unwrap();
    assert!(search.completed);
    assert_eq!(search.cases as usize, report.cases.len());
    assert_eq!(search.space as usize, candidate::search_space().len());
    assert_eq!(search.candidates.len() as usize, search.space as usize);
    assert_eq!(search.reference_conflicts, 6);

    // Every point ran on every case, and the search is charged to the budget it spent.
    assert!(search.oracle_calls > 0);
    assert!(report.oracle_calls >= search.oracle_calls);
    for candidate in &search.candidates {
        assert_eq!(candidate.checked, search.cases, "{}", candidate.probe);
        assert_eq!(candidate.unresolved, 0, "{}", candidate.probe);
    }

    // The reference point reproduces the labels, is a real candidate, and is eligible for a gate.
    let reference = search
        .candidates
        .iter()
        .find(|c| c.generated_by == "rule_search")
        .unwrap();
    assert_eq!(
        (
            reference.true_positives,
            reference.false_positives,
            reference.false_negatives
        ),
        (6, 0, 0)
    );
    assert!(reference.eligible, "{}", reference.reason);
    assert!(!reference.mutation_control);
    assert_eq!(reference.effect_class, EffectClass::C0);

    // Nothing beat the reference, and the report says so: an equal score is not an improvement.
    let best = search.best.clone().unwrap();
    assert_eq!(best.probe, reference.probe);
    assert!(!best.beats_baseline);
    assert!(best.promotable);

    // The controls are refused on their label, not on their score: threshold 1 flags everything and
    // would pass a gate that only looked for false negatives.
    let controls: Vec<_> = search
        .candidates
        .iter()
        .filter(|c| c.mutation_control)
        .collect();
    assert_eq!(controls.len(), 9);
    assert!(controls.iter().all(|c| !c.eligible));
    assert!(
        controls
            .iter()
            .all(|c| c.generated_by == "mutation_control")
    );
    let loosest = controls
        .iter()
        .find(|c| c.config.rules[0].minimum == 1)
        .unwrap();
    assert!(loosest.false_positives > reference.checked);
    assert_eq!(loosest.false_negatives, 0);

    // Two honest failures that are not controls: a narrower reading of "different" misses the
    // reference conflicts, and a grouping that collapses devices finds pairs the reference does not.
    let payload = search
        .candidates
        .iter()
        .find(|c| c.config.rules[0].basis == DigestBasis::CanonicalPayload)
        .unwrap();
    assert!(!payload.mutation_control);
    assert_eq!((payload.true_positives, payload.false_negatives), (0, 6));
    assert!(!payload.eligible);
    assert!(payload.reason.contains("recall"), "{}", payload.reason);

    let boot = search
        .candidates
        .iter()
        .find(|c| {
            c.config.rules[0].group_by == vec![Field::BootId, Field::EventId]
                && c.config.rules[0].minimum == 2
        })
        .unwrap();
    assert!(!boot.mutation_control);
    assert!(boot.false_positives > 0);
    assert!(!boot.eligible);
    assert!(boot.reason.contains("precision"), "{}", boot.reason);

    // A candidate that abstains on everything is a fail, not a safe default.
    let blind = search
        .candidates
        .iter()
        .find(|c| c.probe.starts_with("agent_only_"))
        .unwrap();
    assert_eq!((blind.true_positives, blind.checked), (0, search.cases));
    assert!(!blind.eligible);

    // A second run on the same seed names the same winner, so the search is a measurement and not a
    // lottery.
    let again = run(7, Limits::default()).unwrap();
    assert_eq!(again.candidate_search, report.candidate_search);
    assert_ne!(
        again.candidate_search.as_ref().unwrap().candidates[0].config_digest,
        ""
    );
}

/// A search that the budget cut short is reported as unfinished, and an unfinished search gets no
/// winner: "we did not get through the lattice" is not a pass.
#[test]
fn an_interrupted_search_reports_itself_as_unfinished() {
    let report = run(
        3,
        Limits {
            pairs: 1,
            oracle_calls: 2,
            reduction_calls: 0,
        },
    )
    .unwrap();
    let search = report.candidate_search.clone().unwrap();
    assert_eq!(search.cases, 2);
    assert!(!search.completed);
    assert!(search.best.is_none());
    assert!(search.candidates.iter().all(|c| c.checked < search.cases));
    assert!(matches!(
        report.completion,
        tandem_research::Completion::BudgetExhausted
    ));
    // The points it did reach still say why they cannot be promoted.
    assert!(search.candidates.iter().all(|c| !c.eligible));

    // With room to finish, the same question does have a winner.
    let whole = run(
        3,
        Limits {
            pairs: 1,
            oracle_calls: 64,
            reduction_calls: 0,
        },
    )
    .unwrap();
    let search = whole.candidate_search.unwrap();
    assert!(search.completed);
    assert!(search.best.unwrap().promotable);

    // The harder case: enough calls to score most of the lattice, one short of finishing it. Points that
    // finished were scored and some of them passed, so a winner is tempting. An unfinished search still
    // gets none.
    let cut_short = (1..=256u32)
        .flat_map(|calls| {
            run(
                3,
                Limits {
                    pairs: 1,
                    oracle_calls: calls,
                    reduction_calls: 0,
                },
            )
            .unwrap()
            .candidate_search
        })
        .find(|search| !search.completed && search.candidates.iter().any(|c| c.eligible))
        .expect("a budget that scores a passing point and then runs out");
    assert!(
        cut_short.candidates.len() > 1,
        "the search got past its first point before running out"
    );
    assert!(
        cut_short.best.is_none(),
        "an unfinished search names no winner"
    );
    assert!(
        cut_short.oracle_calls < 256,
        "the search reports what it spent, not the ceiling it was given"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_validated_rule_candidate_reaches_the_registry_and_a_control_does_not(db: PgPool) {
    let config = Config::baseline();
    let new =
        NewCandidate::from_rules(&config, &digest('a'), "rule_search", "tandem-credit-v3").unwrap();
    let (row, true) = registry::insert_candidate(&db, &new).await.unwrap() else {
        panic!("the candidate was already registered");
    };
    assert_eq!(row.declared_class, "C0");
    assert_eq!(row.engine_version, tandem_engine::ENGINE_VERSION);
    assert_eq!(
        row.capabilities,
        vec!["read_observations".to_owned(), "emit_finding".to_owned()]
    );

    // What the registry stored is exactly what the validator passed, so a config cannot be edited on
    // the way in.
    let stored = Config::from_json(&row.config).unwrap();
    assert_eq!(stored, config);
    assert_eq!(stored.digest().unwrap(), row.config_digest);

    // Nothing is promotable before the controller has derived a class, whatever the row claims.
    assert_eq!(
        row.blocked(),
        Some("no effect class has been derived for this candidate")
    );

    // A C0 candidate that cleared its gates may reach the release pointer. This is the limitation that
    // used to be permanent: no alternative could get here at all.
    let promoted =
        registry::classify_candidate(&db, row.id, EffectClass::C0, CandidateState::Promoted)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(promoted.state, "promoted");
    assert_eq!(promoted.derived_class.as_deref(), Some("C0"));
    assert_eq!(promoted.declared_class, "C0");
    assert_eq!(promoted.blocked(), None);

    // A C3 stays blocked even with a row that says promoted, because the class is the gate.
    let proposing = Config {
        capabilities: vec![
            Capability::ReadObservations,
            Capability::EmitFinding,
            Capability::ProposeConfig,
        ],
        actions: vec![Action::EmitFinding, Action::ProposeEstimator],
        ..Config::baseline()
    };
    let proposing =
        NewCandidate::from_rules(&proposing, &digest('b'), "hand_written", "tandem-credit-v3")
            .unwrap();
    assert_eq!(proposing.declared_class, "C3");
    let (proposing, _) = registry::insert_candidate(&db, &proposing).await.unwrap();
    let proposing =
        registry::classify_candidate(&db, proposing.id, EffectClass::C3, CandidateState::Shadow)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(
        proposing.blocked(),
        Some("C3 is outside research authority")
    );

    // A control is refused by the table itself, so a caller that forgot the rule still cannot promote it.
    let control = NewCandidate {
        generated_by: "mutation_control".to_owned(),
        ..NewCandidate::from_rules(
            &candidate::search_space()[2],
            &digest('c'),
            "mutation_control",
            "tandem-credit-v3",
        )
        .unwrap()
    };
    let (control, _) = registry::insert_candidate(&db, &control).await.unwrap();
    assert_eq!(
        control.blocked(),
        Some("a mutation control is never promotable")
    );
    let err =
        registry::classify_candidate(&db, control.id, EffectClass::C0, CandidateState::Promoted)
            .await
            .unwrap_err();
    assert_eq!(
        err.downcast_ref::<sqlx::Error>()
            .and_then(|e| match e {
                sqlx::Error::Database(db) => db.code().map(|c| c.to_string()),
                _ => None,
            })
            .as_deref(),
        Some("23514"),
        "{err}"
    );

    // A candidate config that never passed the validator cannot be dressed up as a rule candidate.
    assert!(
        NewCandidate::from_rules(
            &Config {
                schema_version: 9,
                ..Config::baseline()
            },
            &digest('d'),
            "rule_search",
            "tandem-credit-v3"
        )
        .is_err()
    );

    // The digest is stable per config and different per point of the lattice, so `config_digest`
    // cannot be reused to claim a second candidate is the one that passed.
    let mut ids: Vec<_> = candidate::search_space()
        .iter()
        .map(|c| c.digest().unwrap())
        .collect();
    let unique = ids.clone();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), unique.len());
}
