// SPDX-License-Identifier: AGPL-3.0-only
//! Splitting a history so only its recent part is counted again.
//!
//! A history can be cut at an instant that nothing reaches across: a long quiet stretch, with no run, lock,
//! pause or clock disorder spanning it. An absence that covers the quiet stretch, such as a night with the screen
//! locked, belongs to the earlier side with the events that end it. Counting the two sides apart and joining them then gives exactly what
//! counting everything gives. Only a policy that credits human time alone can be split this way. A delegation
//! allowance looks back over a rolling day and over a task's whole life, so it is always replayed in full.
//!
//! Full replay stays the reference. Anything this module is unsure of, it refuses.

use crate::policy::{Allowance, Policy};
use crate::reconstruct::typing_ms;
use crate::{Finding, Ledger, compute};
use std::collections::{BTreeMap, BTreeSet};
use tandem_events::payload::PresenceState;
use tandem_events::{Event, Payload};
use uuid::Uuid;

/// Longer than any hold, bridge, reading window or composed prompt a policy may set.
pub const QUIET_MS: i64 = 2 * 3_600_000;

/// What a later event must not share with the earlier side.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Reach {
    /// `(device, run or session)`. Deliberately broader than a reconstructed run: a matching
    /// name in another project can force full replay, never permit an unsafe checkpoint split.
    pub runs: BTreeSet<(Uuid, String)>,
    /// The furthest each `(device, boot)` monotonic clock has gone.
    pub clocks: BTreeMap<String, u64>,
    /// Projects that have reported window focus.
    pub focus: BTreeSet<Uuid>,
}

/// The counted earlier side.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Checkpoint {
    pub cut_ms: i64,
    /// When the earlier side's last absence ended. Nothing later may claim time before it.
    pub floor_ms: i64,
    pub prefix: Ledger,
    pub reach: Reach,
}

pub fn separable(policy: &Policy) -> bool {
    matches!(policy.allowance, Allowance::None)
}

fn run_key(event: &Event) -> Option<(Uuid, String)> {
    let env = &event.envelope;
    env.run_id
        .as_ref()
        .or(env.session_id.as_ref())
        .map(|run| (env.device_id, run.as_str().to_owned()))
}

fn clock_key(event: &Event) -> Option<(String, u64)> {
    let env = &event.envelope;
    env.monotonic_ms
        .map(|mono| (format!("{}/{}", env.device_id, env.boot_id), mono))
}

fn focused(event: &Event) -> Option<Uuid> {
    // The recorder's own reports say that you left, not from which project.
    (matches!(event.payload, Payload::Focus(_))
        && event.envelope.source_id.as_str() != tandem_events::PRESENCE_SOURCE)
        .then_some(event.envelope.project_id)
        .flatten()
}

/// Where an event's own measurement starts: a prompt's and typing are measured backwards.
fn claims_from(event: &Event) -> i64 {
    let at = event.envelope.occurred_at_ms;
    match &event.payload {
        Payload::Prompt(prompt) => {
            let back = prompt.composition_ms.max(prompt.typed_ms);
            at - i64::from(back.max(prompt.present_ms).unwrap_or(0))
        }
        Payload::HumanSpan(_) => {
            at + event.envelope.duration_ms.unwrap_or(0) as i64 - typing_ms(event)
        }
        _ => at,
    }
}

/// The latest index, at or before `not_after_ms`, that splits `events` with nothing crossing, and when the last
/// absence before it ended. `events` must be sorted by when they happened.
fn split(events: &[Event], not_after_ms: i64) -> Option<(usize, i64)> {
    // The last index each thing that ties events together appears at.
    let mut last: BTreeMap<String, usize> = BTreeMap::new();
    let mut clocks: BTreeMap<String, u64> = BTreeMap::new();
    let mut disordered: BTreeSet<String> = BTreeSet::new();
    let keys = |event: &Event| {
        let env = &event.envelope;
        let mut keys = vec![format!("event {} {}", env.device_id, env.event_id)];
        keys.extend(run_key(event).map(|(device, run)| format!("run {device} {run}")));
        keys.extend(clock_key(event).map(|(boot, _)| format!("boot {boot}")));
        keys
    };
    for (index, event) in events.iter().enumerate() {
        for key in keys(event) {
            last.insert(key, index);
        }
        if let Some((boot, mono)) = clock_key(event) {
            let furthest = clocks.entry(boot.clone()).or_insert(mono);
            if mono < *furthest {
                disordered.insert(boot);
            }
            *furthest = (*furthest).max(mono);
        }
    }

    let mut best = None;
    let mut open: BTreeSet<(Uuid, u8)> = BTreeSet::new();
    let (mut reach, mut ended) = (0usize, i64::MIN);
    // A quiet stretch stays usable while only the events that end an absence follow it.
    let (mut quiet, mut floor) = (false, i64::MIN);
    for (index, event) in events.iter().enumerate() {
        let env = &event.envelope;
        if env.occurred_at_ms > not_after_ms {
            break;
        }
        quiet |= index > 0 && env.occurred_at_ms.saturating_sub(ended) >= QUIET_MS;
        if quiet && reach < index && open.is_empty() {
            best = Some((index, floor));
        }
        for key in keys(event) {
            // A boot's events only have to stay together when its clock went backwards somewhere.
            let ties = match key.strip_prefix("boot ") {
                Some(boot) => disordered.contains(boot),
                None => true,
            };
            if ties {
                reach = reach.max(last[&key]);
            }
        }
        if let Payload::Presence(presence) = &event.payload {
            use PresenceState::*;
            let change = match presence.state {
                Lock => Some((0, true)),
                Unlock => Some((0, false)),
                Suspend => Some((1, true)),
                Resume => Some((1, false)),
                Pause => Some((2, true)),
                Unpause => Some((2, false)),
                Idle | Active => None,
            };
            match change {
                Some((kind, true)) => {
                    open.insert((env.device_id, kind));
                }
                Some((kind, false)) => {
                    if open.remove(&(env.device_id, kind)) {
                        floor = floor.max(env.occurred_at_ms);
                    }
                }
                None => {}
            }
        } else {
            quiet = false;
        }
        ended = ended.max(
            env.occurred_at_ms
                .saturating_add(env.duration_ms.map_or(0, |ms| ms as i64)),
        );
    }
    best
}

/// A single completed session can be checkpointed before the next one arrives.
/// Restrict this shortcut to a short history with no presence state to carry
/// across the gap. Longer histories use the ordinary internal split above.
fn settled_cut(events: &[Event], now: i64) -> Option<(i64, i64)> {
    let first = events.first()?.envelope.occurred_at_ms;
    let mut end = first;
    for event in events {
        if matches!(event.payload, Payload::Presence(_)) {
            return None;
        }
        let env = &event.envelope;
        end = end.max(
            env.occurred_at_ms
                .checked_add(i64::try_from(env.duration_ms.unwrap_or(0)).ok()?)?,
        );
    }
    let cut = end.checked_add(QUIET_MS)?;
    (end.saturating_sub(first) < QUIET_MS && cut <= now).then_some((end, cut))
}

/// What two counts must agree on for one to stand for the other.
fn counted(ledger: &Ledger) -> impl PartialEq + '_ {
    (
        &ledger.spans,
        &ledger.runs,
        &ledger.agent_wall,
        &ledger.conflicts,
        &ledger.findings,
    )
}

/// A checkpoint for these events, or None when nowhere is safe to cut. `events` must be sorted by when they
/// happened.
pub fn checkpoint(events: &[Event], policy: &Policy, not_after_ms: i64) -> Option<Checkpoint> {
    if !separable(policy) {
        return None;
    }
    let (index, floor_ms, cut_ms) = match split(events, not_after_ms) {
        Some((index, floor)) => (index, floor, events[index].envelope.occurred_at_ms),
        None => {
            let (floor, cut) = settled_cut(events, not_after_ms)?;
            (events.len(), floor, cut)
        }
    };
    let (earlier, later) = events.split_at(index);
    let prefix = compute(earlier, policy, cut_ms);
    // Something still open at the cut would grow as time passes, so the earlier side would not stay counted.
    let much_later = compute(earlier, policy, cut_ms.saturating_add(366 * crate::DAY_MS));
    if counted(&prefix) != counted(&much_later) {
        return None;
    }
    let mut reach = Reach::default();
    for event in earlier {
        reach.runs.extend(run_key(event));
        reach.focus.extend(focused(event));
        if let Some((boot, mono)) = clock_key(event) {
            let furthest = reach.clocks.entry(boot).or_insert(mono);
            *furthest = (*furthest).max(mono);
        }
    }
    let point = Checkpoint {
        cut_ms,
        floor_ms,
        prefix,
        reach,
    };
    point.accepts(later).then_some(point)
}

impl Checkpoint {
    /// Whether events at or after the cut may be counted on their own. A caller must separately establish that
    /// the events before the cut are exactly those the checkpoint counted.
    pub fn accepts(&self, later: &[Event]) -> bool {
        later.iter().all(|event| {
            event.envelope.occurred_at_ms >= self.cut_ms
                && claims_from(event) >= self.floor_ms
                && run_key(event).is_none_or(|run| !self.reach.runs.contains(&run))
                && clock_key(event).is_none_or(|(boot, mono)| {
                    self.reach
                        .clocks
                        .get(&boot)
                        .is_none_or(|furthest| mono >= *furthest)
                })
        })
    }

    /// The whole ledger from the checkpoint and the events since. `inputs` are the digests of every event the
    /// full count would have kept.
    pub fn resume(
        &self,
        later: &[Event],
        policy: &Policy,
        cutoff_ms: i64,
        inputs: &[[u8; 32]],
    ) -> Ledger {
        let mut ledger = compute(later, policy, cutoff_ms);
        let mut focus = self.reach.focus.clone();
        focus.extend(later.iter().filter_map(focused));

        let prefix = &self.prefix;
        ledger.spans.splice(0..0, prefix.spans.iter().cloned());
        ledger
            .conflicts
            .splice(0..0, prefix.conflicts.iter().cloned());
        ledger.runs.extend(prefix.runs.iter().cloned());
        ledger.runs.sort_by(|a, b| {
            (a.device, &a.run, a.project, &a.source).cmp(&(b.device, &b.run, b.project, &b.source))
        });
        for (project, wall) in &prefix.agent_wall {
            let entry = ledger.agent_wall.entry(*project).or_default();
            *entry = crate::span::union(wall.iter().chain(entry.iter()).copied());
        }
        ledger.findings.extend(prefix.findings.iter().cloned());
        crate::sort_findings(&mut ledger.findings);

        let projects: BTreeSet<Uuid> = prefix
            .projects
            .keys()
            .chain(ledger.projects.keys())
            .copied()
            .collect();
        ledger.projects = projects
            .into_iter()
            .map(|project| {
                (
                    project,
                    crate::evidence(project, &ledger.spans, &ledger.findings, &focus),
                )
            })
            .collect();
        ledger.digest = crate::ledger_digest(&ledger, inputs.to_vec());
        ledger
    }
}

/// Findings in one order however they were found, so two counts of the same events read the same.
pub(crate) fn finding_key(f: &Finding) -> (&'static str, Option<Uuid>, Option<(i64, i64)>, u32) {
    (
        f.reason.code(),
        f.project,
        f.span.map(|s| (s.start, s.end)),
        f.count,
    )
}
