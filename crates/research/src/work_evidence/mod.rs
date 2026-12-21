// SPDX-License-Identifier: AGPL-3.0-only
//! Research-only replay of one person's **normalized, synthetic** evidence. This does not compute
//! eligibility, measure learning, call a model, or produce an official ledger. It consumes no content,
//! code, prompts, paths, keystrokes, output sizes, outcomes or stable external identifiers.
//!
//! All times are monotonic milliseconds on a shared, bounded replay clock. Different clocks must
//! be aligned before entry; unaligned, unhealthy or missing sources supply no evidence. Intervals
//! are half-open. The estimate is retrospective on this trace. Close the episode on both sides
//! before cropping to a report window; never use an anchor beyond the actual observation cutoff.
//! IDs are replay-local integers, not persisted identifiers. This module deliberately has no adapter
//! from arbitrary `human.activity.span`: a current editor producer, for example, puts a fixed second
//! around a momentary input. Such a duration isn't an observed second.
use std::collections::{BTreeMap, BTreeSet};

pub type Id = u32;
pub type Ms = u32;

/// `epoch` identifies a particular foreground surface *instance*, boot and uninterrupted mapping;
/// a name such as "editor" is not enough. A handoff, remap or loss of coverage ends the epoch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Surface {
    pub device: Id,
    pub project: Id,
    pub epoch: Id,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Continuity {
    Only(Surface),
    Left(Surface),
    Lost,
}
impl Continuity {
    pub(crate) fn excludes(self, scope: Surface) -> bool {
        match self {
            Self::Only(s) => s != scope,
            Self::Left(s) => s == scope,
            Self::Lost => true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Signal {
    /// An actual interaction duration, not a hold after a click or a prompt. None means the
    /// person's observed interval cannot be attributed to one project.
    Observed {
        device: Id,
        project: Option<Id>,
        start: Ms,
        end: Ms,
    },
    /// Qualifying deliberate action on this surface, e.g. selecting an alternative after comparing
    /// results. No interval is awarded for a moment. Passive polls, a bare approve click, tests
    /// completing and agent actions must never be inserted here.
    Action {
        surface: Surface,
        source: Id,
        at: Ms,
    },
    /// This family reported a coverage gap without trustworthy endpoints. It cannot witness
    /// continuous support in this replay. Its actual point observations, and other families'
    /// support, remain admissible; silence isn't device or person absence.
    UnlocatedGap { device: Id, source: Id },
    /// Continuous project-linked context from a verified *independent evidence family*: e.g.
    /// a bounded, foreground comparison/review episode maintained by a separate adapter. A focus
    /// bit, presence poll, process runtime, or a copy of the action stream does NOT qualify.
    /// The normalizer must assign the same source ID to mirrors of the same underlying evidence.
    Support {
        surface: Surface,
        source: Id,
        start: Ms,
        end: Ms,
    },
    /// Zero-length, negative-only evidence: a scoped foreground change, or loss of continuity. It can veto an interpolation but never supplies an anchor or a duration.
    /// For example, a verified switch to B interrupts an A episode without saying anyone worked on B.
    Fence {
        device: Id,
        at: Ms,
        rule: Continuity,
    },
    /// Coverage is unavailable on this device over this bounded replay range. Masks this device
    /// like Away but does not assert the user or even the device was absent the whole time.
    Unavailable { device: Id, start: Ms, end: Ms },
    /// On THIS device only; cannot establish absence from a different device or offline work.
    Away { device: Id, start: Ms, end: Ms },
    /// Confirmed execution only, not queue time or a liveness extension. Cannot authorize human time.
    Agent { start: Ms, end: Ms },
    /// Explicit whole-person opt-out for this synthetic replay, not a guessed absence. A
    /// normalization/collection layer must enforce privacy upstream; this projection is not it.
    Withheld { start: Ms, end: Ms },
}

/// A hypothesis for testing, not coefficients fitted to what real people did. Weight is 1 through
/// 60 seconds, falling continuously to 0 at 180s. Never interpolate outside two real actions.
pub const WEIGHT_SCALE: u64 = 120_000;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Partition {
    /// Primary disjoint categories are observed, candidate WINDOW, unknown, agent context only and
    /// withheld. None is one unassigned bucket; overlapping projects do not earn a copy each.
    pub observed_ms: BTreeMap<Option<Id>, u64>,
    /// Diagnostic only, never "estimated minutes": a fully supported gap below the 180-second
    /// horizon is eligible in full even if its weight is tiny. At the horizon its full window
    /// becomes unknown; this categorical transition does not imply a jump in human effort.
    pub candidate_window_ms: BTreeMap<Option<Id>, u64>,
    /// Numerator in ms * WEIGHT_SCALE. Divide after summation, never per fragment. The resulting
    /// duration does not exceed the eligible window; it is a hypothesis, not measured time or
    /// a claim about when exactly within the window a person was thinking. Longer gaps can yield
    /// LESS mass: near the 180s horizon, one added ms changes weighted mass by at most about
    /// 1.5 ms for an uninterrupted single pair. Changed sources or anchors can change eligibility.
    pub candidate_mass: BTreeMap<Option<Id>, u64>,
    /// No admitted person evidence, eligible context, agent interval or opt-out covered this time.
    /// Zero here does NOT mean zero uncertainty about the person’s actual work.
    pub unknown_ms: u64,
    /// Only machine execution is evidenced. The human might still have been working offline.
    pub agent_context_only_ms: u64,
    /// Orthogonal diagnostic: overlaps person time, never add it to any primary category.
    pub agent_elapsed_ms: u64,
    pub withheld_ms: u64,
}

type Ranges = Vec<(Ms, Ms)>;

// Remove duplicates and merge adjacent intervals from the SAME provenance; never extend an endpoint.
fn merge(spans: &mut Ranges) {
    spans.retain(|&(lo, hi)| lo < hi);
    spans.sort_unstable();
    let mut n = 0;
    for i in 0..spans.len() {
        let (lo, hi) = spans[i];
        if n > 0 && spans[n - 1].1 >= lo {
            spans[n - 1].1 = spans[n - 1].1.max(hi);
        } else {
            spans[n] = (lo, hi);
            n += 1;
        }
    }
    spans.truncate(n);
}

fn overlaps(spans: &[(Ms, Ms)], lo: Ms, hi: Ms, include_right: bool) -> bool {
    spans
        .get(spans.partition_point(|&(_, b)| b <= lo))
        .is_some_and(|&(a, _)| a < hi || (include_right && a == hi))
}

fn covers(spans: &[(Ms, Ms)], lo: Ms, hi: Ms) -> bool {
    spans
        .get(spans.partition_point(|&(_, b)| b <= lo))
        .is_some_and(|&(a, b)| a <= lo && hi <= b)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Lane {
    Observed(Option<Id>),
    Candidate(Id, u64),
    Agent,
    Withheld,
}

type Edges = BTreeMap<Ms, Vec<(Lane, bool)>>;
struct Sweep {
    start: Ms,
    end: Ms,
    edges: Edges,
}
impl Sweep {
    fn add(&mut self, lane: Lane, lo: Ms, hi: Ms) {
        let (lo, hi) = (lo.max(self.start), hi.min(self.end));
        if lo < hi {
            self.edges.entry(lo).or_default().push((lane, true));
            self.edges.entry(hi).or_default().push((lane, false));
        }
    }

    fn finish(mut self) -> Partition {
        let mut r = Partition::default();
        self.edges.entry(self.end).or_default();
        let mut active: BTreeMap<Lane, usize> = BTreeMap::new();
        let mut at = self.start;
        for (t, edges) in self.edges {
            if at < t {
                let len = u64::from(t - at);
                if active.contains_key(&Lane::Withheld) {
                    r.withheld_ms += len;
                } else {
                    let agent = active.contains_key(&Lane::Agent);
                    if agent {
                        r.agent_elapsed_ms += len;
                    }
                    let mut measured = active.keys().filter_map(|l| match l {
                        Lane::Observed(p) => Some(*p),
                        _ => None,
                    });
                    if let Some(first) = measured.next() {
                        let p = if measured.all(|p| p == first) {
                            first
                        } else {
                            None
                        };
                        *r.observed_ms.entry(p).or_default() += len;
                    } else {
                        let mut c = active.keys().filter_map(|l| match l {
                            Lane::Candidate(p, n) => Some((*p, *n)),
                            _ => None,
                        });
                        if let Some((first, mut rate)) = c.next() {
                            let mut project = Some(first);
                            for (p, n) in c {
                                if p != first {
                                    project = None;
                                }
                                rate = rate.max(n);
                            }
                            *r.candidate_window_ms.entry(project).or_default() += len;
                            *r.candidate_mass.entry(project).or_default() += len * rate;
                        } else if agent {
                            r.agent_context_only_ms += len;
                        } else {
                            r.unknown_ms += len;
                        }
                    }
                }
            }
            for (lane, add) in edges {
                if add {
                    *active.entry(lane).or_default() += 1;
                } else {
                    let n = active.get_mut(&lane).expect("paired half-open endpoint");
                    *n -= 1;
                    if *n == 0 {
                        active.remove(&lane);
                    }
                }
            }
            at = t;
        }
        r
    }
}

/// Classify [start,end). The result is unconditional on the success of a build, test or project.
/// Simultaneous or competing attributions are unassigned. Counts are integer and order invariant.
/// Intended as an offline reference, not an online, privacy-enforcement, or payout API.
pub fn project(start: Ms, end: Ms, signals: &[Signal]) -> Partition {
    if end <= start {
        return Partition::default();
    }
    let mut sweep = Sweep {
        start,
        end,
        edges: BTreeMap::new(),
    };
    let mut away = BTreeMap::<Id, Ranges>::new();
    let mut fences = BTreeMap::<Id, BTreeMap<Ms, BTreeSet<Continuity>>>::new();
    let mut gaps = BTreeSet::new();
    let mut withheld = Ranges::new();
    let mut observed = BTreeMap::<Id, BTreeMap<Option<Id>, Ranges>>::new();
    let mut support = BTreeMap::<Surface, BTreeMap<Id, Ranges>>::new();
    let mut marks = BTreeMap::<Id, BTreeMap<Ms, BTreeMap<Surface, BTreeSet<Id>>>>::new();
    for &sig in signals {
        match sig {
            Signal::UnlocatedGap { device, source } => {
                gaps.insert((device, source));
            }
            Signal::Observed {
                device,
                project,
                start,
                end,
            } => observed
                .entry(device)
                .or_default()
                .entry(project)
                .or_default()
                .push((start, end)),
            Signal::Fence { device, at, rule } => {
                fences
                    .entry(device)
                    .or_default()
                    .entry(at)
                    .or_default()
                    .insert(rule);
            }
            Signal::Away { device, start, end } | Signal::Unavailable { device, start, end } => {
                away.entry(device).or_default().push((start, end))
            }
            Signal::Withheld { start, end } => withheld.push((start, end)),
            Signal::Agent { start, end } => sweep.add(Lane::Agent, start, end),
            Signal::Support {
                surface,
                source,
                start,
                end,
            } => support
                .entry(surface)
                .or_default()
                .entry(source)
                .or_default()
                .push((start, end)),
            Signal::Action {
                surface,
                source,
                at,
            } => {
                marks
                    .entry(surface.device)
                    .or_default()
                    .entry(at)
                    .or_default()
                    .entry(surface)
                    .or_default()
                    .insert(source);
            }
        }
    }
    merge(&mut withheld);
    for &(a, b) in &withheld {
        sweep.add(Lane::Withheld, a, b);
    }
    for v in away.values_mut() {
        merge(v);
    }
    for by_source in support.values_mut() {
        for spans in by_source.values_mut() {
            merge(spans);
        }
    }
    for (&d, by_project) in &mut observed {
        let holes = away.get(&d).map_or(&[][..], Vec::as_slice);
        for (&project, v) in by_project {
            merge(v);
            for &(mut a, b) in v.iter() {
                for &(x, y) in &holes[holes.partition_point(|&(_, y)| y <= a)..] {
                    if x >= b {
                        break;
                    }
                    sweep.add(Lane::Observed(project), a, x.min(b));
                    a = a.max(y);
                    if a >= b {
                        break;
                    }
                }
                sweep.add(Lane::Observed(project), a, b);
            }
        }
    }
    for (dev, times) in &marks {
        // Adjacent by DEVICE, not by project. A differently scoped intervening action is a barrier,
        // not a chance to grant two independent bridges over the same wall time.
        for ((&lo, left), (&hi, right)) in times.iter().zip(times.iter().skip(1)) {
            if hi <= start || lo >= end || left.len() != 1 || right.len() != 1 {
                continue;
            }
            let (&scope, ls) = left.first_key_value().expect("one scope");
            let Some(rs) = right.get(&scope) else {
                continue;
            };
            let rate = u64::from(180_000u32.saturating_sub(hi - lo)).min(WEIGHT_SCALE);
            if rate == 0
                || fences.get(dev).is_some_and(|f| {
                    f.range(lo..=hi)
                        .any(|(_, scopes)| scopes.iter().any(|s| s.excludes(scope)))
                })
                || overlaps(&withheld, lo, hi, true)
                || away.get(dev).is_some_and(|a| overlaps(a, lo, hi, true))
            {
                continue;
            }
            if observed.get(dev).is_some_and(|by_project| {
                by_project
                    .iter()
                    .any(|(p, s)| *p != Some(scope.project) && overlaps(s, lo, hi, true))
            }) {
                continue;
            }
            if support.get(&scope).is_some_and(|by_source| {
                by_source.iter().any(|(source, spans)| {
                    !gaps.contains(&(*dev, *source))
                        && !ls.contains(source)
                        && !rs.contains(source)
                        && covers(spans, lo, hi)
                })
            }) {
                sweep.add(Lane::Candidate(scope.project, rate), lo, hi);
            }
        }
    }
    sweep.finish()
}
#[cfg(test)]
mod tests;
