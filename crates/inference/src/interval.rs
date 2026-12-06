// SPDX-License-Identifier: AGPL-3.0-only
//! Integer millisecond intervals. Elapsed-time overlap is how precision and recall are measured here
//! (PRD v4 7.2, 9.3), so the arithmetic is half-open, sorted and total.

use serde::{Deserialize, Serialize};

/// `[start_ms, end_ms)`. An empty interval does not exist.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Interval {
    pub start_ms: i64,
    pub end_ms: i64,
}

impl Interval {
    pub fn new(start_ms: i64, end_ms: i64) -> Option<Self> {
        (end_ms > start_ms).then_some(Interval { start_ms, end_ms })
    }

    pub fn len(self) -> i64 {
        self.end_ms - self.start_ms
    }

    pub fn intersects(self, other: Self) -> Option<Self> {
        Interval::new(
            self.start_ms.max(other.start_ms),
            self.end_ms.min(other.end_ms),
        )
    }

    pub fn contains(self, at_ms: i64) -> bool {
        at_ms >= self.start_ms && at_ms < self.end_ms
    }
}

/// Sorted, merged, with touching intervals joined.
pub fn normalize(intervals: impl IntoIterator<Item = Interval>) -> Vec<Interval> {
    let mut sorted: Vec<Interval> = intervals.into_iter().filter(|i| i.len() > 0).collect();
    sorted.sort_unstable();
    let mut merged: Vec<Interval> = Vec::with_capacity(sorted.len());
    for interval in sorted {
        match merged.last_mut() {
            Some(last) if interval.start_ms <= last.end_ms => {
                last.end_ms = last.end_ms.max(interval.end_ms);
            }
            _ => merged.push(interval),
        }
    }
    merged
}

pub fn union(intervals: impl IntoIterator<Item = Interval>) -> Vec<Interval> {
    normalize(intervals)
}

/// The overlap of two interval sets.
pub fn intersect(a: &[Interval], b: &[Interval]) -> Vec<Interval> {
    let (a, b) = (normalize(a.iter().copied()), normalize(b.iter().copied()));
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if let Some(part) = a[i].intersects(b[j]) {
            out.push(part);
        }
        if a[i].end_ms <= b[j].end_ms {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

/// What is in `from` but not in `minus`.
pub fn subtract(from: &[Interval], minus: &[Interval]) -> Vec<Interval> {
    let minus = normalize(minus.iter().copied());
    let mut out = Vec::new();
    for interval in normalize(from.iter().copied()) {
        let mut start = interval.start_ms;
        for cut in &minus {
            if cut.end_ms <= start {
                continue;
            }
            if cut.start_ms >= interval.end_ms {
                break;
            }
            if let Some(head) = Interval::new(start, cut.start_ms) {
                out.push(head);
            }
            start = start.max(cut.end_ms);
        }
        if let Some(tail) = Interval::new(start, interval.end_ms) {
            out.push(tail);
        }
    }
    out
}

pub fn measure(intervals: &[Interval]) -> i64 {
    intervals.iter().map(|i| i.len()).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn iv(start: i64, end: i64) -> Interval {
        Interval::new(start, end).expect("a test interval")
    }

    /// Built directly, past the constructor, to show `normalize` drops it.
    fn degenerate(start: i64, end: i64) -> Interval {
        Interval {
            start_ms: start,
            end_ms: end,
        }
    }

    #[test]
    fn normalize_sorts_merges_and_joins_touching() {
        let merged = normalize([iv(30, 40), iv(0, 10), iv(5, 25), degenerate(50, 50)]);
        assert_eq!(merged, vec![iv(0, 25), iv(30, 40)]);
        assert_eq!(measure(&merged), 35);
    }

    #[test]
    fn intersect_and_subtract_are_complements() {
        let a = [iv(0, 100), iv(120, 160)];
        let b = [iv(50, 130)];
        assert_eq!(intersect(&a, &b), vec![iv(50, 100), iv(120, 130)]);
        assert_eq!(subtract(&a, &b), vec![iv(0, 50), iv(130, 160)]);
        assert_eq!(
            measure(&intersect(&a, &b)) + measure(&subtract(&a, &b)),
            measure(&a)
        );
        // Nothing subtracted, and everything subtracted.
        assert_eq!(subtract(&a, &[]), a.to_vec());
        assert_eq!(subtract(&a, &[iv(-1000, 1000)]), vec![]);
        assert_eq!(intersect(&a, &[iv(200, 300)]), vec![]);
    }

    #[test]
    fn an_empty_interval_cannot_be_built() {
        assert_eq!(Interval::new(10, 10), None);
        assert_eq!(Interval::new(10, 9), None);
        assert_eq!(iv(0, 5).len(), 5);
        assert!(iv(0, 5).contains(4));
        assert!(!iv(0, 5).contains(5));
    }
}
