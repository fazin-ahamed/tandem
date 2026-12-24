// SPDX-License-Identifier: AGPL-3.0-only
//! Offline intake for **generated** Tandem envelopes, not a recorder, scorer or duration estimator.
//! Local fixture IDs must fit u32; clocks and foreground epochs are supplied by the replay harness,
//! not guessed from consecutive events. A frame with no proven foreground epoch cannot admit a
//! positive point. A source *family* identifies underlying evidence, not a plugin/transport name;
//! mirrors must share a family. Only one boot per device per call. No records after the cutoff.
//!
//! Action receipts are exportable *within this synthetic study only*: they record choosing a
//! direction, requesting review, or initiating a check, not duration, expertise, success or learning.
//! The current recorder need not supply all these capabilities. Its plain test outcomes, generic
//! fixed-duration activity spans and focus polls never become human actions in this adapter.

use crate::work_evidence::{Continuity, Id, Ms, Signal, Surface};
use std::collections::{BTreeMap, BTreeSet};
use tandem_events::{
    Actor, ActorBasis, Event, Payload, ProjectBasis, generated_source,
    payload::{CommandCategory, InterventionKind, PresenceState},
};

/// A checked synthetic envelope, a common-clock timestamp, and fixture-local provenance.
/// Explicit epoch must change after a foreground instance/remap/handoff/coverage break.
pub struct Frame<'a> {
    pub event: &'a Event,
    pub at: Ms,
    pub family: Id,
    pub foreground_epoch: Option<Id>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Act {
    Direction,
    RequestedReview,
    StartedCheck,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Point {
    pub at: Ms,
    pub surface: Surface,
    pub act: Act,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Intake {
    /// Mirror observations of the same semantic point are one receipt. Not a score or a rate.
    pub points: BTreeSet<Point>,
    /// Zero measured human duration by construction. Negative-only masks have no human meaning.
    pub signals: Vec<Signal>,
    /// Distinct device/clock points, not durations or assertions of whole-person absence.
    pub device_stop_points: BTreeSet<(Id, Ms)>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Reject {
    NotSynthetic,
    NonLocalId,
    MixedBoots,
    /// Pause is an opt-out, not presence. Discard withheld records and split at the privacy
    /// boundary upstream. Never accidentally publish a point inside such an episode.
    NeedsPrivacySplit,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Op<'a> {
    device: Id,
    family: Id,
    session: &'a str,
    task: Option<&'a str>,
    run: Option<&'a str>,
    id: &'a str,
}

// Endpoints with distinct envelope IDs cannot be treated as one observation merely because
// a coarse timestamp and the projected fields happen to agree. Re-deliveries of one ID are OK.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Endpoint<'a> {
    at: Ms,
    id: uuid::Uuid,
    parent: Option<&'a str>,
}
type Starts<'a> = BTreeSet<(Endpoint<'a>, Option<Surface>, bool)>;
type Ends<'a> = BTreeSet<(Endpoint<'a>, Option<Id>, Option<Id>, u8)>;

#[derive(Default)]
struct FenceIndex {
    lost: BTreeMap<Id, Vec<Ms>>,
    only: BTreeMap<Id, Vec<Ms>>,
    on_surface: BTreeMap<Surface, Vec<Ms>>,
    left: BTreeMap<Surface, Vec<Ms>>,
}
impl FenceIndex {
    fn from_signals(signals: &BTreeSet<Signal>) -> Self {
        let mut index = Self::default();
        // Fence variants in this set are ordered by device, then at. All subsequences below
        // are sorted, including ties when two different surfaces claim focus at the same time.
        for &signal in signals {
            if let Signal::Fence { device, at, rule } = signal {
                match rule {
                    Continuity::Lost => index.lost.entry(device).or_default().push(at),
                    Continuity::Left(s) => index.left.entry(s).or_default().push(at),
                    Continuity::Only(s) => {
                        index.only.entry(device).or_default().push(at);
                        index.on_surface.entry(s).or_default().push(at);
                    }
                }
            }
        }
        index
    }

    /// An inclusive veto. Compare the number of all positive focus bindings on a device with
    /// the number for this surface: a difference means a competing surface, even on a tie.
    /// Binary searches avoid rescanning long overlapping terminal commands' common history.
    fn excludes(&self, s: Surface, lo: Ms, hi: Ms) -> bool {
        let hits = |times: Option<&Vec<Ms>>| {
            times.map_or(0, |v| {
                v.partition_point(|&t| t <= hi) - v.partition_point(|&t| t < lo)
            })
        };
        hits(self.lost.get(&s.device)) > 0
            || hits(self.left.get(&s)) > 0
            || hits(self.only.get(&s.device)) != hits(self.on_surface.get(&s))
    }
}

fn checked_id(id: uuid::Uuid) -> Result<Id, Reject> {
    Id::try_from(id.as_u128()).map_err(|_| Reject::NonLocalId)
}

/// Normalize one finite replay prefix. No I/O, no trained model, no person-time allocation.
/// A terminal launch gets a 'started check' receipt at its START only after a unique matched
/// terminal end identifies the command category within the same unbroken binding. A command's
/// runtime, result and input volume do not establish sustained human involvement or success.
pub fn normalize(frames: &[Frame<'_>], cutoff: Ms) -> Result<Intake, Reject> {
    let mut signals = BTreeSet::new();
    let mut proposals = BTreeSet::new();
    let mut boots = BTreeMap::new();
    let mut ops = BTreeMap::<Op<'_>, (Starts<'_>, Ends<'_>)>::new();
    let mut states = BTreeMap::<(Id, Id, bool), BTreeMap<Ms, BTreeSet<bool>>>::new();
    let mut stop_points = BTreeSet::new();

    for f in frames.iter().filter(|f| f.at <= cutoff) {
        let e = &f.event.envelope;
        if generated_source(e.source_id.as_str()).is_none() {
            return Err(Reject::NotSynthetic);
        }
        let device = checked_id(e.device_id)?;
        let boot = checked_id(e.boot_id)?;
        if boots.insert(device, boot).is_some_and(|prev| prev != boot) {
            return Err(Reject::MixedBoots);
        }
        // No guessed project bindings. A project ID supplied on an inferred/unknown binding is
        // not proof of scope, even if its number happens to match the active window.
        let project = e.project_id.map(checked_id).transpose()?.filter(|_| {
            matches!(
                e.project_basis,
                ProjectBasis::ExplicitMapping
                    | ProjectBasis::ProviderId
                    | ProjectBasis::Workspace
                    | ProjectBasis::LocalRoot
            )
        });
        let surface = project
            .zip(f.foreground_epoch)
            .map(|(project, epoch)| Surface {
                device,
                project,
                epoch,
            });
        let direct = e.actor == Actor::Human && e.actor_basis == ActorBasis::ObservedInteraction;
        let fence = |rule| Signal::Fence {
            device,
            at: f.at,
            rule,
        };
        let foreground = || surface.map_or(Continuity::Lost, Continuity::Only);

        let endpoint = || Endpoint {
            at: f.at,
            id: e.event_id,
            parent: e.parent_run_id.as_ref().map(|id| id.as_str()),
        };
        let op = |id| {
            Some(Op {
                device,
                family: f.family,
                session: e.session_id.as_ref()?.as_str(),
                task: e.root_task_id.as_ref().map(|id| id.as_str()),
                run: e.run_id.as_ref().map(|id| id.as_str()),
                id,
            })
        };
        match &f.event.payload {
            Payload::Intervention(i) => {
                use InterventionKind::*;
                if direct {
                    // A witnessed control or decision on another project is negative evidence
                    // for this project's continuity, even when the control isn't a positive anchor.
                    signals.insert(fence(if i.kind == Interrupt {
                        Continuity::Lost
                    } else {
                        foreground()
                    }));
                    let act = match i.kind {
                        Redirect | PlanChange => Some(Act::Direction),
                        Review => Some(Act::RequestedReview),
                        Approve | Reject | Interrupt => None,
                    };
                    if let (Some(surface), Some(act)) = (surface, act) {
                        proposals.insert((
                            Point {
                                at: f.at,
                                surface,
                                act,
                            },
                            f.family,
                        ));
                    }
                }
            }
            Payload::TerminalStart(s) => {
                if direct {
                    signals.insert(fence(foreground()));
                }
                let Some(key) = op(s.operation_id.as_str()) else {
                    continue;
                };
                ops.entry(key)
                    .or_default()
                    .0
                    .insert((endpoint(), surface, direct));
            }
            Payload::TerminalEnd(s) => {
                // An explicit agent-attributed operation end conflicts with a person start.
                // An unknown reporting actor needn't: the launch itself carries the direct witness.
                let category =
                    if e.actor == Actor::Agent || e.actor_basis == ActorBasis::NativeAgentEvent {
                        0
                    } else {
                        match s.category {
                            Some(CommandCategory::Test) => 1,
                            Some(CommandCategory::Build) => 2,
                            Some(CommandCategory::Lint) => 3,
                            _ => 0,
                        }
                    };
                let Some(key) = op(s.operation_id.as_str()) else {
                    continue;
                };
                ops.entry(key).or_default().1.insert((
                    endpoint(),
                    project,
                    f.foreground_epoch,
                    category,
                ));
            }
            Payload::Focus(focus) => {
                // A positive focus sample is *only* a fence: never independent review support.
                if let Some(s) = surface {
                    signals.insert(fence(if focus.focused {
                        Continuity::Only(s)
                    } else {
                        Continuity::Left(s)
                    }));
                } else {
                    signals.insert(fence(Continuity::Lost));
                }
            }
            Payload::SourceHealth(h) if h.gap_ms.is_some_and(|n| n > 0) => {
                // e.g. purged rows: gap_ms need not describe [report_time-gap_ms,report_time).
                signals.insert(Signal::UnlocatedGap {
                    device,
                    source: f.family,
                });
            }
            Payload::ProjectMapping(_) => {
                signals.insert(fence(Continuity::Lost));
            }
            Payload::Presence(s) => {
                use PresenceState::*;
                if matches!(s.state, Pause | Unpause) {
                    return Err(Reject::NeedsPrivacySplit);
                }
                if let Some((suspend, stopped)) = match s.state {
                    Lock => Some((false, true)),
                    Unlock => Some((false, false)),
                    Suspend => Some((true, true)),
                    Resume => Some((true, false)),
                    _ => None, // idle/active are not proof of absence or return to project work
                } {
                    signals.insert(fence(Continuity::Lost));
                    if stopped {
                        stop_points.insert((device, f.at));
                    }
                    states
                        .entry((device, f.family, suspend))
                        .or_default()
                        .entry(f.at)
                        .or_default()
                        .insert(stopped);
                }
            }
            // In particular: test/build/CI completions, agent activity, focus duration, generic
            // 'evaluate/read/edit' spans, screen-reader playback and passive navigation are not
            // admitted. A bare prompt doesn't disclose that alternatives were compared, either.
            _ => {}
        }
    }
    let fences = FenceIndex::from_signals(&signals);
    for (op, (starts, ends)) in ops {
        if starts.len() != 1 || ends.len() != 1 {
            continue;
        }
        let (&(start, Some(surface), true), &(end, project, epoch, category)) =
            (starts.first().unwrap(), ends.first().unwrap())
        else {
            continue;
        };
        // Only the start is a human witness; the end supplies the category. A reused short ID
        // after loss of binding cannot type an older launch. An end need not be a focus sample,
        // but an explicitly different epoch cannot establish this match. Equal timestamps cannot
        // prove causal order on the common replay clock, even if the batch was delivered in order.
        if category != 0
            && start.id != end.id
            && start.parent == end.parent
            && start.at < end.at
            && project == Some(surface.project)
            && epoch.is_none_or(|e| e == surface.epoch)
            && !signals.contains(&Signal::UnlocatedGap {
                device: op.device,
                source: op.family,
            })
            && !fences.excludes(surface, start.at, end.at)
        {
            proposals.insert((
                Point {
                    at: start.at,
                    surface,
                    act: Act::StartedCheck,
                },
                op.family,
            ));
        }
    }

    // Two device-state points alone don't prove uninterrupted state while the recorder was
    // offline. Suppress this device's positive evidence conservatively, do not estimate absent
    // minutes. An unclosed stop or conflicting transition stays uncertain through the cutoff.
    // Lock and suspend have independent, same-family release conditions.
    // Use a widened exclusive end for testing *points* at an open cutoff (including u32::MAX).
    // No extra millisecond is added to any interval or duration.
    let mut blocked = BTreeMap::<Id, Vec<(u64, u64)>>::new();
    let mut block = |device, start, end, open| {
        if start < end {
            signals.insert(Signal::Unavailable { device, start, end });
        }
        blocked
            .entry(device)
            .or_default()
            .push((u64::from(start), u64::from(end) + u64::from(open)));
    };
    for ((device, _, _), changes) in states {
        let mut since = None;
        for (at, change) in changes {
            if change.contains(&true) {
                since.get_or_insert(at);
            } else if let Some(lo) = since.take() {
                block(device, lo, at, false);
            }
        }
        if let Some(lo) = since {
            block(device, lo, cutoff, true);
        }
    }
    for ranges in blocked.values_mut() {
        ranges.sort_unstable();
        let mut n = 0;
        for i in 0..ranges.len() {
            let (a, b) = ranges[i];
            if n > 0 && ranges[n - 1].1 >= a {
                ranges[n - 1].1 = ranges[n - 1].1.max(b);
            } else {
                ranges[n] = (a, b);
                n += 1;
            }
        }
        ranges.truncate(n);
    }
    let mut points = BTreeSet::new();
    for (p, source) in proposals {
        let device = p.surface.device;
        if blocked.get(&device).is_some_and(|v| {
            let t = u64::from(p.at);
            v.get(v.partition_point(|&(_, end)| end <= t))
                .is_some_and(|&(a, _)| a <= t)
        }) {
            continue;
        }
        if fences.excludes(p.surface, p.at, p.at) {
            continue;
        }
        points.insert(p);
        signals.insert(Signal::Action {
            surface: p.surface,
            source,
            at: p.at,
        });
    }
    Ok(Intake {
        points,
        signals: signals.into_iter().collect(),
        device_stop_points: stop_points,
    })
}

#[cfg(test)]
mod tests;
