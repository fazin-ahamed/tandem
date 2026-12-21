// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

const A: Surface = Surface {
    device: 1,
    project: 7,
    epoch: 42,
};
const B: Surface = Surface {
    device: 2,
    project: 8,
    epoch: 51,
};
fn mark(surface: Surface, source: Id, at: Ms) -> Signal {
    Signal::Action {
        surface,
        source,
        at,
    }
}
fn support(surface: Surface, source: Id, start: Ms, end: Ms) -> Signal {
    Signal::Support {
        surface,
        source,
        start,
        end,
    }
}
fn obs(device: Id, project: Option<Id>, start: Ms, end: Ms) -> Signal {
    Signal::Observed {
        device,
        project,
        start,
        end,
    }
}
fn total(p: &Partition) -> u64 {
    p.observed_ms.values().sum::<u64>()
        + p.candidate_window_ms.values().sum::<u64>()
        + p.unknown_ms
        + p.agent_context_only_ms
        + p.withheld_ms
}
#[test]
fn indistinguishable_quiet_traces_stay_unknown_not_zero_struggle() {
    let telemetry = [mark(A, 1, 0), mark(A, 1, 100_000)];
    // Both genuine debugging on paper and leaving the room can generate exactly these observations.
    let r = project(0, 100_000, &telemetry);
    assert_eq!(r.unknown_ms, 100_000);
    assert!(r.observed_ms.is_empty() && r.candidate_mass.is_empty());
    assert_eq!(r, project(0, 100_000, &[]));
}
#[test]
fn elapsed_person_and_machine_are_independent_unions() {
    let xs = [
        obs(1, Some(7), 1, 6),
        obs(2, Some(8), 4, 8),
        obs(3, None, 7, 9),
        Signal::Agent { start: 2, end: 9 },
        Signal::Agent { start: 0, end: 4 },
        Signal::Agent { start: 2, end: 9 },
    ];
    let r = project(0, 10, &xs);
    assert_eq!(
        r.observed_ms,
        BTreeMap::from([(Some(7), 3), (Some(8), 1), (None, 4)])
    );
    assert_eq!(
        (
            r.agent_elapsed_ms,
            r.agent_context_only_ms,
            r.unknown_ms,
            total(&r)
        ),
        (9, 1, 1, 10)
    );
    let mut variants = xs.to_vec();
    variants.extend(xs);
    variants.reverse();
    assert_eq!(r, project(0, 10, &variants));
}
#[test]
fn device_absence_is_not_person_absence_and_withheld_is_not_agent_time() {
    let xs = [
        obs(1, Some(7), 0, 10),
        Signal::Away {
            device: 1,
            start: 2,
            end: 9,
        },
        obs(2, Some(8), 3, 6),
        Signal::Agent { start: 0, end: 10 },
        Signal::Withheld { start: 5, end: 8 },
    ];
    let r = project(0, 11, &xs);
    assert_eq!(r.observed_ms, BTreeMap::from([(Some(7), 3), (Some(8), 2)]));
    assert_eq!(
        (
            r.agent_elapsed_ms,
            r.agent_context_only_ms,
            r.withheld_ms,
            r.unknown_ms,
            total(&r)
        ),
        (7, 2, 3, 1, 11)
    );
}
#[test]
fn bounded_corroboration_does_not_turn_an_interval_into_a_claim_about_thinking() {
    let xs = [
        mark(A, 1, 0),
        support(A, 2, 0, 120_000),
        mark(A, 1, 120_000),
    ];
    let r = project(0, 120_000, &xs);
    assert!(r.observed_ms.is_empty());
    assert_eq!(r.candidate_window_ms.get(&Some(7)), Some(&120_000));
    assert_eq!(r.candidate_mass[&Some(7)] / WEIGHT_SCALE, 60_000);
    // Reporting a suffix of a known episode does not recompute the weight on a shorter gap.
    let suffix = project(90_000, 120_000, &xs);
    assert_eq!(suffix.candidate_mass[&Some(7)] / WEIGHT_SCALE, 15_000);
}
#[test]
fn same_surface_and_independent_contiguous_source_are_required() {
    let xs = [mark(A, 1, 1), mark(A, 1, 100)];
    let switched = Surface { epoch: 43, ..A };
    for bad in [
        vec![],
        vec![support(A, 1, 0, 100)],
        vec![support(B, 2, 0, 100)],
        vec![support(switched, 2, 0, 100)],
        vec![support(A, 2, 1, 50), support(A, 2, 51, 100)],
        vec![support(A, 2, 1, 50), support(A, 3, 50, 100)],
        vec![
            support(A, 2, 0, 100),
            Signal::Away {
                device: 1,
                start: 100,
                end: 101,
            },
        ],
        vec![support(A, 2, 0, 100), mark(switched, 9, 70)],
        vec![support(A, 2, 0, 100), obs(1, Some(8), 40, 41)],
        vec![support(A, 2, 0, 100), obs(1, None, 40, 41)],
    ] {
        let mut all = xs.to_vec();
        all.extend(bad);
        assert!(project(0, 101, &all).candidate_mass.is_empty(), "{all:?}");
    }
    let mut good = xs.to_vec();
    good.extend([
        support(A, 2, 1, 50),
        support(A, 2, 50, 100),
        Signal::Away {
            device: 2,
            start: 1,
            end: 99,
        },
    ]);
    assert_eq!(project(0, 101, &good).candidate_window_ms[&Some(7)], 99);
}
#[test]
fn weak_polls_and_duplicates_do_not_restart_or_raise_a_weighted_gap() {
    let mut xs = vec![
        mark(A, 1, 0),
        mark(A, 1, 150_000),
        support(A, 2, 0, 150_000),
    ];
    let expected = project(0, 150_000, &xs);
    assert_eq!(expected.candidate_mass[&Some(7)] / WEIGHT_SCALE, 37_500);
    for t in (0..150_000).step_by(1_000) {
        xs.push(support(A, 2, t, t + 100));
    }
    xs.extend_from_within(..);
    xs.reverse();
    assert_eq!(expected, project(0, 150_000, &xs));
}
#[test]
fn ambiguous_anchor_cannot_authorize_either_project_and_conflicting_candidate_is_unassigned() {
    let coincident = [
        mark(A, 1, 0),
        mark(A, 1, 100),
        mark(Surface { project: 8, ..A }, 1, 100),
        support(A, 2, 0, 100),
    ];
    assert_eq!(project(0, 100, &coincident).unknown_ms, 100);
    let xs = [
        mark(A, 1, 0),
        mark(A, 1, 100),
        support(A, 2, 0, 100),
        mark(B, 1, 20),
        mark(B, 1, 90),
        support(B, 2, 20, 90),
        obs(1, Some(7), 45, 55),
    ];
    let r = project(0, 100, &xs);
    assert_eq!(r.observed_ms.get(&Some(7)), Some(&10));
    assert_eq!(
        r.candidate_window_ms,
        BTreeMap::from([(None, 60), (Some(7), 30)])
    );
    assert_eq!(r.candidate_mass.values().sum::<u64>() / WEIGHT_SCALE, 90);
    assert_eq!(total(&r), 100);
}
#[test]
fn no_cliff_at_120s_or_taper_boundaries() {
    let f = |g| {
        project(0, g, &[mark(A, 1, 0), mark(A, 1, g), support(A, 2, 0, g)])
            .candidate_mass
            .values()
            .sum::<u64>()
            / WEIGHT_SCALE
    };
    for g in [59_999, 60_000, 119_999, 120_000, 179_999, 180_000] {
        assert!(f(g).abs_diff(f(g + 1)) <= 2, "{g}");
    }
    assert_eq!(f(120_000), 60_000);
    assert_eq!(f(180_000), 0);
    assert_eq!(f(700_000), 0);
}

// A different algorithm: for each millisecond inspect every raw duration and mask directly.
// It does not call the interval/edge implementation, sort inputs or merge spans. This oracle
// checks the observational partition, not the accuracy of the separate corroboration hypothesis.
fn tick_oracle(n: Ms, xs: &[Signal]) -> Partition {
    let mut r = Partition::default();
    for t in 0..n {
        let inside = |s, e| s <= t && t < e;
        if xs
            .iter()
            .any(|s| matches!(*s,Signal::Withheld{start,end} if inside(start,end)))
        {
            r.withheld_ms += 1;
            continue;
        }
        let agent = xs
            .iter()
            .any(|s| matches!(*s,Signal::Agent{start,end} if inside(start,end)));
        if agent {
            r.agent_elapsed_ms += 1;
        }
        let mut owners = BTreeSet::new();
        for &s in xs {
            if let Signal::Observed{device,project,start,end}=s
                && inside(start,end)
                && !xs.iter().any(|s|matches!(*s,Signal::Away{device:d,start:a,end:b} | Signal::Unavailable{device:d,start:a,end:b} if d==device && inside(a,b))) {
                owners.insert(project);
            }
        }
        if !owners.is_empty() {
            let p = if owners.len() == 1 {
                *owners.first().unwrap()
            } else {
                None
            };
            *r.observed_ms.entry(p).or_default() += 1;
        } else if agent {
            r.agent_context_only_ms += 1;
        } else {
            r.unknown_ms += 1;
        }
    }
    r
}

#[test]
fn differential_per_tick_oracle_1024_generated_traces() {
    for seed in 1..=1024u32 {
        let mut state = seed;
        let mut next = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            state >> 8
        };
        let mut xs = Vec::new();
        for _ in 0..30 {
            let start = next() % 45;
            let end = if next() % 7 == 0 {
                start.saturating_sub(1)
            } else {
                start + next() % 11
            };
            let device = next() % 3;
            let id = next() % 5;
            xs.push(match next() % 10 {
                0..=4 => obs(device, (id > 0).then_some(id), start, end),
                5 | 6 => Signal::Agent { start, end },
                7 => Signal::Away { device, start, end },
                8 => Signal::Unavailable { device, start, end },
                _ => Signal::Withheld { start, end },
            });
        }
        let r = project(0, 40, &xs);
        assert_eq!(r, tick_oracle(40, &xs), "seed {seed}");
        xs.extend_from_within(0..5);
        xs.reverse();
        assert_eq!(
            r,
            project(0, 40, &xs),
            "permutation/duplicates, seed {seed}"
        );
        assert_eq!(total(&r), 40);
    }
}

#[test]
fn privacy_boundary_breaks_a_bridge_even_when_cropped_from_the_report() {
    let full = [
        mark(A, 1, 0),
        mark(A, 1, 100),
        support(A, 2, 0, 100),
        Signal::Withheld { start: 10, end: 20 },
    ];
    let r = project(50, 100, &full);
    assert_eq!(r.unknown_ms, 50);
    assert!(r.candidate_mass.is_empty());
}

#[test]
fn only_full_gap_provenance_counts_not_volume_or_within_span_rounding() {
    let surface = Surface {
        device: 2,
        project: 7,
        epoch: 99,
    };
    let xs = [
        mark(A, 1, 0),
        mark(A, 1, 119_999),
        support(A, 2, 0, 119_999),
        mark(surface, 1, 0),
        mark(surface, 1, 119_999),
        support(surface, 2, 0, 119_999),
    ];
    let full = project(0, 119_999, &xs);
    assert_eq!(full.candidate_window_ms.get(&Some(7)), Some(&119_999));
    let one = project(0, 119_999, &xs[..3]);
    assert_eq!(full, one, "second device does not double inference");
    let a = project(0, 1, &xs);
    let b = project(1, 119_999, &xs);
    assert_eq!(
        full.candidate_mass[&Some(7)],
        a.candidate_mass[&Some(7)] + b.candidate_mass[&Some(7)]
    );
}

#[test]
fn empty_or_reversed_report_and_largest_offsets_are_defined() {
    assert_eq!(project(9, 8, &[]), Partition::default());
    let r = project(
        0,
        u32::MAX,
        &[
            obs(4, None, 0, u32::MAX),
            Signal::Agent { start: 1, end: 0 },
        ],
    );
    assert_eq!(r.observed_ms.get(&None), Some(&u64::from(u32::MAX)));
    assert_eq!(r.agent_elapsed_ms, 0);
}

#[test]
fn full_context_at_cutoff_is_not_the_quantity_estimated_as_human_work() {
    let at = |g| project(0, g, &[mark(A, 1, 0), mark(A, 1, g), support(A, 2, 0, g)]);
    let just_before = at(179_999);
    let cutoff = at(180_000);
    assert_eq!(just_before.candidate_window_ms[&Some(7)], 179_999);
    assert_eq!(cutoff.unknown_ms, 180_000);
    assert_eq!(just_before.candidate_mass[&Some(7)] / WEIGHT_SCALE, 1);
    assert!(cutoff.candidate_mass.is_empty());
    // Hypothetical weighted mass is intentionally not monotone in the length of the unobserved gap.
    assert!(at(150_000).candidate_mass[&Some(7)] < at(120_000).candidate_mass[&Some(7)]);
}
