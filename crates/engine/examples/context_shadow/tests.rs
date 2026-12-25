// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use guard::{Reason, guard, resolve};
use tandem_engine::{Conflict, input_digest};
use tandem_events::generated_source;

#[test]
fn reproduce_fixed_cases_and_test_fresh_durations() {
    for durations in [FIXED.to_vec(), varied()] {
        let n = durations.len() as i64;
        let ms = durations.iter().sum::<i64>() * 1000;
        let report = batch(&durations);
        let [base, generic, target, guarded] = report.metrics;
        assert_eq!(report.added[&Surface::Research], ms);
        assert_eq!(report.added[&Surface::Review], ms);
        assert_eq!(report.coverage[&Reason::MissingBinding], 2 * ms);
        assert_eq!(base.correct, 250_000 * n + 2 * ms);
        assert_eq!(base.missed, 5 * ms);
        assert_eq!(generic.wrong, ms);
        assert_eq!(generic.outside, ms + 15_000 * n);
        assert_eq!(target.outside, 15_000 * n);
        assert_eq!(
            guarded,
            Metrics {
                correct: base.correct + 2 * ms,
                missed: 3 * ms,
                outside: 0,
                wrong: 0
            }
        );
        assert_eq!(target.correct, guarded.correct);
        assert_eq!(generic.correct, guarded.correct);
    }
}

#[test]
fn no_observation_distinguishes_quiet_reading_from_away() {
    let (a, b, c, d) = fixture(Quiet, 25);
    let (e, f, g, h) = fixture(Away, 25);
    assert_eq!((a.0, b.0, c, d), (e.0, f.0, g, h));
    assert_ne!(truth(Quiet, 25), truth(Away, 25));
}

#[test]
fn no_extrapolation_across_veto_dropped_input_or_focus_change() {
    let (_, _, b, s) = fixture(FinalRead, 35);
    for (evidence, reason) in [
        (Evidence::Interrupted, Reason::Interrupted),
        (Evidence::Unavailable, Reason::Unavailable),
    ] {
        let gap = Sample {
            occurrence: 2,
            ..sample(Span::new(89_711, 93_513), evidence)
        };
        let mask = resolve(Some(1), WINDOW, &[b], &[s, gap]).unwrap();
        assert_eq!(
            mask,
            resolve(Some(1), WINDOW, &[b, b], &[gap, s, gap, s]).unwrap()
        );
        assert_eq!(mask.coverage_ms[&reason], 3802);
        assert_eq!(
            mask.support.iter().map(|x| x.0).collect::<Vec<_>>(),
            [
                Span::new(DAY + 85_000, DAY + 89_711),
                Span::new(DAY + 93_513, DAY + 120_000)
            ]
        );
    }
    let ended = Binding {
        monotonic: Span::new(0, 100_000),
        ..b
    };
    let drift = Sample {
        utc_end: s.utc_end + 1,
        ..s
    };
    for (b, s) in [
        (ended, s),
        (b, drift),
        (
            b,
            Sample {
                monotonic: Span::new(i64::MIN, i64::MAX),
                ..s
            },
        ),
    ] {
        assert_eq!(
            resolve(Some(1), WINDOW, &[b], &[s]),
            Err(Reason::InvalidClock)
        );
    }
    let cutoff = Span::new(DAY, s.utc_end - 1);
    assert_eq!(
        resolve(Some(1), cutoff, &[b], &[s]),
        Err(Reason::InvalidClock)
    );
}

#[test]
fn authorization_before_dedup_and_bounded_input() {
    let (_, _, b, s) = fixture(FinalRead, 10);
    let deleted = resolve(None, WINDOW, &[b], &[s]).unwrap();
    assert_eq!(deleted, guard::Mask::default());
    assert_eq!(deleted, resolve(Some(2), WINDOW, &[b], &[s]).unwrap());
    let conflicting = Sample {
        evidence: Evidence::Unavailable,
        ..s
    };
    assert_eq!(
        resolve(Some(1), WINDOW, &[b], &[s, conflicting]),
        Err(Reason::Conflict)
    );
    let overflow: Vec<_> = (0..=guard::LIMIT)
        .map(|i| Sample {
            occurrence: i as u32,
            ..s
        })
        .collect();
    assert_eq!(
        resolve(Some(1), WINDOW, &[b], &overflow),
        Err(Reason::Capacity)
    );
    assert_eq!(resolve(Some(2), WINDOW, &[], &overflow).unwrap(), deleted);
    let restarted = Sample {
        epoch: Epoch {
            boot: Uuid::from_u128(42),
            ..EPOCH
        },
        ..s
    };
    let lost = resolve(Some(1), WINDOW, &[b], &[restarted]).unwrap();
    assert!(lost.support.is_empty() && lost.coverage_ms.contains_key(&Reason::WrongSession));
    let stale = Sample { version: 2, ..s };
    assert!(
        resolve(Some(1), WINDOW, &[b], &[stale])
            .unwrap()
            .support
            .is_empty()
    );
}

#[test]
fn simultaneous_devices_projects_and_tasks_share_one_clock() {
    let (_, _, b, s) = fixture(FinalRead, 20);
    let switched = Epoch {
        instance: 2,
        ..EPOCH
    };
    let both = resolve(
        Some(1),
        WINDOW,
        &[
            b,
            Binding {
                epoch: switched,
                ..b
            },
        ],
        &[
            s,
            Sample {
                epoch: switched,
                ..s
            },
        ],
    )
    .unwrap();
    assert_eq!(both.coverage_ms[&Reason::Conflict], 20_000);
    assert!(both.support.is_empty());
    let device = Epoch {
        device: Uuid::from_u128(33),
        ..EPOCH
    };
    for evidence in [
        Evidence::Unavailable,
        Evidence::Interrupted,
        Evidence::Unbound,
    ] {
        let other = Binding { epoch: device, ..b };
        let gap = Sample {
            epoch: device,
            evidence,
            ..s
        };
        assert_eq!(
            resolve(Some(1), WINDOW, &[b, other], &[gap, s]),
            resolve(Some(1), WINDOW, &[b], &[s])
        );
    }
    for scope in [
        REVIEW,
        Scope {
            project: B,
            ..REVIEW
        },
        Scope {
            task: Some(2),
            ..REVIEW
        },
    ] {
        let other = Binding {
            epoch: device,
            scope: Some(scope),
            ..b
        };
        let overlap = Sample {
            epoch: device,
            ..sample(Span::new(95_000, 115_000), Evidence::Measured(scope))
        };
        let m = resolve(Some(1), WINDOW, &[b, other], &[s, overlap]).unwrap();
        assert_eq!(
            m,
            resolve(Some(1), WINDOW, &[other, b], &[overlap, s, s]).unwrap()
        );
        let ms: i64 = m.support.iter().map(|x| x.0.len()).sum();
        assert_eq!(ms, if scope == REVIEW { 30_000 } else { 20_000 });
        if scope != REVIEW {
            assert_eq!(m.coverage_ms[&Reason::Conflict], 10_000);
        }
    }
}

#[test]
fn configured_native_times_are_reserved_even_for_a_different_project() {
    let p = Policy::strict_v5();
    let (_, _, b, s) = fixture(FinalRead, 20);
    for case in [FinalRead, Parallel] {
        let (_, trace, _, _) = fixture(case, 20);
        let mut m = resolve(Some(1), WINDOW, &[b], &[s]).unwrap();
        let base = compute(&trace.0, &p, END);
        let mut next = trace.0;
        next.extend(m.candidate_events());
        let candidate = compute(&next, &p, END);
        assert!(guard(&base, &candidate, &mut m).is_empty());
        assert_eq!(
            m.coverage_ms[&if case == Parallel {
                Reason::Conflict
            } else {
                Reason::AlreadyCounted
            }],
            20_000
        );
    }
}

#[test]
fn native_locks_pause_and_sleep_cannot_be_filled() {
    let p = Policy::strict_v5();
    for state in ["lock", "pause", "suspend"] {
        let (mut trace, _, b, s) = fixture(FinalRead, 20);
        trace.push(
            85_000,
            A,
            "device",
            "presence.change",
            None,
            json!({"state":state}),
        );
        let base = compute(&trace.0, &p, END);
        let mut m = resolve(Some(1), WINDOW, &[b], &[s]).unwrap();
        trace.0.extend(m.candidate_events());
        assert!(guard(&base, &compute(&trace.0, &p, END), &mut m).is_empty());
    }
}

#[test]
fn clipping_keeps_original_weight_origin_and_checks_candidate_task() {
    let p = Policy::strict_v5();
    let (trace, _, b, s) = fixture(FinalRead, 20);
    let mut base = compute(&trace.0, &p, END);
    let window = Span::new(DAY + 85_001, END);
    let mut m = resolve(Some(1), window, &[b], &[s]).unwrap();
    let mut q = compute(&m.candidate_events(), &p, END);
    let c = &mut q.spans[0];
    c.span.start -= 1;
    c.weight_ppm = 333_333;
    base.conflicts.push(Conflict {
        span: Span::new(DAY + 85_010, DAY + 85_014),
        projects: vec![A, B],
    });
    let expected = c.credit_ms(window) - c.credit_ms(base.conflicts[0].span);
    let parts = guard(&base, &q, &mut m.clone());
    assert_eq!(parts.len(), 2);
    assert_eq!(parts.iter().map(|a| a.ms).sum::<i64>(), expected);
    q.spans[0].task = Some("other".to_string());
    assert!(guard(&base, &q, &mut m).is_empty());
}

#[test]
fn no_production_event_or_sensitive_payload_from_generated_context() {
    let (trace, _, b, s) = fixture(FinalRead, 40);
    let pin = input_digest(&trace.0, END);
    let mut m = resolve(Some(1), WINDOW, &[b], &[s]).unwrap();
    let events = m.candidate_events();
    assert_eq!(events.len(), 2);
    for e in &events {
        let env = &e.envelope;
        assert_eq!(generated_source(env.source_id.as_str()), Some("fixture"));
        assert_eq!(env.duration_ms, Some(20_000));
        assert_eq!(
            env.payload,
            json!({"surface":"ai_chat","activity":"evaluate"})
        );
    }
    let p = Policy::strict_v5();
    let base = compute(&trace.0, &p, END);
    let mut next = trace.0.clone();
    next.extend(events);
    let q = compute(&next, &p, END);
    assert_eq!(
        guard(&base, &q, &mut m).iter().map(|a| a.ms).sum::<i64>(),
        40_000
    );
    assert_eq!(pin, input_digest(&trace.0, END));
    assert_eq!(base, compute(&trace.0, &p, END));
    assert_eq!(base.agent_wall, q.agent_wall);
}

#[test]
fn an_incorrect_authoritative_binding_is_a_real_limit() {
    let (trace, _, b, s) = fixture(FinalRead, 20);
    let wrong = Scope {
        project: B,
        ..REVIEW
    };
    let suspect = Sample {
        evidence: Evidence::Measured(wrong),
        ..s
    };
    assert!(
        resolve(Some(1), WINDOW, &[b], &[suspect])
            .unwrap()
            .support
            .is_empty()
    );
    // If BOTH the resolver and the adapter lie in the same way the guard cannot tell.
    let mut mask = resolve(Some(1), WINDOW, &[binding(wrong)], &[suspect]).unwrap();
    let p = Policy::strict_v5();
    let base = compute(&trace.0, &p, END);
    let q = compute(&mask.candidate_events(), &p, END);
    let mut m = Metrics::default();
    let added = guard(&base, &q, &mut mask);
    m.record(
        &truth(FinalRead, 20),
        &added
            .iter()
            .map(|a| (a.part, a.scope.project))
            .collect::<Vec<_>>(),
    );
    assert_eq!(m.wrong, 20_000);
}

#[test]
fn a_dropped_sample_stays_empty_even_when_native_bridges_it() {
    let (trace, _, binding, _) = fixture(FinalRead, 20);
    let support = Evidence::Measured(REVIEW);
    let left = sample(Span::new(85_000, 94_123), support);
    let right = Sample {
        occurrence: 2,
        ..sample(Span::new(95_235, 105_000), support)
    };
    let policy = Policy::strict_v5();
    let base = compute(&trace.0, &policy, END);
    let gap = Span::new(left.utc_end, DAY + right.monotonic.start);
    let replay = |samples: &[Sample]| {
        let mut mask = resolve(Some(1), WINDOW, &[binding], samples).unwrap();
        let mut events = trace.0.clone();
        events.extend(mask.candidate_events());
        let q = compute(&events, &policy, END);
        assert_eq!(q.totals(None, gap).credit_ms, gap.len());
        let additions = guard(&base, &q, &mut mask);
        assert!(additions.iter().all(|a| a.part.clip(gap).is_none()));
        assert_eq!(
            additions.iter().map(|a| a.ms).sum::<i64>(),
            20_000 - gap.len()
        );
        additions
    };
    assert_eq!(replay(&[left, right]), replay(&[right, left, right]));
}
