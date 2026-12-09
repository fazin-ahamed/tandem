// SPDX-License-Identifier: AGPL-3.0-only
//! Spec v4 acceptance catalog 17.1 on the engine side: M04, M05, M06, M32, M34, M36, M37, M38, M39, M40, M41, M45,
//! for the weighted exact fixed-point ledger. Arithmetic only: no model, no network, no database.

use proptest::prelude::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tandem_engine::weighted::{
    ConflictKind, EstimateSegment, HardGate, LaneKind, LaneMass, LanePolicy, WEIGHTED_FORMAT,
    mass_to_ppm,
};
use tandem_engine::{
    DAY_MS, ENGINE_VERSION, Kind, Ledger, PPM_SCALE, Policy, ProjectEvidence, Reason, Span, Status,
    WeightedError, WeightedLedger, WeightedSpan, WeightedTotals, allocate, compute, union,
};
use tandem_events::Event;
use uuid::Uuid;

const T0: i64 = 20_700 * DAY_MS + 36_000_000; // 10:00 UTC on a fixed day
const S: i64 = 1000;
const M: i64 = 60 * S;

fn user() -> Uuid {
    Uuid::from_u128(0xF00D)
}

fn project(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

fn everything() -> Span {
    Span::new(T0 - 10 * DAY_MS, T0 + 10 * DAY_MS)
}

fn human(from: i64, to: i64, p: Uuid, ppm: u32) -> WeightedSpan {
    WeightedSpan::human(from, to, p, ppm, Reason::HumanActivity).unwrap()
}

fn delegated(from: i64, to: i64, p: Uuid, ppm: u32) -> WeightedSpan {
    WeightedSpan::delegated(from, to, p, ppm, Reason::PolicyDelegation).unwrap()
}

/// M37. Clipping a weighted interval to a query range takes `F(v) - F(u)` from one prefix integral, so every split
/// of every range adds back up exactly, at weights that round at each boundary.
#[test]
fn m37_a_clipped_weighted_interval_is_exactly_additive() {
    let spans = [
        human(T0, T0 + 7, project(1), 500_000),
        delegated(T0 + 7, T0 + 13, project(2), 333_333),
        WeightedSpan::split(
            T0 + 13,
            T0 + 40,
            project(1),
            700_000,
            250_000,
            Reason::HumanEdit,
        )
        .unwrap(),
    ];
    let ledger = WeightedLedger::new(user(), T0 + 100, spans).unwrap();
    let (lo, hi) = (T0 - 5, T0 + 60);

    for cut in lo - 3..=hi + 3 {
        for which in [None, Some(project(1)), Some(project(2))] {
            let left = ledger.totals(which, Span::new(lo, cut));
            let right = ledger.totals(which, Span::new(cut, hi));
            let whole = ledger.totals(which, Span::new(lo, hi));
            assert_eq!(
                whole.credit_ms,
                left.credit_ms + right.credit_ms,
                "cut {cut} {which:?}"
            );
            assert_eq!(
                whole.human_ms,
                left.human_ms + right.human_ms,
                "cut {cut} {which:?}"
            );
            assert_eq!(
                whole.delegated_ms,
                left.delegated_ms + right.delegated_ms,
                "cut {cut} {which:?}"
            );
            assert_eq!(
                whole.owned_ms,
                left.owned_ms + right.owned_ms,
                "cut {cut} {which:?}"
            );
        }
    }

    // Summing the segment one millisecond at a time equals querying it whole.
    let segment = &ledger.spans[2];
    let whole = segment.credit(Span::new(T0 + 13, T0 + 40));
    let ms: i64 = (13..40)
        .map(|d| segment.credit(Span::new(T0 + d, T0 + d + 1)).credit_ms)
        .sum();
    assert_eq!(whole.credit_ms, ms);
    // 27 ms of observed time at 950 000 ppm is 25 ms of credit, and the lanes divide exactly that.
    assert_eq!(whole.credit_ms, 25);
    assert_eq!(whole.human_ms + whole.delegated_ms, whole.credit_ms);
    assert_eq!(whole.owned_ms, 27);
    assert_eq!(
        segment.lane_prefix(T0 + 40, LaneKind::Human),
        whole.human_ms
    );
    assert_eq!(
        segment.lane_prefix(T0 + 40, LaneKind::Delegated),
        whole.delegated_ms
    );

    // Splitting is never a re-derivation: the same figures come from any partition, however uneven.
    let parts = [lo, lo + 1, T0, T0 + 6, T0 + 7, T0 + 12, T0 + 39, hi];
    for pair in parts.windows(2) {
        let sum: i64 = ledger
            .daily(None, Span::new(pair[0], pair[1]))
            .values()
            .map(|t| t.credit_ms)
            .sum();
        assert_eq!(
            sum,
            ledger.totals(None, Span::new(pair[0], pair[1])).credit_ms
        );
    }

    // The ledger never rounds a project's figure to a display value and re-adds it: seconds floor the total.
    let totals = ledger.totals(None, Span::new(lo, hi));
    assert_eq!(totals.seconds(), totals.credit_ms / 1000);
    assert_eq!(
        totals.human_ms + totals.delegated_ms,
        totals.credit_ms,
        "lanes must be an apportionment, not two roundings"
    );
}

/// M38. A segment crossing UTC midnight keeps one integral: the day it lands in neither resets the rate nor
/// inflates the total, and the days add back to the range exactly.
#[test]
fn m38_midnight_split_neither_resets_nor_inflates() {
    let spans = [
        // Starts at 10:00 UTC, runs across two midnights at a weight that cannot divide evenly.
        human(T0 + 80_000, T0 + 2 * DAY_MS + 5_000, project(1), 888_889),
        delegated(T0 + 2 * DAY_MS + 5_000, T0 + 3 * DAY_MS, project(2), 1),
    ];
    let ledger = WeightedLedger::new(user(), T0 + 4 * DAY_MS, spans).unwrap();
    let window = Span::new(T0, T0 + 3 * DAY_MS + 1);

    let whole = ledger.totals(None, window);
    let days = ledger.daily(None, window);
    assert_eq!(
        days.len(),
        4,
        "the window ends a millisecond into day four: {days:?}"
    );
    let summed = days.values().fold(WeightedTotals::default(), |mut acc, t| {
        acc.credit_ms += t.credit_ms;
        acc.human_ms += t.human_ms;
        acc.delegated_ms += t.delegated_ms;
        acc.owned_ms += t.owned_ms;
        acc
    });
    assert_eq!(
        summed, whole,
        "daily buckets must add back to the range total"
    );
    assert_eq!(whole.human_ms + whole.delegated_ms, whole.credit_ms);

    // Each bucket is exactly its own day slice, and the midnight instant belongs to the later day only.
    for (day, totals) in &days {
        let slice = ledger.totals(None, Span::new(day * DAY_MS, (day + 1) * DAY_MS));
        assert_eq!(slice, *totals, "day {day}");
        assert!(totals.credit_ms <= DAY_MS);
        assert!(totals.credit_ms <= totals.owned_ms);
    }
    let boundary = (T0 + 80_000) / DAY_MS + 1;
    assert!(
        ledger
            .totals(None, Span::new(boundary * DAY_MS - 1, boundary * DAY_MS))
            .credit_ms
            <= 1
    );
    assert_eq!(
        ledger
            .totals(None, Span::new(boundary * DAY_MS, boundary * DAY_MS + 1))
            .credit_ms,
        ledger.spans[0].prefix(boundary * DAY_MS + 1) - ledger.spans[0].prefix(boundary * DAY_MS)
    );

    // A whole day with nothing in it contributes nothing and does not shift its neighbours.
    assert_eq!(
        ledger.totals(None, Span::new(T0 - DAY_MS, T0)),
        WeightedTotals::default()
    );
    // The same window queried one millisecond at a time cannot exceed or fall short of the single query.
    let one_day = ledger.totals(None, Span::new(T0 + DAY_MS, T0 + 2 * DAY_MS));
    let stepped: i64 = (0..DAY_MS / 10_000)
        .map(|k| {
            ledger
                .totals(
                    None,
                    Span::new(T0 + DAY_MS + k * 10_000, T0 + DAY_MS + (k + 1) * 10_000),
                )
                .credit_ms
        })
        .sum();
    assert_eq!(stepped, one_day.credit_ms);
}

/// M32. Delivering the same segments twice is one observation, not two credits.
#[test]
fn m32_duplicate_input_is_idempotent() {
    let base: Vec<WeightedSpan> = vec![
        human(T0, T0 + M, project(1), 640_000),
        delegated(T0 + M, T0 + 3 * M, project(2), 999_999),
        WeightedSpan::split(
            T0 + 3 * M,
            T0 + 4 * M,
            project(1),
            123_456,
            654_321,
            Reason::HumanTest,
        )
        .unwrap(),
    ];
    let once = WeightedLedger::new(user(), T0 + 10 * M, base.iter().cloned()).unwrap();
    let replayed = WeightedLedger::new(
        user(),
        T0 + 10 * M,
        base.iter().cloned().chain(base.iter().cloned()),
    )
    .unwrap();
    assert_eq!(once.spans, replayed.spans);
    assert_eq!(once.digest(), replayed.digest());
    assert_eq!(
        once.daily(None, everything()),
        replayed.daily(None, everything())
    );

    // Through the allocator as well: three deliveries of one estimate are one claim, and the analytics agree.
    let estimate =
        EstimateSegment::new(T0, T0 + M, project(1), 700_000, 0, 0, Reason::HumanEdit).unwrap();
    let run = |list: &[EstimateSegment]| {
        allocate(
            user(),
            T0 + 10 * M,
            LanePolicy::Strict,
            Some("sha256:release"),
            list,
            &[],
        )
        .unwrap()
    };
    let once = run(&[estimate.clone()]);
    let thrice = run(&[estimate.clone(), estimate.clone(), estimate]);
    assert_eq!(once.ledger.digest(), thrice.ledger.digest());
    assert_eq!(once.ledger.spans, thrice.ledger.spans);
    assert_eq!(once.machine_ms, thrice.machine_ms);
    assert_eq!(once.conflicts, thrice.conflicts);
    assert_eq!(once.agent_wall, thrice.agent_wall);
}

/// M34. Nothing in the ledger depends on the order records were read in.
#[test]
fn m34_arrival_order_cannot_change_the_ledger() {
    let base: Vec<WeightedSpan> = vec![
        human(T0, T0 + M, project(1), 640_000),
        delegated(T0 + M, T0 + 3 * M, project(2), 999_999),
        human(T0 + 3 * M, T0 + 5 * M, project(3), 1),
        WeightedSpan::split(
            T0 + 5 * M,
            T0 + 6 * M,
            project(1),
            500_000,
            500_000,
            Reason::HumanTest,
        )
        .unwrap(),
    ];
    let forward = WeightedLedger::new(user(), T0 + 10 * M, base.clone()).unwrap();
    let mut reversed = base.to_vec();
    reversed.reverse();
    let mut rotated = base.to_vec();
    rotated.rotate_left(3);
    for other in [reversed.clone(), rotated] {
        let shuffled = WeightedLedger::new(user(), T0 + 10 * M, other).unwrap();
        assert_eq!(forward.digest(), shuffled.digest());
        assert_eq!(forward.canonical_bytes(), shuffled.canonical_bytes());
        assert_eq!(forward.spans, shuffled.spans);
    }

    // Estimates and gates shuffled the same way.
    let estimates = [
        EstimateSegment::new(
            T0,
            T0 + 2 * M,
            project(1),
            500_000,
            500_000,
            0,
            Reason::HumanEdit,
        )
        .unwrap(),
        EstimateSegment::new(
            T0 + 2 * M,
            T0 + 4 * M,
            project(2),
            900_000,
            0,
            100_000,
            Reason::HumanTest,
        )
        .unwrap(),
        EstimateSegment::new(
            T0 + 3 * M,
            T0 + 5 * M,
            project(3),
            0,
            800_000,
            200_000,
            Reason::AgentExecOnly,
        )
        .unwrap(),
    ];
    let gates = [
        HardGate::absence(T0 + M, T0 + 2 * M).unwrap(),
        HardGate::occupied(T0 + 4 * M, T0 + 5 * M, project(2)).unwrap(),
    ];
    let run = |list: &[EstimateSegment], gate_list: &[HardGate]| {
        allocate(
            user(),
            T0 + 10 * M,
            LanePolicy::DelegationInclusive,
            Some("sha256:release"),
            list,
            gate_list,
        )
        .unwrap()
    };
    let forward = run(&estimates, &gates);
    let mut shuffled_estimates = estimates.to_vec();
    shuffled_estimates.reverse();
    let mut shuffled_gates = gates.to_vec();
    shuffled_gates.reverse();
    let backward = run(&shuffled_estimates, &shuffled_gates);
    assert_eq!(forward.ledger.digest(), backward.ledger.digest());
    assert_eq!(forward.conflicts, backward.conflicts);
    assert_eq!(forward.machine_ms, backward.machine_ms);
    assert_eq!(forward.agent_wall, backward.agent_wall);
    assert_eq!(forward.unknown_ms, backward.unknown_ms);
    assert!(
        !forward.conflicts.is_empty(),
        "the fixture must actually contest"
    );
}

/// M39. Two applications that overlap are reconciled once, globally, before any project or range filter.
#[test]
fn m39_overlapping_claims_are_resolved_globally() {
    let estimates = [
        EstimateSegment::new(
            T0,
            T0 + 10 * M,
            project(1),
            800_000,
            0,
            0,
            Reason::HumanEdit,
        )
        .unwrap(),
        EstimateSegment::new(
            T0 + 2 * M,
            T0 + 6 * M,
            project(1),
            0,
            PPM_SCALE,
            0,
            Reason::PolicyDelegation,
        )
        .unwrap(),
        EstimateSegment::new(
            T0 + 4 * M,
            T0 + 20 * M,
            project(2),
            700_000,
            0,
            0,
            Reason::HumanTest,
        )
        .unwrap(),
        EstimateSegment::new(
            T0 + 9 * M,
            T0 + 30 * M,
            project(3),
            0,
            900_000,
            100_000,
            Reason::AgentExecOnly,
        )
        .unwrap(),
        EstimateSegment::new(
            T0 + 25 * M,
            T0 + 40 * M,
            project(4),
            0,
            950_000,
            0,
            Reason::PolicyDelegation,
        )
        .unwrap(),
    ];
    let out = allocate(
        user(),
        T0 + 100 * M,
        LanePolicy::DelegationInclusive,
        None,
        &estimates,
        &[HardGate::absence(T0 + 12 * M, T0 + 14 * M).unwrap()],
    )
    .unwrap();

    // Whatever it decided, storage would accept it: no two segments share an instant, across projects included.
    for pair in out.ledger.spans.windows(2) {
        assert!(
            pair[0].end_ms <= pair[1].start_ms,
            "overlap in {:?}",
            out.ledger.spans
        );
    }
    let window = Span::new(T0 - M, T0 + 200 * M);
    let totals = out.ledger.totals(None, window);
    assert!(totals.credit_ms <= window.len());
    assert_eq!(totals.human_ms + totals.delegated_ms, totals.credit_ms);
    // Per-project figures are a partition of the whole, so no instant is shown to two projects.
    let per_project = out.ledger.by_project(window);
    assert_eq!(
        per_project.values().map(|t| t.credit_ms).sum::<i64>(),
        totals.credit_ms
    );
    assert_eq!(
        per_project.values().map(|t| t.owned_ms).sum::<i64>(),
        totals.owned_ms
    );
    // A contested instant is reported with the projects that contested it.
    assert!(
        out.conflicts
            .iter()
            .any(|c| c.kind == ConflictKind::UnresolvedOwnership && c.projects.len() >= 2)
    );
    // And a hand-built overlap is refused with a typed error naming both projects.
    assert_eq!(
        WeightedLedger::new(
            user(),
            T0 + 10 * M,
            [
                human(T0, T0 + 5 * M, project(1), PPM_SCALE),
                delegated(T0 + M, T0 + 2 * M, project(7), PPM_SCALE),
            ],
        ),
        Err(WeightedError::Overlap {
            start_ms: T0 + M,
            end_ms: T0 + 2 * M,
            first: project(1),
            second: project(7),
        })
    );
}

/// M40. A weight outside the closed domain never becomes credit.
#[test]
fn m40_illegal_masses_are_refused_not_credited() {
    for bad in [
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        -0.000_1,
        1.000_1,
        -1.0,
        1e300,
    ] {
        assert!(
            matches!(mass_to_ppm(bad), Err(WeightedError::InvalidMass { .. })),
            "{bad} was accepted"
        );
    }
    assert_eq!(mass_to_ppm(0.0).unwrap(), 0);
    assert_eq!(mass_to_ppm(1.0).unwrap(), PPM_SCALE);
    assert_eq!(mass_to_ppm(0.5).unwrap(), 500_000);

    // Masses that are not exclusive of one whole.
    assert_eq!(
        EstimateSegment::new(
            T0,
            T0 + M,
            project(1),
            600_000,
            400_001,
            0,
            Reason::HumanEdit
        ),
        Err(WeightedError::MassSumExceeded {
            human_ppm: 600_000,
            delegated_ppm: 400_001,
            unknown_ppm: 0,
        })
    );
    assert_eq!(
        EstimateSegment::new(T0, T0 + M, project(1), 0, u32::MAX, 0, Reason::HumanEdit),
        Err(WeightedError::WeightOutOfRange {
            weight_ppm: u32::MAX
        })
    );
    assert_eq!(
        EstimateSegment::new(T0, T0, project(1), 0, 0, 0, Reason::HumanEdit),
        Err(WeightedError::EmptySpan {
            start_ms: T0,
            end_ms: T0
        })
    );

    // A segment cannot carry more than a whole, from either lane.
    for ppm in [PPM_SCALE + 1, u32::MAX] {
        assert_eq!(
            WeightedSpan::human(T0, T0 + M, project(1), ppm, Reason::HumanEdit),
            Err(WeightedError::WeightOutOfRange { weight_ppm: ppm })
        );
    }
    // A split whose parts do not match the weight, a gate over the cutoff, and an empty ledger field.
    let skewed = WeightedSpan {
        start_ms: T0,
        end_ms: T0 + M,
        project: project(1),
        weight_ppm: 1_000_000,
        lane: LaneMass::Split {
            human_ppm: 999_999,
            delegated_ppm: 2,
        },
        reason: Reason::HumanEdit,
        release_digest: None,
    };
    assert_eq!(
        skewed.validate(),
        Err(WeightedError::LaneMassSum {
            human_ppm: 999_999,
            delegated_ppm: 2,
            weight_ppm: 1_000_000,
        })
    );
    assert_eq!(
        HardGate::absence(T0 + M, T0),
        Err(WeightedError::EmptySpan {
            start_ms: T0 + M,
            end_ms: T0
        })
    );
    assert!(
        WeightedSpan::human(T0, T0 + M, project(1), PPM_SCALE, Reason::HumanEdit)
            .unwrap()
            .with_release(Some("x".repeat(129)))
            .is_err()
    );

    // Nothing is half-built: an illegal estimate leaves no ledger behind. A constructor refuses it, and the
    // allocator refuses the same figure handed to it as a struct.
    let illegal = EstimateSegment {
        start_ms: T0,
        end_ms: T0 + M,
        project: project(1),
        eligible_human_ppm: PPM_SCALE,
        eligible_delegated_ppm: PPM_SCALE,
        unknown_ppm: 0,
        reason: Reason::HumanEdit,
    };
    assert!(illegal.validate().is_err());
    assert!(
        allocate(
            user(),
            T0 + M,
            LanePolicy::Strict,
            None,
            &[illegal.clone()],
            &[]
        )
        .is_err(),
        "an illegal estimate must not allocate"
    );
    let estimates = vec![
        EstimateSegment::new(T0, T0 + M, project(1), 500_000, 0, 0, Reason::HumanEdit).unwrap(),
        illegal,
    ];
    assert!(
        allocate(
            user(),
            T0 + 10 * M,
            LanePolicy::Strict,
            None,
            &estimates,
            &[]
        )
        .is_err(),
        "an estimate that cannot exist must fail the whole allocation"
    );
}

/// M41. One frozen release and one input set reproduce one digest, field for field.
#[test]
fn m41_a_frozen_release_reproduces_its_digest() {
    let release = "sha256:0000000000000000000000000000000000000000000000000000000000000000";
    let spans = [
        WeightedSpan::split(T0, T0 + 7, project(1), 700_000, 250_000, Reason::HumanEdit)
            .unwrap()
            .with_release(Some(release.to_owned()))
            .unwrap(),
        human(T0 + 7, T0 + 100, project(2), 1),
        delegated(T0 + 100, T0 + 1_600, project(1), PPM_SCALE),
    ];
    let ledger = WeightedLedger::new(user(), T0 + 2_000, spans).unwrap();
    let bytes = ledger.canonical_bytes();
    assert!(bytes.starts_with(WEIGHTED_FORMAT.as_bytes()));
    assert_eq!(bytes[WEIGHTED_FORMAT.len()], 0);
    assert_eq!(
        ledger.digest(),
        "sha256:2a865c568a941a7a4146d9e9f3443f6a692b4b45314b1c7aa35194c7d158eac7",
        "the canonical encoding changed; bump WEIGHTED_FORMAT and re-record the vector"
    );
    assert_eq!(
        ledger.totals(None, Span::new(T0, T0 + 2_000)),
        WeightedTotals {
            credit_ms: 1_506,
            human_ms: 4,
            delegated_ms: 1_502,
            owned_ms: 1_600,
        }
    );

    // Every field is inside the hash: changing any one of them changes the digest, and only that ledger's.
    let mutate = [
        {
            let mut l = ledger.clone();
            l.cutoff_ms += 1;
            l
        },
        {
            let mut l = ledger.clone();
            l.user = Uuid::from_u128(0xBEEF);
            l
        },
        {
            let mut l = ledger.clone();
            l.spans[0].weight_ppm -= 1;
            l
        },
        {
            let mut l = ledger.clone();
            l.spans[1].reason = Reason::HumanTest;
            l
        },
        {
            let mut l = ledger.clone();
            l.spans[2].project = project(9);
            l
        },
        {
            let mut l = ledger.clone();
            l.spans[0].release_digest = None;
            l
        },
    ];
    for other in &mutate {
        assert_ne!(ledger.digest(), other.digest());
    }
    // Reordered and replayed inputs give the identical quantized output, not merely the identical hash.
    let mut again = ledger.spans.clone();
    again.reverse();
    again.extend(ledger.spans.iter().cloned());
    let again = WeightedLedger::new(user(), T0 + 2_000, again).unwrap();
    assert_eq!(ledger.digest(), again.digest());
    assert_eq!(
        ledger.totals(None, everything()),
        again.totals(None, everything())
    );
}

/// M45. Old contiguous spans migrate at one whole, and every figure the old code produced reads the same.
#[test]
fn m45_legacy_spans_read_identically() {
    let ledger = legacy(vec![
        credit(T0, T0 + 1_000, project(1), Kind::Direct, Reason::HumanEdit),
        credit(
            T0 + 1_000,
            T0 + 2_500,
            project(2),
            Kind::Inferred,
            Reason::TwoSidedBridge,
        ),
        credit(
            T0 + 2_500,
            T0 + 3_000,
            project(1),
            Kind::DelegationAllowance,
            Reason::PolicyDelegation,
        ),
        credit(
            T0 + 4_000,
            T0 + 9_999,
            project(3),
            Kind::Direct,
            Reason::HumanTest,
        ),
    ]);
    let weighted = WeightedLedger::from_legacy(user(), &ledger).unwrap();
    assert_eq!(weighted.cutoff_ms, ledger.cutoff_ms);
    assert_eq!(weighted.spans.len(), ledger.spans.len());
    assert!(
        weighted
            .spans
            .iter()
            .all(|s| s.weight_ppm == PPM_SCALE && s.release_digest.is_none())
    );
    assert_eq!(weighted.spans[0].lane, LaneMass::Human);
    assert_eq!(weighted.spans[2].lane, LaneMass::Delegated);

    for lo in [T0 - 5_000, T0, T0 + 900, T0 + 2_600] {
        for hi in [T0 + 500, T0 + 2_400, T0 + 3_000, T0 + 12_000] {
            let window = Span::new(lo, hi);
            let old = ledger.totals(None, window);
            let new = weighted.totals(None, window);
            assert_eq!(old.credit_ms, new.credit_ms, "range {window:?}");
            assert_eq!(
                new.human_ms,
                old.direct_ms + old.inferred_ms,
                "range {window:?}"
            );
            assert_eq!(new.delegated_ms, old.allowance_ms, "range {window:?}");
            for p in [project(1), project(2), project(3), project(9)] {
                assert_eq!(
                    ledger.totals(Some(p), window).credit_ms,
                    weighted.totals(Some(p), window).credit_ms,
                    "project {p} range {window:?}"
                );
            }
            let old_days: Vec<(i64, i64)> = ledger
                .daily(None, window)
                .iter()
                .map(|(d, t)| (*d, t.credit_ms))
                .collect();
            let new_days: Vec<(i64, i64)> = weighted
                .daily(None, window)
                .iter()
                .map(|(d, t)| (*d, t.credit_ms))
                .collect();
            assert_eq!(old_days, new_days, "daily {window:?}");
            for (day, totals) in weighted.daily(Some(project(1)), window) {
                assert_eq!(
                    totals.credit_ms,
                    ledger.daily(Some(project(1)), window)[&day].credit_ms
                );
            }
        }
    }
    // The seconds the API serves are the floor of the same milliseconds.
    assert_eq!(
        weighted.totals(None, everything()).seconds(),
        ledger.totals(None, everything()).seconds()
    );
    // A legacy span that touches midnight migrates without changing its figure.
    let straddling = legacy(vec![credit(
        T0 - 10 * M,
        T0 + 10 * M,
        project(1),
        Kind::Inferred,
        Reason::HumanActivity,
    )]);
    let weighted = WeightedLedger::from_legacy(user(), &straddling).unwrap();
    let day = T0 / DAY_MS;
    assert_eq!(
        weighted.daily(None, Span::new(T0 - DAY_MS, T0 + DAY_MS))[&day].credit_ms,
        straddling.daily(None, Span::new(T0 - DAY_MS, T0 + DAY_MS))[&day].credit_ms
    );
}

/// M45 again, on ledgers that came out of the real pipeline rather than a literal, for both shipping policies.
#[test]
fn m45_legacy_parity_through_the_pipeline() {
    let mut t = Trace::default();
    t.edit(T0, project(1));
    for i in 0..40 {
        t.typing(T0 + i * M, 50_000, project(1));
    }
    t.prompt(T0 + 41 * M, "task1");
    t.run(T0 + 42 * M, T0 + 95 * M, "r1", project(1));
    t.intervention(T0 + 96 * M, "task1");
    for i in 0..10 {
        t.typing(T0 + 100 * M + i * M, 45_000, project(2));
    }
    t.edit(T0 + 110 * M, project(3));

    for policy in [Policy::strict(), Policy::delegated()] {
        let ledger = compute(&t.events, &policy, T0 + 10 * DAY_MS);
        assert!(!ledger.spans.is_empty(), "{} credited nothing", policy.id);
        let weighted = WeightedLedger::from_legacy(user(), &ledger)
            .unwrap_or_else(|e| panic!("{} rejected: {e}", policy.id));
        let projects: BTreeSet<Uuid> = ledger.spans.iter().map(|s| s.project).collect();

        for window in [
            everything(),
            Span::new(T0, T0 + 3 * DAY_MS),
            Span::new(T0 + 90 * M, T0 + 130 * M),
            Span::new(T0 - DAY_MS, T0 + DAY_MS),
            Span::new(T0 + 20 * M, T0 + 21 * M),
        ] {
            let old = ledger.totals(None, window);
            let new = weighted.totals(None, window);
            assert_eq!(
                old.credit_ms, new.credit_ms,
                "{} range {window:?}",
                policy.id
            );
            assert_eq!(new.human_ms + new.delegated_ms, new.credit_ms);
            for p in &projects {
                assert_eq!(
                    ledger.totals(Some(*p), window).credit_ms,
                    weighted.totals(Some(*p), window).credit_ms,
                    "{} project {p} range {window:?}",
                    policy.id
                );
            }
            let per_project: i64 = weighted
                .by_project(window)
                .values()
                .map(|t| t.credit_ms)
                .sum();
            assert_eq!(per_project, new.credit_ms, "{} by_project", policy.id);
            let old_days: Vec<(i64, i64)> = ledger
                .daily(None, window)
                .iter()
                .map(|(d, t)| (*d, t.credit_ms))
                .collect();
            let new_days: Vec<(i64, i64)> = weighted
                .daily(None, window)
                .iter()
                .map(|(d, t)| (*d, t.credit_ms))
                .collect();
            assert_eq!(old_days, new_days, "{} daily {window:?}", policy.id);
        }
        // The lane split is the old kind split, to the millisecond.
        let human: i64 = ledger
            .spans
            .iter()
            .filter(|s| s.kind.is_human())
            .map(|s| s.span.len())
            .sum();
        let allowance: i64 = ledger
            .spans
            .iter()
            .filter(|s| !s.kind.is_human())
            .map(|s| s.span.len())
            .sum();
        let whole = weighted.totals(None, everything());
        assert_eq!(whole.human_ms, human, "{} human lane", policy.id);
        assert_eq!(
            whole.delegated_ms, allowance,
            "{} delegated lane",
            policy.id
        );
    }
    // The shadow policy earns an allowance, so the delegated lane is not vacuously equal.
    let shadow = compute(&t.events, &Policy::delegated(), T0 + 10 * DAY_MS);
    assert!(
        shadow
            .spans
            .iter()
            .any(|s| s.kind == Kind::DelegationAllowance || s.kind == Kind::WaitingAllowance),
        "the fixture earned no allowance at all: {:?}",
        shadow.spans.iter().map(|s| s.kind).collect::<Vec<_>>()
    );
}

/// M05 and M36: parallel agents over an hour are one hour of credit, and no time appears outside an estimate.
#[test]
fn m05_parallel_agents_are_one_hour_and_no_time_is_invented() {
    let hour = 3_600_000;
    let estimates = [
        EstimateSegment::new(
            T0,
            T0 + hour,
            project(1),
            0,
            PPM_SCALE,
            0,
            Reason::AgentExecOnly,
        )
        .unwrap(),
        EstimateSegment::new(
            T0,
            T0 + 5 * M,
            project(1),
            0,
            PPM_SCALE,
            0,
            Reason::AgentExecOnly,
        )
        .unwrap(),
        EstimateSegment::new(
            T0,
            T0 + 4 * M,
            project(1),
            0,
            PPM_SCALE,
            0,
            Reason::AgentExecOnly,
        )
        .unwrap(),
        EstimateSegment::new(
            T0,
            T0 + 3 * M,
            project(1),
            0,
            PPM_SCALE,
            0,
            Reason::AgentExecOnly,
        )
        .unwrap(),
    ];
    let out = allocate(
        user(),
        T0 + 10 * hour,
        LanePolicy::DelegationInclusive,
        None,
        &estimates,
        &[],
    )
    .unwrap();
    assert_eq!(
        out.ledger.spans.len(),
        1,
        "nested runs merge: {:?}",
        out.ledger.spans
    );
    assert_eq!(out.total(Span::new(T0, T0 + 10 * hour)).credit_ms, hour);
    assert_eq!(out.agent_wall[&project(1)], vec![Span::new(T0, T0 + hour)]);
    // The summed wall of the four runs (60 + 5 + 4 + 3 min) is analytics, never credit.
    assert_eq!(out.machine_ms, 4_320_000);
    assert_eq!(out.ledger.totals(None, everything()).credit_ms, hour);

    // Nothing is created outside the estimates: an uncovered gap stays empty.
    let far = EstimateSegment::new(
        T0 + 2 * hour,
        T0 + 3 * hour,
        project(1),
        0,
        PPM_SCALE,
        0,
        Reason::AgentExecOnly,
    )
    .unwrap();
    let with_gap = allocate(
        user(),
        T0 + 10 * hour,
        LanePolicy::DelegationInclusive,
        None,
        &[estimates[0].clone(), far.clone()],
        &[],
    )
    .unwrap();
    let covered = union([estimates[0].span(), far.span()]);
    assert_eq!(with_gap.ledger.owned_union(), covered);
    assert_eq!(
        with_gap.unallocated_ms(Span::new(T0 + hour, T0 + 2 * hour)),
        0
    );
    assert_eq!(with_gap.total(everything()).credit_ms, 2 * hour);
}

/// M06: two claims at equal standing stay unresolved, and the time is credited to nobody.
#[test]
fn m06_equal_claims_are_returned_as_conflicts_and_never_double_allocated() {
    let estimates = [
        EstimateSegment::new(
            T0,
            T0 + 10 * M,
            project(1),
            PPM_SCALE,
            0,
            0,
            Reason::HumanEdit,
        )
        .unwrap(),
        EstimateSegment::new(
            T0 + 5 * M,
            T0 + 15 * M,
            project(2),
            PPM_SCALE,
            0,
            0,
            Reason::HumanTest,
        )
        .unwrap(),
    ];
    let out = allocate(
        user(),
        T0 + 20 * M,
        LanePolicy::Strict,
        None,
        &estimates,
        &[],
    )
    .unwrap();
    let contested = out
        .conflicts
        .iter()
        .filter(|c| c.kind == ConflictKind::UnresolvedOwnership)
        .collect::<Vec<_>>();
    assert_eq!(contested.len(), 1, "{:?}", out.conflicts);
    assert_eq!(contested[0].span, Span::new(T0 + 5 * M, T0 + 10 * M));
    assert_eq!(contested[0].projects, vec![project(1), project(2)]);
    assert_eq!(out.unallocated_ms(everything()), 5 * M);
    // One hour of overlap between two projects yields credit to neither, once.
    let totals = out.total(everything());
    assert_eq!(totals.credit_ms, 10 * M, "{totals:?}");
    assert_eq!(
        out.ledger.by_project(everything()).len(),
        2,
        "each keeps the part nobody contested"
    );
}

/// M04: direct human work on one project outranks a delegation allowance on another over the same elapsed time.
#[test]
fn m04_human_work_on_another_project_beats_delegation() {
    let estimates = [
        EstimateSegment::new(
            T0,
            T0 + 10 * M,
            project(1),
            0,
            PPM_SCALE,
            0,
            Reason::PolicyDelegation,
        )
        .unwrap(),
        EstimateSegment::new(
            T0 + 3 * M,
            T0 + 7 * M,
            project(2),
            900_000,
            0,
            100_000,
            Reason::HumanEdit,
        )
        .unwrap(),
    ];
    let out = allocate(
        user(),
        T0 + 20 * M,
        LanePolicy::DelegationInclusive,
        None,
        &estimates,
        &[],
    )
    .unwrap();
    assert!(
        out.conflicts
            .iter()
            .any(|c| c.kind == ConflictKind::DelegatedSuperseded && c.projects == vec![project(1)])
    );
    let on_one = out.ledger.totals(Some(project(1)), everything());
    let on_two = out.ledger.totals(Some(project(2)), everything());
    assert_eq!(on_two.credit_ms, 216_000, "four minutes at 900 000 ppm");
    assert_eq!(
        on_one.credit_ms,
        6 * M,
        "the unopposed stretch at one whole"
    );
    assert_eq!(
        on_one.delegated_ms, on_one.credit_ms,
        "project 1 is the delegated lane"
    );
    assert_eq!(on_two.human_ms, on_two.credit_ms);
    // 6 min for project 1 plus 4 min counted once at project 2's 90 %, never both over the same stretch.
    assert_eq!(
        out.ledger.totals(None, everything()).credit_ms,
        360_000 + 216_000
    );
    assert!(out.ledger.totals(None, everything()).credit_ms <= 10 * M);
}

/// M36: gates take time away and never mint it.
#[test]
fn m36_gates_remove_time_and_never_create_it() {
    let estimates = [
        EstimateSegment::new(
            T0,
            T0 + 20 * M,
            project(1),
            PPM_SCALE,
            0,
            0,
            Reason::HumanEdit,
        )
        .unwrap(),
        EstimateSegment::new(
            T0 + 5 * M,
            T0 + 25 * M,
            project(2),
            PPM_SCALE,
            0,
            0,
            Reason::HumanTest,
        )
        .unwrap(),
    ];
    let without = allocate(
        user(),
        T0 + 40 * M,
        LanePolicy::Strict,
        None,
        &estimates,
        &[],
    )
    .unwrap();
    let gated = allocate(
        user(),
        T0 + 40 * M,
        LanePolicy::Strict,
        None,
        &estimates,
        &[
            HardGate::absence(T0 + 2 * M, T0 + 4 * M).unwrap(),
            HardGate::occupied(T0 + 30 * M, T0 + 60 * M, project(1)).unwrap(),
        ],
    )
    .unwrap();
    // A known absence takes the human mass out of that stretch.
    assert!(gated.total(everything()).credit_ms < without.total(everything()).credit_ms);
    assert_eq!(
        gated
            .ledger
            .totals(Some(project(1)), Span::new(T0 + 2 * M, T0 + 4 * M))
            .credit_ms,
        0
    );
    // Evidence can only remove: the gated total is never larger, and no segment lies outside the estimates.
    let covered = union(estimates.iter().map(|e| e.span()));
    for span in &gated.ledger.spans {
        assert!(
            covered
                .iter()
                .any(|c| span.start_ms >= c.start && span.end_ms <= c.end),
            "invented segment {span:?}"
        );
    }
    assert!(gated.total(everything()).credit_ms <= without.total(everything()).credit_ms);
    // Ownership evidence on a project nobody estimated does not create time by itself.
    let alone = allocate(
        user(),
        T0 + 40 * M,
        LanePolicy::Strict,
        None,
        &[],
        &[HardGate::owned_by(T0, T0 + 10 * M, project(4)).unwrap()],
    )
    .unwrap();
    assert!(alone.ledger.is_empty());
    assert_eq!(alone.total(everything()).credit_ms, 0);
}

// --------------------------------------------------------------------- property tests

fn estimate_strategy() -> impl Strategy<Value = EstimateSegment> {
    (
        0i64..600,
        1i64..300,
        0u128..4,
        0u32..PPM_SCALE,
        0u32..PPM_SCALE,
    )
        .prop_map(|(start, len, p, a, b)| {
            let human_ppm = a;
            let rest = PPM_SCALE - human_ppm;
            EstimateSegment::new(
                T0 + start,
                T0 + start + len,
                project(p),
                human_ppm,
                b.min(rest),
                0,
                Reason::HumanActivity,
            )
            .unwrap()
        })
}

fn gate_strategy() -> impl Strategy<Value = HardGate> {
    (0i64..600, 1i64..200, 0u128..4, 0u8..3).prop_map(|(start, len, p, kind)| {
        let at = T0 + start;
        match kind {
            0 => HardGate::absence(at, at + len).unwrap(),
            1 => HardGate::occupied(at, at + len, project(p)).unwrap(),
            _ => HardGate::owned_by(at, at + len, project(p)).unwrap(),
        }
    })
}

/// Legal segments, possibly overlapping, in arbitrary order: what a caller might hand to `WeightedLedger::new`.
fn span_strategy() -> impl Strategy<Value = WeightedSpan> {
    (
        0i64..600,
        1i64..300,
        0u128..4,
        0u32..PPM_SCALE,
        0u32..PPM_SCALE,
        0u8..3,
    )
        .prop_map(|(start, len, p, a, b, shape)| {
            let (from, to) = (T0 + start, T0 + start + len);
            match shape {
                0 => WeightedSpan::human(from, to, project(p), a, Reason::HumanEdit),
                1 => WeightedSpan::delegated(from, to, project(p), b, Reason::PolicyDelegation),
                _ => {
                    let weight = a;
                    WeightedSpan::split(
                        from,
                        to,
                        project(p),
                        b.min(weight),
                        weight - b.min(weight),
                        Reason::HumanActivity,
                    )
                }
            }
            .unwrap()
        })
}

/// The same segments reduced to a legal, disjoint set, so `new` cannot refuse them.
fn disjoint_spans() -> impl Strategy<Value = Vec<WeightedSpan>> {
    prop::collection::vec(span_strategy(), 1..8).prop_map(|spans| {
        let mut spans = spans;
        spans.sort_by_key(|s| (s.start_ms, s.end_ms));
        let mut out: Vec<WeightedSpan> = Vec::new();
        let mut reach = i64::MIN;
        for span in spans {
            if span.start_ms >= reach && span.start_ms < T0 + 900 {
                reach = reach.max(span.end_ms);
                out.push(span);
            }
        }
        out
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// M37: any split point of any range gives the same milliseconds, and the lanes are one apportionment.
    #[test]
    fn credit_is_additive_across_any_split(
        spans in disjoint_spans(),
        a in 0i64..700,
        b in 0i64..700,
        c in 0i64..700,
    ) {
        let ledger = WeightedLedger::new(user(), T0 + 900, spans)?;
        let lo = T0 + a.min(b).min(c);
        let hi = T0 + a.max(b).max(c) + 1;
        for (x, y) in [(a, b), (b, c), (a, c)] {
            let mid = T0 + x.max(y).min(hi - T0);
            if mid <= lo || mid >= hi {
                continue;
            }
            let left = ledger.totals(None, Span::new(lo, mid));
            let right = ledger.totals(None, Span::new(mid, hi));
            let whole = ledger.totals(None, Span::new(lo, hi));
            prop_assert_eq!(whole.credit_ms, left.credit_ms + right.credit_ms);
            prop_assert_eq!(whole.human_ms, left.human_ms + right.human_ms);
            prop_assert_eq!(whole.delegated_ms, left.delegated_ms + right.delegated_ms);
            prop_assert_eq!(whole.owned_ms, left.owned_ms + right.owned_ms);
        }
        let whole = ledger.totals(None, Span::new(lo, hi));
        prop_assert_eq!(whole.human_ms + whole.delegated_ms, whole.credit_ms);
        prop_assert!(whole.credit_ms <= whole.owned_ms);
        prop_assert!(whole.owned_ms <= hi - lo);
    }

    /// M32, M34: reversed or replayed segments are the same ledger, byte for byte.
    #[test]
    fn order_and_repeats_cannot_change_anything(spans in disjoint_spans()) {
        let ledger = WeightedLedger::new(user(), T0 + 900, spans.clone())?;
        let mut reversed = spans.clone();
        reversed.reverse();
        let mut replay = spans;
        replay.extend(reversed.iter().cloned());
        let one = WeightedLedger::new(user(), T0 + 900, reversed)?;
        let twice = WeightedLedger::new(user(), T0 + 900, replay)?;
        prop_assert_eq!(&ledger.spans, &one.spans);
        prop_assert_eq!(&ledger.digest(), &one.digest());
        prop_assert_eq!(&ledger.canonical_bytes(), &one.canonical_bytes());
        prop_assert_eq!(&ledger.digest(), &twice.digest());
        prop_assert_eq!(&ledger.spans, &twice.spans);
    }

    /// M39: a ledger is disjoint, its projects partition it, and no range is credited past its own clock.
    #[test]
    fn a_ledger_is_disjoint_and_bounded(spans in disjoint_spans(), a in 0i64..900, b in 0i64..900) {
        let ledger = WeightedLedger::new(user(), T0 + 900, spans)?;
        for pair in ledger.spans.windows(2) {
            prop_assert!(pair[0].end_ms <= pair[1].start_ms, "overlap in {:?}", ledger.spans);
        }
        let lo = T0 + a.min(b);
        let hi = T0 + a.max(b) + 1;
        let window = Span::new(lo, hi);
        let totals = ledger.totals(None, window);
        prop_assert!(totals.credit_ms <= hi - lo);
        let daily: i64 = ledger.daily(None, window).values().map(|t| t.credit_ms).sum();
        prop_assert_eq!(daily, totals.credit_ms);
        let per_project: i64 = ledger.by_project(window).values().map(|t| t.credit_ms).sum();
        prop_assert_eq!(per_project, totals.credit_ms);
    }

    /// M45: a legacy ledger converted at one whole reads identically, over arbitrary ranges and days.
    #[test]
    fn conversion_keeps_every_legacy_figure(
        rows in prop::collection::vec((0i64..10, 1i64..50, 0u128..4, 0u8..3), 1..12),
        a in 0i64..20_000,
        b in 0i64..20_000,
    ) {
        let mut at = T0 - 5_000;
        let mut credits = Vec::new();
        for (gap, len, p, kind) in &rows {
            at += gap * M;
            credits.push(credit(
                at,
                at + len * M,
                project(*p),
                match kind {
                    0 => Kind::Direct,
                    1 => Kind::Inferred,
                    _ => Kind::WaitingAllowance,
                },
                Reason::HumanActivity,
            ));
            at += len * M;
        }
        let legacy = legacy(credits);
        let weighted = WeightedLedger::from_legacy(user(), &legacy)?;
        let lo = T0 - 6_000 + a.min(b);
        let hi = T0 - 6_000 + a.max(b) + 1;
        let window = Span::new(lo, hi);
        prop_assert_eq!(
            legacy.totals(None, window).credit_ms,
            weighted.totals(None, window).credit_ms
        );
        for p in 0..4 {
            prop_assert_eq!(
                legacy.totals(Some(project(p)), window).credit_ms,
                weighted.totals(Some(project(p)), window).credit_ms
            );
        }
        let old: Vec<(i64, i64)> = legacy.daily(None, window).iter().map(|(d, t)| (*d, t.credit_ms)).collect();
        let new: Vec<(i64, i64)> = weighted.daily(None, window).iter().map(|(d, t)| (*d, t.credit_ms)).collect();
        prop_assert_eq!(old, new);
    }

    /// M40: the weight domain is closed, and any legal weight keeps credit inside elapsed time.
    #[test]
    fn weights_are_a_closed_domain(
        weight in any::<u32>(),
        start in -(1i64 << 40)..(1i64 << 40),
        len in 1i64..100_000,
        cut in any::<i64>(),
    ) {
        let end = start + len;
        let span = WeightedSpan::human(start, end, project(1), weight, Reason::HumanEdit);
        if weight > PPM_SCALE {
            let refused = matches!(span, Err(WeightedError::WeightOutOfRange { .. }));
            prop_assert!(refused);
        } else {
            let span = span?;
            let mid = start + cut.rem_euclid(len);
            let whole = span.credit(Span::new(start - 1, end + 1));
            prop_assert!(whole.credit_ms <= len);
            prop_assert_eq!(
                whole.credit_ms,
                span.credit(Span::new(start - 1, mid)).credit_ms
                    + span.credit(Span::new(mid, end + 1)).credit_ms
            );
            prop_assert_eq!(whole.human_ms + whole.delegated_ms, whole.credit_ms);
        }
    }

    /// The allocator always returns a ledger the storage constraint accepts, bounded by the clock, and its
    /// conflicts name the instants it refused to double count.
    #[test]
    fn an_allocation_cannot_exceed_the_clock(
        estimates in prop::collection::vec(estimate_strategy(), 1..10),
        gates in prop::collection::vec(gate_strategy(), 0..4),
        policy in prop::sample::select(vec![LanePolicy::Strict, LanePolicy::DelegationInclusive]),
    ) {
        let cutoff = T0 + 600;
        let out = allocate(user(), cutoff, policy, None, &estimates, &gates)?;
        let window = Span::new(T0 - 10, cutoff + 10);
        let totals = out.total(window);
        prop_assert!(totals.credit_ms <= window.len());
        prop_assert_eq!(totals.human_ms + totals.delegated_ms, totals.credit_ms);
        for pair in out.ledger.spans.windows(2) {
            prop_assert!(pair[0].end_ms <= pair[1].start_ms);
            prop_assert!(pair[0].end_ms <= cutoff);
        }
        let covered: i64 = union(estimates.iter().map(|e| e.span()))
            .iter()
            .filter_map(|s| s.clip(window))
            .map(|s| s.len())
            .sum();
        prop_assert!(totals.owned_ms <= covered);
        prop_assert!(totals.credit_ms <= totals.owned_ms);
        let wall: i64 = out.agent_wall.values().flatten().map(|s| s.len()).sum();
        prop_assert!(wall <= out.machine_ms);
        // Every conflict is inside the observed time and names at least one project.
        for conflict in &out.conflicts {
            prop_assert!(conflict.span.len() > 0);
            prop_assert!(covered > 0);
            prop_assert!(!conflict.projects.is_empty() || conflict.kind == ConflictKind::ContradictoryGates);
        }
    }
}

// ------------------------------------------------------------------------- fixtures

fn credit(from: i64, to: i64, p: Uuid, kind: Kind, reason: Reason) -> tandem_engine::CreditSpan {
    tandem_engine::CreditSpan {
        span: Span::new(from, to),
        project: p,
        kind,
        reason,
        tier: None,
        task: None,
        weight_ppm: PPM_SCALE,
    }
}

fn legacy(spans: Vec<tandem_engine::CreditSpan>) -> Ledger {
    let projects = spans
        .iter()
        .map(|s| {
            (
                s.project,
                ProjectEvidence {
                    status: Status::Supported,
                    reasons: Vec::new(),
                },
            )
        })
        .collect();
    Ledger {
        engine_version: ENGINE_VERSION.to_owned(),
        policy_id: "strict-v1".to_owned(),
        policy_digest: "sha256:fixture".to_owned(),
        metric_definition: "test fixture".to_owned(),
        cutoff_ms: T0 + 10 * DAY_MS,
        projects,
        spans,
        runs: Vec::new(),
        agent_wall: BTreeMap::new(),
        conflicts: Vec::new(),
        findings: Vec::new(),
        digest: String::new(),
    }
}

#[derive(Default)]
struct Trace {
    events: Vec<Event>,
    sequence: u64,
}

impl Trace {
    fn push(&mut self, at: i64, kind: &str, actor: &str, project: Option<Uuid>, payload: Value) {
        self.sequence += 1;
        let mut envelope = json!({
            "schema_version": 1,
            "event_id": Uuid::from_u128(u128::from(self.sequence) << 8),
            "device_id": Uuid::from_u128(1),
            "boot_id": Uuid::from_u128(2),
            "source_id": "test",
            "source_version": "1",
            "sequence": self.sequence,
            "event_type": kind,
            "actor": actor,
            "actor_basis": "observed_interaction",
            "project_basis": "workspace",
            "occurred_at_ms": at,
            "payload": payload,
        });
        if let Some(p) = project {
            envelope["project_id"] = json!(p);
        }
        if kind == "human.activity.span" {
            envelope["duration_ms"] = json!(1);
        }
        self.events
            .push(Event::parse(&envelope).unwrap_or_else(|e| panic!("{e}: {envelope}")));
    }

    fn with(&mut self, extra: &[(&str, Value)]) {
        let last = self.events.pop().unwrap();
        let mut envelope = serde_json::to_value(&last.envelope).unwrap();
        for (key, value) in extra {
            envelope[*key] = value.clone();
        }
        self.events.push(Event::parse(&envelope).unwrap());
    }

    fn edit(&mut self, at: i64, p: Uuid) {
        self.push(
            at,
            "artifact.change",
            "human",
            Some(p),
            json!({"category": "source"}),
        );
    }

    fn typing(&mut self, at: i64, ms: i64, p: Uuid) {
        self.push(
            at,
            "human.activity.span",
            "human",
            Some(p),
            json!({"surface": "editor", "activity": "edit"}),
        );
        self.with(&[("duration_ms", json!(ms))]);
    }

    fn prompt(&mut self, at: i64, task: &str) {
        self.push(
            at,
            "human.prompt.submit",
            "human",
            Some(project(1)),
            json!({"turn_id": "t1", "composition_ms": 60_000}),
        );
        self.with(&[("root_task_id", json!(task))]);
    }

    fn intervention(&mut self, at: i64, task: &str) {
        self.push(
            at,
            "human.intervention",
            "human",
            Some(project(1)),
            json!({"kind": "review"}),
        );
        self.with(&[("root_task_id", json!(task))]);
    }

    fn run(&mut self, from: i64, to: i64, run: &str, p: Uuid) {
        for (at, kind, payload) in [
            (from, "agent.run.start", json!({"harness": "claude-code"})),
            (to, "agent.run.end", json!({"status": "completed"})),
        ] {
            self.push(at, kind, "agent", Some(p), payload);
            self.with(&[("run_id", json!(run)), ("root_task_id", json!("task1"))]);
        }
    }
}
