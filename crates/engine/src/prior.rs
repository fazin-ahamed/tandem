// SPDX-License-Identifier: AGPL-3.0-only
//! The experimental productive-time estimate, `prior-v1` (PRD v4 7.2, 7.4, 7.5).
//!
//! **Uncalibrated.** Every weight here was chosen by hand. No labelled data exists, so none of them has been
//! checked against what people actually did. The figure is for its owner to compare, never for a reward.
//!
//! Three parts, all from the same reconstruction the counted figure uses:
//!
//! 1. Counted time: exactly the published ledger's spans, at full weight.
//! 2. Quiet thinking: a gap longer than the counted bridge, with your activity on the same project on both
//!    sides, no lock, sleep or pause, and no sign of another project. Longer gaps weigh less.
//! 3. Owned delegation: agent execution that moved the work on, on a task you directed before it and judged
//!    after it. Repeats, approval waits and unevaluated runs add nothing.
//!
//! The weighted ledger resolves every instant once across projects, so no moment is counted twice.

use crate::credit::{self, owned_delegation};
use crate::policy::{Allowance, Policy};
use crate::reason::Reason;
use crate::reconstruct::{Reconstruction, reconstruct};
use crate::span::{Span, subtract, union};
use crate::weighted::{
    EstimateSegment, LanePolicy, PPM_SCALE, WeightedError, WeightedLedger, allocate,
};
use std::collections::BTreeMap;
use tandem_events::Event;
use uuid::Uuid;

pub const VERSION: &str = "prior-v1";

/// (longest gap this weight covers, weight in ppm). Beyond the last entry a gap earns nothing.
pub const QUIET: [(i64, u32); 3] = [(300_000, 700_000), (600_000, 400_000), (900_000, 200_000)];
/// Delegated execution you directed and judged.
pub const DELEGATED_PPM: u32 = 500_000;
/// The same, when you then edited or tested that task's own work.
pub const DELEGATED_ACTED_PPM: u32 = 800_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Breakdown {
    /// The published rules' time.
    pub counted_ms: i64,
    pub quiet_ms: i64,
    pub delegated_ms: i64,
    /// Directed runs still waiting for you to look. Not part of any total.
    pub pending_ms: i64,
}

impl Breakdown {
    pub fn human_ms(&self) -> i64 {
        self.counted_ms + self.quiet_ms
    }

    pub fn total_ms(&self) -> i64 {
        self.human_ms() + self.delegated_ms
    }
}

pub struct PriorEstimate {
    ledger: WeightedLedger,
    pending: Vec<(Uuid, Span)>,
    /// The earliest event read. Anything older is not covered by this estimate.
    pub covered_from_ms: Option<i64>,
}

impl PriorEstimate {
    /// How much it holds, for a caller that keeps estimates.
    pub fn span_count(&self) -> usize {
        self.ledger.spans.len() + self.pending.len()
    }

    pub fn breakdown(&self, project: Option<Uuid>, window: Span) -> Breakdown {
        let wanted = |p: Uuid| project.is_none_or(|q| q == p);
        let mut out = Breakdown::default();
        for span in self.ledger.spans.iter().filter(|s| wanted(s.project)) {
            let part = span.credit(window);
            out.delegated_ms += part.delegated_ms;
            // Quiet weights are all below one, so full weight can only be counted time.
            if span.weight_ppm == PPM_SCALE {
                out.counted_ms += part.human_ms;
            } else {
                out.quiet_ms += part.human_ms;
            }
        }
        let waiting = union(
            self.pending
                .iter()
                .filter(|(p, _)| wanted(*p))
                .filter_map(|(_, s)| s.clip(window)),
        );
        out.pending_ms = waiting.iter().map(Span::len).sum();
        out
    }
}

/// `published` decides the counted part. `events` belong to one person and may repeat or arrive in any order.
pub fn estimate(
    user: Uuid,
    events: &[Event],
    published: &Policy,
    cutoff_ms: i64,
) -> Result<PriorEstimate, WeightedError> {
    let delegation = Policy::diminishing();
    let Allowance::Diminishing(rules) = &delegation.allowance else {
        unreachable!("the built-in delegated policy is diminishing");
    };
    let (kept, _) = crate::ordered_events(events, cutoff_ms);
    let ordered: Vec<&Event> = kept.iter().map(|(e, _)| *e).collect();
    let covered_from_ms = ordered.first().map(|e| e.envelope.occurred_at_ms);

    let base = reconstruct(&ordered, published, cutoff_ms);
    let counted = credit::resolve(
        &base.candidates,
        &base.opportunities,
        &base.closed,
        &[],
        published,
    )
    .spans;
    let occupied = union(base.candidates.iter().map(|c| c.span));

    let mut claims = Vec::new();
    let mut claim = |span: Span, project, human, delegated, reason| {
        if !span.is_empty() {
            claims.push(EstimateSegment {
                start_ms: span.start,
                end_ms: span.end,
                project,
                eligible_human_ppm: human,
                eligible_delegated_ppm: delegated,
                unknown_ppm: PPM_SCALE - human - delegated,
                reason,
            });
        }
    };
    for span in &counted {
        // A published allowance is not human time, so only human spans are carried over.
        if span.kind.is_human() {
            claim(span.span, span.project, PPM_SCALE, 0, span.reason);
        }
    }
    for (gap, project, weight) in quiet_gaps(&base, published.evidence.bridge_gap_ms) {
        for part in subtract(gap, &occupied) {
            claim(part, project, weight, 0, Reason::TwoSidedBridge);
        }
    }

    let runs = reconstruct(&ordered, &delegation, cutoff_ms);
    let mut pending = Vec::new();
    for owned in owned_delegation(&runs.candidates, &counted, &runs.opportunities, rules) {
        for part in subtract(owned.span, &occupied) {
            if !owned.evaluated {
                pending.push((owned.project, part));
                continue;
            }
            let weight = if owned.acted {
                DELEGATED_ACTED_PPM
            } else {
                DELEGATED_PPM
            };
            claim(part, owned.project, 0, weight, Reason::PolicyDelegation);
        }
    }

    let ledger = allocate(
        user,
        cutoff_ms,
        LanePolicy::DelegationInclusive,
        None,
        &claims,
        &[],
    )?
    .ledger;
    Ok(PriorEstimate {
        ledger,
        pending,
        covered_from_ms,
    })
}

/// Gaps the published rules left empty that still have your work on one project on both sides.
fn quiet_gaps(built: &Reconstruction, bridged_ms: i64) -> Vec<(Span, Uuid, u32)> {
    // A bare approval or interrupt cannot close a gap: the time before it is usually the agent's.
    let mut seen: Vec<_> = built.candidates.iter().filter(|c| !c.click).collect();
    seen.sort_by_key(|c| (c.span.start, c.span.end, c.project));
    let mut working: BTreeMap<Uuid, Vec<Span>> = BTreeMap::new();
    for run in &built.runs {
        working.entry(run.project).or_default().extend(&run.active);
    }
    for spans in working.values_mut() {
        *spans = union(spans.drain(..));
    }
    // Both lists are in time order, so each gap looks only at its own stretch of them.
    let overlaps = |spans: &[Span], gap: Span| {
        let first = spans.partition_point(|s| s.end <= gap.start);
        spans.get(first).is_some_and(|s| s.clip(gap).is_some())
    };
    let focus_from = |from: i64| &built.focus[built.focus.partition_point(|f| f.0 < from)..];
    let mut out = Vec::new();
    let mut last: Option<&credit::Candidate> = None;
    for next in seen {
        if let Some(prev) = last.filter(|p| p.project == next.project) {
            let (from, to) = (prev.span.end, next.span.start);
            let length = to - from;
            let gap = Span::new(from, to);
            let away = overlaps(&built.absent, gap)
                || focus_from(from)
                    .iter()
                    .take_while(|f| f.0 < to)
                    .any(|&(at, p, focused)| at > from && (focused != (p == prev.project)));
            let weight = QUIET.iter().find(|(upto, _)| length <= *upto);
            if let Some(&(_, mut weight)) = weight.filter(|_| length > bridged_ms && !away) {
                // Something to read or watch in the gap: the project in front, or its agent at work.
                let looking = focus_from(from)
                    .iter()
                    .take_while(|f| f.0 <= to)
                    .any(|&(_, p, focused)| focused && p == prev.project)
                    || working
                        .get(&prev.project)
                        .is_some_and(|spans| overlaps(spans, gap));
                if !looking {
                    weight /= 2;
                }
                if matches!((&prev.task, &next.task), (Some(a), Some(b)) if a != b) {
                    weight /= 2;
                }
                out.push((gap, prev.project, weight));
            }
        }
        // Keep whatever reaches furthest, so a point inside a long span does not reopen it.
        last = match last {
            Some(prev) if prev.span.end > next.span.end => Some(prev),
            _ => Some(next),
        };
    }
    out
}
