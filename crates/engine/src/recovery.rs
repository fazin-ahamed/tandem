// SPDX-License-Identifier: AGPL-3.0-only
//! Private experiments. Never publish these results as a ledger.
use crate::{CreditSpan, Policy, Span, credit, prepare, reconstruct, union};
use std::collections::BTreeSet;
use tandem_events::Event;

pub mod clock;
pub mod decision;

/// Same input canonicalization, conflicts and account clock as the published computation.
/// Return spans only, so the alternate result cannot masquerade as a signed policy/revision.
pub fn scoped_review(events: &[Event], cutoff: i64) -> Vec<CreditSpan> {
    let policy = Policy::published_strict();
    let prepared = prepare(events, cutoff, |_, _| {});
    let r = reconstruct::with_review_scope(&prepared.ordered, &policy, cutoff, true);
    credit::resolve(&r.candidates, &r.opportunities, &r.closed, &[], &policy).spans
}

/// Minimum *additional* milliseconds needed to satisfy all (window, duration) constraints
/// on one account clock. Inputs must share one eligibility mask. Resolve identity, revisions
/// and consent before calling. A bound on an estimate remains conditional on that estimate.
/// None means inconsistent evidence. There is deliberately no inferred timeline output.
pub fn minimum_extra(known: &[Span], forbidden: &[Span], claims: &[(Span, i64)]) -> Option<i64> {
    let valid = |s: &Span| s.start >= 0 && s.start < s.end;
    if !known.iter().chain(forbidden).all(valid)
        || claims
            .iter()
            .any(|(s, d)| !valid(s) || *d < 0 || *d > s.len())
    {
        return None;
    }
    let known = union(known.iter().copied());
    let forbidden = union(forbidden.iter().copied());
    let mut points: Vec<_> = known
        .iter()
        .chain(&forbidden)
        .chain(claims.iter().map(|c| &c.0))
        .flat_map(|s| [s.start, s.end])
        .collect();
    points.sort_unstable();
    points.dedup();
    let mut space = vec![0; points.len()];
    let mut free = BTreeSet::new();
    let mut used = Prefix(vec![0; points.len() + 1]);
    let inside = |v: &[Span], at| {
        v.get(v.partition_point(|s| s.end <= at))
            .is_some_and(|s| s.contains(at))
    };
    for (i, p) in points.windows(2).enumerate() {
        let blocked = inside(&forbidden, p[0]);
        if inside(&known, p[0]) {
            if blocked {
                return None;
            }
            used.add(i, p[1] - p[0]);
        } else if !blocked {
            space[i] = p[1] - p[0];
            free.insert(i);
        }
    }
    let mut sorted = claims.to_vec();
    sorted.sort_unstable_by_key(|(s, _)| (s.end, s.start));
    let mut extra = 0;
    for (s, d) in sorted {
        let l = points.binary_search(&s.start).ok()?;
        let r = points.binary_search(&s.end).ok()?;
        let mut need = d - (used.before(r) - used.before(l));
        // The rightmost available space can satisfy every later-ending claim
        // that an earlier position in this window could have satisfied.
        while need > 0 {
            let i = *free.range(l..r).next_back()?;
            let take = need.min(space[i]);
            used.add(i, take);
            need -= take;
            extra += take;
            space[i] -= take;
            if space[i] == 0 {
                free.remove(&i);
            }
        }
    }
    Some(extra)
}

// Fenwick tree over endpoint cells. Each full cell leaves the free set once.
struct Prefix(Vec<i64>);
impl Prefix {
    fn add(&mut self, cell: usize, amount: i64) {
        let mut i = cell + 1;
        while i < self.0.len() {
            self.0[i] += amount;
            i += i & i.wrapping_neg();
        }
    }
    fn before(&self, mut i: usize) -> i64 {
        let mut n = 0;
        while i > 0 {
            n += self.0[i];
            i &= i - 1;
        }
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matches_exhaustive_minimum_with_holes_and_duplicates() {
        let spans = |mask: u32| {
            (0..5)
                .filter(|i| mask & (1 << i) != 0)
                .map(|i| Span::new(i, i + 1))
                .collect::<Vec<_>>()
        };
        for known in 0u32..32 {
            for forbidden in 0u32..32 {
                if known & forbidden != 0 {
                    continue;
                }
                for a in 0..=3 {
                    for b in 0..=3 {
                        let claims = [
                            (Span::new(2, 5), b),
                            (Span::new(0, 3), a),
                            (Span::new(2, 5), b),
                        ];
                        let oracle = (0u32..32)
                            .filter(|m| {
                                m & forbidden == 0
                                    && m & known == known
                                    && (m & 7).count_ones() as i64 >= a
                                    && (m & 28).count_ones() as i64 >= b
                            })
                            .map(|m| (m ^ known).count_ones() as i64)
                            .min();
                        assert_eq!(
                            minimum_extra(&spans(known), &spans(forbidden), &claims),
                            oracle
                        );
                    }
                }
            }
        }
        let s = Span::new(0, 100);
        assert_eq!(minimum_extra(&[s], &[s], &[]), None);
        assert_eq!(minimum_extra(&[], &[], &[(s, 101)]), None);
        assert_eq!(
            minimum_extra(&[], &[], &[(Span::new(i64::MIN, 1), 0)]),
            None
        );
    }
}
