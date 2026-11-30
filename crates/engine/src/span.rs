// SPDX-License-Identifier: AGPL-3.0-only
//! Half-open millisecond intervals [start, end).

use serde::{Deserialize, Serialize};

pub const DAY_MS: i64 = 86_400_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Span {
    pub start: i64,
    pub end: i64,
}

impl Span {
    pub fn new(start: i64, end: i64) -> Self {
        Span { start, end }
    }

    pub fn len(&self) -> i64 {
        (self.end - self.start).max(0)
    }

    pub fn is_empty(&self) -> bool {
        self.end <= self.start
    }

    pub fn clip(&self, other: Span) -> Option<Span> {
        let clipped = Span::new(self.start.max(other.start), self.end.min(other.end));
        (!clipped.is_empty()).then_some(clipped)
    }

    pub fn contains(&self, at: i64) -> bool {
        self.start <= at && at < self.end
    }
}

/// Sorted, disjoint, with touching spans joined.
pub fn union(spans: impl IntoIterator<Item = Span>) -> Vec<Span> {
    let mut sorted: Vec<Span> = spans.into_iter().filter(|s| !s.is_empty()).collect();
    sorted.sort_unstable();
    let mut out: Vec<Span> = Vec::with_capacity(sorted.len());
    for span in sorted {
        match out.last_mut() {
            Some(last) if span.start <= last.end => last.end = last.end.max(span.end),
            _ => out.push(span),
        }
    }
    out
}

pub fn measure(spans: &[Span]) -> i64 {
    spans.iter().map(Span::len).sum()
}

/// The parts of `span` not covered by `holes`, which must come from `union`.
pub fn subtract(span: Span, holes: &[Span]) -> Vec<Span> {
    let mut out = Vec::new();
    let mut at = span.start;
    let first = holes.partition_point(|h| h.end <= span.start);
    for hole in &holes[first..] {
        if hole.start >= span.end {
            break;
        }
        if hole.start > at {
            out.push(Span::new(at, hole.start));
        }
        at = at.max(hole.end);
    }
    if at < span.end {
        out.push(Span::new(at, span.end));
    }
    out
}

/// Whether any of `holes` (from `union`) starts or lies within [from, to].
pub fn touches(holes: &[Span], from: i64, to: i64) -> bool {
    let first = holes.partition_point(|h| h.end <= from);
    holes.get(first).is_some_and(|h| h.start <= to)
}

/// Every maximal stretch over which the set of covering items stays the same, with the indexes covering it.
pub fn segments<T>(
    items: &[T],
    span_of: impl Fn(&T) -> Span,
    mut each: impl FnMut(Span, &[usize]),
) {
    let mut edges: Vec<(i64, bool, usize)> = Vec::with_capacity(items.len() * 2);
    for (index, item) in items.iter().enumerate() {
        let span = span_of(item);
        if !span.is_empty() {
            edges.push((span.start, true, index));
            edges.push((span.end, false, index));
        }
    }
    // At one instant, ends come before starts.
    edges.sort_unstable();
    let mut active: std::collections::BTreeSet<usize> = Default::default();
    let mut at = 0;
    let mut i = 0;
    let mut covering = Vec::new();
    while i < edges.len() {
        let time = edges[i].0;
        if !active.is_empty() && time > at {
            covering.clear();
            covering.extend(active.iter().copied());
            each(Span::new(at, time), &covering);
        }
        while i < edges.len() && edges[i].0 == time {
            let (_, start, index) = edges[i];
            if start {
                active.insert(index);
            } else {
                active.remove(&index);
            }
            i += 1;
        }
        at = time;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn union_subtract_and_segments() {
        let s = |a, b| Span::new(a, b);
        assert_eq!(
            union([s(5, 7), s(0, 2), s(2, 3), s(6, 9), s(4, 4)]),
            vec![s(0, 3), s(5, 9)]
        );
        assert_eq!(
            subtract(s(0, 10), &[s(2, 3), s(5, 6), s(9, 12)]),
            vec![s(0, 2), s(3, 5), s(6, 9)]
        );
        assert!(touches(&[s(5, 6)], 0, 5) && !touches(&[s(5, 6)], 6, 9));
        let items = [s(0, 4), s(2, 6), s(6, 7)];
        let mut seen = Vec::new();
        segments(
            &items,
            |x| *x,
            |span, active| seen.push((span.start, span.end, active.to_vec())),
        );
        assert_eq!(
            seen,
            vec![
                (0, 2, vec![0]),
                (2, 4, vec![0, 1]),
                (4, 6, vec![1]),
                (6, 7, vec![2])
            ]
        );
    }
}
