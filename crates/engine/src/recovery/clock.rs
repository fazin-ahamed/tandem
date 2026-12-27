// SPDX-License-Identifier: AGPL-3.0-only
//! Conditional, duration-only bounds for a private shadow experiment.
//! No deserializer, ledger path, timestamp reconstruction or implied credit.
use crate::{Span, span::subtract, union};
use std::collections::BTreeSet;
use uuid::Uuid;

/// An internally resolved, consented mask of actual project-bound input. The
/// caller must independently establish one constant offset in the closed range
/// for this whole epoch. Drift, missing scope or a revoked grant means abstain.
pub struct ClockMask<'a> {
    pub epoch: Uuid,
    pub input: &'a [Span],
    pub offset_ms: (i64, i64),
}

/// One scoped selection. All masks must refer to the same person and project.
/// Exclude the entire account's credited support, including other projects and
/// partially weighted spans, plus any ineligible or uncertain portions of W.
/// The returned floor never identifies *where* it occurred. Do not add bounds
/// computed for overlapping windows, devices or projects. Exhausting the
/// optional refinement budget falls back to the best single-epoch floor.
pub fn duration_floor(
    window: Span,
    excluded: &[Span],
    masks: &[ClockMask<'_>],
    cuts: &[i64],
) -> Option<i64> {
    const LIMIT: usize = 4096;
    let invalid = |s: &Span| s.start < 0 || s.is_empty();
    if invalid(&window)
        || masks.is_empty()
        || masks.len() > 16
        || cuts.len() > 16
        || excluded.len() > LIMIT
        || excluded.iter().any(invalid)
        || cuts.iter().any(|&x| x <= window.start || x >= window.end)
    {
        return None;
    }
    let mut ids = BTreeSet::new();
    let mut count = 0;
    let mut inputs = Vec::new();
    for mask in masks {
        let (lo, hi) = mask.offset_ms;
        if mask.epoch.is_nil()
            || !ids.insert(mask.epoch)
            || lo > hi
            || mask.input.is_empty()
            || mask.input.len() > LIMIT - count
        {
            return None;
        }
        count += mask.input.len();
        for s in mask.input {
            if invalid(s) || s.start.checked_add(lo)? < 0 {
                return None;
            }
            s.end.checked_add(hi)?;
        }
        inputs.push((union(mask.input.iter().copied()), lo, hi));
    }
    let holes = union(excluded.iter().copied());
    let mut points = vec![window.start, window.end];
    if inputs.len() > 1 {
        points.extend_from_slice(cuts);
        points.sort_unstable();
        points.dedup();
    }
    // For any actual offsets the global union dominates every individual
    // epoch on each cell. Sum only across disjoint cells. Maximize over all
    // partitions of the supplied grid, including the uncut window. This is
    // conservative even when offsets are correlated across devices.
    let mut budget = 262_144_usize;
    let free = subtract(window, &holes);
    let mut base = 0;
    for (input, lo, hi) in &inputs {
        base = base.max(minimum(input, &free, *lo, *hi, &mut budget)?);
    }
    let mut best = vec![0_i64; points.len()];
    best[points.len() - 1] = base;
    for j in 1..points.len() {
        for i in 0..j {
            if i == 0 && j == points.len() - 1 {
                continue;
            }
            let free = subtract(Span::new(points[i], points[j]), &holes);
            for (input, lo, hi) in &inputs {
                let Some(floor) = minimum(input, &free, *lo, *hi, &mut budget) else {
                    return Some(base);
                };
                best[j] = best[j].max(best[i].checked_add(floor)?);
            }
        }
    }
    best.last().copied()
}

// Overlap of [a+d,b+d) with [c,e) is a continuous trapezoid. Its
// slope changes by +1,-1,-1,+1 at c-b,c-a,e-b,e-a respectively.
// Disjoint unions make overlaps additive. Integrate the sum once, taking
// minima at knots and both endpoints. No grid approximation within an epoch.
fn minimum(input: &[Span], free: &[Span], lo: i64, hi: i64, budget: &mut usize) -> Option<i64> {
    let (mut value, mut slope) = (0_i128, 0_i128);
    let mut knots = vec![];
    for s in input {
        let first = free.partition_point(|p| p.end <= s.start + lo);
        for p in free[first..].iter().take_while(|p| p.start < s.end + hi) {
            *budget = budget.checked_sub(1)?;
            for (x, k) in [
                (p.start - s.end, 1),
                (p.start - s.start, -1),
                (p.end - s.end, -1),
                (p.end - s.start, 1),
            ] {
                if x <= lo {
                    value += (i128::from(lo) - i128::from(x)) * k;
                    slope += k;
                } else if x < hi {
                    knots.push((x, k));
                }
            }
        }
    }
    knots.sort_unstable();
    let (mut at, mut low) = (lo, value);
    for (x, k) in knots.into_iter().chain([(hi, 0)]) {
        value += slope * (i128::from(x) - i128::from(at));
        low = low.min(value);
        slope += k;
        at = x;
    }
    i64::try_from(low).ok().filter(|v| *v >= 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn epoch(id: u128, input: &[Span]) -> ClockMask<'_> {
        ClockMask {
            epoch: Uuid::from_u128(id),
            input,
            offset_ms: (-2, 2),
        }
    }
    #[test]
    fn joint_floor_does_not_stack_concurrent_devices_or_assign_positions() {
        let w = Span::new(0, 30);
        let a = [Span::new(5, 10)];
        let b = [Span::new(20, 25)];
        let solve = |other: &[Span], cuts: &[i64]| {
            duration_floor(w, &[], &[epoch(1, &a), epoch(2, other)], cuts)
        };
        assert_eq!(solve(&a, &[15]), Some(5)); // same observations on two devices
        assert_eq!(solve(&b, &[]), Some(5)); // best single witness
        assert_eq!(solve(&b, &[15]), Some(10)); // disjoint witnesses
        assert_eq!(duration_floor(w, &[w], &[epoch(1, &a)], &[]), Some(0));
        assert_eq!(
            duration_floor(w, &[], &[epoch(1, &a), epoch(1, &b)], &[]),
            None
        );
        assert_eq!(duration_floor(w, &[], &[], &[]), None);
        assert_eq!(
            duration_floor(w, &[], &[epoch(1, &[Span::new(0, 1)])], &[]),
            None
        );
        assert_eq!(
            duration_floor(w, &[], &[epoch(1, &[Span::new(5, i64::MAX)])], &[]),
            None
        );
        let dense: Vec<_> = (1..=800).map(|i| Span::new(3 * i, 3 * i + 1)).collect();
        let mut expensive = epoch(1, &dense);
        expensive.offset_ms = (0, 3000);
        assert_eq!(
            duration_floor(Span::new(0, 6000), &dense, &[expensive], &[]),
            None
        );
    }

    #[test]
    fn optional_cuts_cannot_erase_the_uncut_bound() {
        let input: Vec<_> = (0..4096).map(|i| Span::new(10 * i, 10 * i + 1)).collect();
        let (a, b) = input.split_at(2048);
        let masks = [
            ClockMask {
                offset_ms: (0, 0),
                ..epoch(1, a)
            },
            ClockMask {
                offset_ms: (0, 0),
                ..epoch(2, b)
            },
        ];
        let cuts: Vec<_> = (1..=8).chain(40950..=40957).collect();
        assert_eq!(
            duration_floor(Span::new(0, 40960), &[], &masks, &cuts),
            Some(2048)
        );
    }

    // Independent half-millisecond occupancy bitsets. Compare every admissible
    // offset pair, without the interval or union helpers used by the solver.
    #[test]
    fn paired_half_tick_oracle() {
        let mut seed = 91351_u64;
        let mut mask = || {
            (0..4)
                .map(|_| {
                    seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                    let start = 3 + (seed >> 32) as i64 % 23;
                    Span::new(start, start + 1 + (seed >> 12) as i64 % 6)
                })
                .collect::<Vec<_>>()
        };
        let window = Span::new(4, 26);
        let occupancy = |input: &[Span], offset: i64| {
            (8..52).fold(0_u64, |bits, t| {
                if input
                    .iter()
                    .any(|s| 2 * s.start + offset <= t && t < 2 * s.end + offset)
                {
                    bits | (1 << t)
                } else {
                    bits
                }
            })
        };
        let (mut stronger, mut tight, mut exact_better) = (0, 0, 0);
        for _ in 0..4096 {
            let (a, b, blocked) = (mask(), mask(), mask());
            let free = !occupancy(&blocked, 0);
            let all = |m: &[Span]| (-4..=4).map(|d| occupancy(m, d) & free).collect::<Vec<_>>();
            let (xs, ys) = (all(&a), all(&b));
            let single =
                |m: &[Span]| duration_floor(window, &blocked, &[epoch(1, m)], &[]).unwrap();
            let left = single(&a);
            assert_eq!(
                2 * left,
                xs.iter().map(|x| x.count_ones() as i64).min().unwrap()
            );
            let fixed = xs.iter().fold(u64::MAX, |x, y| x & y).count_ones() as i64;
            exact_better += i32::from(2 * left > fixed);
            let truth = xs
                .iter()
                .flat_map(|x| ys.iter().map(move |y| (x | y).count_ones() as i64))
                .min()
                .unwrap();
            let joint = duration_floor(
                window,
                &blocked,
                &[epoch(1, &a), epoch(2, &b)],
                &[9, 14, 19, 24],
            )
            .unwrap();
            let base = left.max(single(&b));
            assert!(base <= joint && joint * 2 <= truth);
            stronger += i32::from(joint > base);
            tight += i32::from(joint * 2 == truth);
        }
        eprintln!(
            "4096 worlds: single beats fixed {exact_better}, partition beats max {stronger}, joint equals enumerated {tight}"
        );
        assert!(stronger > 0 && exact_better > 0 && tight < 4096);
    }
}
