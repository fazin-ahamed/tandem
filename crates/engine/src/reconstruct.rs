// SPDX-License-Identifier: AGPL-3.0-only
//! Turns observations into bounded candidates (PRD §7). Nothing here fills a gap that isn't closed on both
//! sides, and no agent event ever becomes evidence that a person was there.

mod engagement;
mod scoped;

use crate::checkpoint::QUIET_MS;
use crate::credit::{Candidate, Lane, Opportunity, Role, TaskKey, Tier};
use crate::policy::{Allowance, Attention, Evidence, Policy};
use crate::reason::Reason;
use crate::span::{Span, subtract, touches, union};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use tandem_events::payload::{Activity, InterventionKind, PresenceState, Surface, ToolCategory};
use tandem_events::{Actor, Event, Payload};
use uuid::Uuid;

/// One agent execution, kept for runtime analytics whatever the policy credits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub project: Uuid,
    pub device: Uuid,
    /// The same local id can occur in two different integrations.
    #[serde(default)]
    pub source: String,
    pub run: String,
    pub task: String,
    pub harness: String,
    pub model: Option<String>,
    /// Time it was actually executing, without waits for approval or queues.
    pub active: Vec<Span>,
    /// It ended with an explicit stop.
    pub ended: bool,
    /// The tail rests on a liveness timeout rather than an observed stop.
    pub uncertain_tail: bool,
    /// It reported at least one development operation that wasn't a repeat: edit, read, search, shell, test,
    /// build, web or a subagent. A failed experiment counts; the result doesn't matter.
    pub progress: bool,
    /// Stretches spent repeating an operation already done, with no edit in between.
    pub repeated: Vec<Span>,
    /// Each operation that moved the work on: the run's start, non-repeat tool calls (start to end) and files the
    /// agent changed. A shadow policy can stop counting a run that goes quiet for too long after the last one.
    #[serde(default)]
    pub activity: Vec<Span>,
}

pub struct Reconstruction {
    pub candidates: Vec<Candidate>,
    pub opportunities: Vec<Opportunity>,
    pub closed: BTreeSet<TaskKey>,
    pub runs: Vec<Run>,
    /// Devices that never reported window focus, per project, so reading estimates are limited there.
    pub focus_seen: BTreeSet<Uuid>,
    /// Any device locked, asleep or paused.
    pub absent: Vec<Span>,
    /// Every focus report as (time, project, focused), in time order.
    pub focus: Vec<(i64, Uuid, bool)>,
}

/// A human observation on one device.
#[derive(Clone, Debug)]
struct Anchor {
    span: Span,
    project: Uuid,
    strong: Option<(Reason, Role)>,
    task: Option<String>,
    /// A bare decision on something the agent asked or is doing. It counts for its own moment only: it can't close a
    /// quiet gap or a reading estimate, because the time before it is usually the agent's (PRD 8.1).
    click: bool,
    grade: Grade,
    /// The device saw nobody before this since they last left, when it can tell.
    present_from: i64,
    /// The recorder saw input in a window you work in, not which project was in it.
    unplaced: bool,
}

/// The project of a focus report that says a window you work in was left or came back, not whose it was.
const ANY_PROJECT: Uuid = Uuid::nil();

/// How much an observation says about what a person did. Only policies with attention rules look at it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Grade {
    /// Somebody was at the computer.
    Presence,
    /// They moved through files.
    Navigation,
    /// They wrote, changed or ran something.
    Act,
}

/// How far back an observation that reaches into a stretch can have started. The recorder closes them sooner.
const LONGEST_ANCHOR_MS: i64 = 15 * 60_000;
/// Input that went on this long is typing or working through a file. One click or key is a second.
pub(crate) const SUSTAINED_MS: i64 = 5_000;

/// How long a stretch of input is known to have gone on up to its end.
pub(crate) fn typing_ms(event: &Event) -> i64 {
    let typed = match &event.payload {
        Payload::HumanSpan(span) => span.typed_ms.unwrap_or(0),
        _ => 0,
    };
    i64::from(typed).max(event.envelope.duration_ms.unwrap_or(0) as i64)
}

fn grade(event: &Event) -> Grade {
    match &event.payload {
        Payload::HumanSpan(span) => match span.activity {
            Activity::Other => Grade::Presence,
            // A page in front for its whole slice, however little was done in it.
            _ if matches!(span.surface, Surface::Preview | Surface::Research) => Grade::Navigation,
            _ if typing_ms(event) >= SUSTAINED_MS => Grade::Act,
            Activity::Navigate | Activity::Evaluate | Activity::Read => Grade::Navigation,
            _ => Grade::Act,
        },
        // A prompt nobody was seen typing. It shows no more than that something was sent.
        Payload::Prompt(p) if p.typed_ms.or(p.composition_ms) == Some(0) => Grade::Presence,
        Payload::Heartbeat(_) => Grade::Presence,
        _ => Grade::Act,
    }
}

fn is_click(payload: &Payload) -> bool {
    use InterventionKind::*;
    matches!(payload, Payload::Intervention(i) if matches!(i.kind, Approve | Reject | Interrupt))
}

#[derive(Default)]
struct Device {
    anchors: Vec<Anchor>,
    /// (time, project in front, or None when the project lost focus)
    focus: Vec<(i64, Uuid, bool)>,
    /// Locked, asleep or paused.
    absent: Vec<Span>,
    asleep: Vec<Span>,
    /// When its editor reported what happened in a file, in time order. Near one, a heartbeat's word isn't needed.
    editor: Vec<i64>,
    /// When it reported input in the windows you work in, or leaving them.
    windows: Vec<i64>,
    /// When prompts were sent from it.
    prompts: Vec<i64>,
    // Even a prompt with no measured typing can interrupt a review.
    submissions: Vec<(i64, Uuid)>,
    /// Even an unmatched completion interrupts inferred work.
    completions: BTreeMap<Uuid, Vec<i64>>,
    checks: BTreeMap<Uuid, Vec<i64>>,
    failures: Vec<(i64, Uuid)>,
    /// Requested replies with project operations, by project and by completion event.
    activity: BTreeMap<Uuid, Vec<i64>>,
    answers: BTreeMap<Uuid, i64>,
}

/// A source that reported this recently is still there. Asking whether it ever did would let today's setup change what
/// an old day counts, and tie the whole history together.
const REPORTING_MS: i64 = 3_600_000;

fn reporting(times: &[i64], at: i64) -> bool {
    since(times, |t| *t, at - REPORTING_MS)
        .first()
        .is_some_and(|t| *t <= at + REPORTING_MS)
}

/// The entries of a time-ordered list from `from` onwards. Scanning the whole list for every observation made a
/// long history cost its square.
fn since<T>(list: &[T], at: impl Fn(&T) -> i64, from: i64) -> &[T] {
    &list[list.partition_point(|item| at(item) < from)..]
}

impl Device {
    /// Everything that looks up anchors by time relies on this order.
    fn sort(&mut self) {
        self.anchors
            .sort_by_key(|a| (a.span.start, a.span.end, a.project));
    }

    /// Whether anything on this device points away from `project` between two moments.
    fn left(&self, project: Uuid, from: i64, to: i64) -> bool {
        self.hold_end(project, from, to) < to
    }

    /// The one time you left `project` between two moments and came back to it, if that is all that happened.
    fn trip(&self, project: Uuid, from: i64, to: i64) -> Option<Span> {
        let left = self.hold_end(project, from, to);
        let back = since(&self.focus, |f| f.0, left + 1)
            .iter()
            .take_while(|f| f.0 < to)
            .find(|&&(_, p, focused)| focused && (p == project || p == ANY_PROJECT))
            .map_or(to, |f| f.0);
        let trip = Span::new(left, back);
        (back >= to || !self.left(project, back, to)).then_some(trip)
    }

    /// Where a forward hold from `at` on `project` must stop.
    fn hold_end(&self, project: Uuid, at: i64, mut end: i64) -> i64 {
        let away = since(&self.focus, |f| f.0, at.saturating_add(1))
            .iter()
            .take_while(|f| f.0 < end)
            .find(|&&(_, p, focused)| focused != (p == project) && (!focused || p != ANY_PROJECT));
        if let Some(&(t, ..)) = away {
            end = t;
        }
        let other = since(&self.anchors, |a| a.span.start, at.saturating_add(1))
            .iter()
            .take_while(|a| a.span.start < end)
            .find(|a| a.project != project && !a.unplaced);
        if let Some(a) = other {
            end = a.span.start;
        }
        end
    }
}

fn human_anchor(event: &Event) -> Option<(Option<i64>, Reason, Role)> {
    use InterventionKind::*;
    if event.envelope.actor != Actor::Human {
        return None;
    }
    // (measured length, reason, role in a delegated task)
    Some(match &event.payload {
        Payload::HumanSpan(span) => {
            let reason = match (span.surface, span.activity) {
                (Surface::Preview, _) => Reason::HumanPreview,
                (Surface::Research, _) => Reason::ResearchLinked,
                (_, Activity::Edit | Activity::Design) => Reason::HumanEdit,
                (_, Activity::Compose) => Reason::HumanPromptCompose,
                (_, Activity::Test) => Reason::HumanTest,
                _ => Reason::HumanActivity,
            };
            let role = match span.activity {
                Activity::Evaluate => Role::Evaluation,
                _ => Role::Other,
            };
            (
                Some(event.envelope.duration_ms.unwrap_or(0) as i64),
                reason,
                role,
            )
        }
        Payload::Prompt(prompt) => (
            prompt.composition_ms.map(i64::from),
            Reason::HumanPromptCompose,
            Role::Direction,
        ),
        Payload::Intervention(i) => {
            let role = match i.kind {
                Approve | Reject | Review => Role::Evaluation,
                Redirect | PlanChange => Role::Direction,
                Interrupt => Role::Other,
            };
            (None, Reason::HumanActivity, role)
        }
        Payload::Test(_) | Payload::Build(_) => (None, Reason::HumanTest, Role::Evaluation),
        Payload::TerminalStart(_) => (None, Reason::HumanTerminal, Role::Other),
        Payload::Preview(_) => (None, Reason::HumanPreview, Role::Evaluation),
        Payload::Research(_) => (None, Reason::ResearchLinked, Role::Other),
        Payload::ArtifactChange(_) => (None, Reason::HumanEdit, Role::Other),
        _ => return None,
    })
}

fn task_of(event: &Event) -> Option<String> {
    event
        .envelope
        .root_task_id
        .as_ref()
        .map(|t| t.as_str().to_owned())
}

/// `events` must already be deduplicated and sorted by time.
pub fn reconstruct(events: &[&Event], policy: &Policy, cutoff: i64) -> Reconstruction {
    with_review_scope(events, policy, cutoff, false)
}

pub(crate) fn with_review_scope(
    events: &[&Event],
    policy: &Policy,
    cutoff: i64,
    private: bool,
) -> Reconstruction {
    let rules = &policy.evidence;
    let adaptive = rules
        .attention
        .as_ref()
        .is_some_and(|a| a.followup_words_per_minute.is_some());
    let scoped = rules
        .attention
        .as_ref()
        .is_some_and(|a| a.review_multiple.is_some());
    let mut devices: BTreeMap<Uuid, Device> = BTreeMap::new();
    let mut open: BTreeMap<(Uuid, u8), i64> = BTreeMap::new();

    for event in events {
        let env = &event.envelope;
        let at = env.occurred_at_ms;
        let device = devices.entry(env.device_id).or_default();
        let unplaced = env.source_id.as_str() == tandem_events::PRESENCE_SOURCE;
        if unplaced {
            // Policies from before it was recorded give the figures they always gave.
            if rules.attention.is_none() {
                continue;
            }
            device.windows.push(at);
        }
        if adaptive
            && matches!(event.payload, Payload::Prompt(_))
            && let Some(project) = env.project_id
        {
            device.submissions.push((at, project));
        }
        match &event.payload {
            Payload::Presence(presence) => {
                use PresenceState::*;
                let (kind, starts) = match presence.state {
                    Lock => (0, true),
                    Unlock => (0, false),
                    Suspend => (1, true),
                    Resume => (1, false),
                    Pause => (2, true),
                    Unpause => (2, false),
                    // Idle input alone is weak evidence: a person thinking looks idle too.
                    Idle | Active => continue,
                };
                if starts {
                    open.entry((env.device_id, kind)).or_insert(at);
                } else if let Some(from) = open.remove(&(env.device_id, kind)) {
                    device.absent.push(Span::new(from, at));
                    if kind == 1 {
                        device.asleep.push(Span::new(from, at));
                    }
                }
            }
            Payload::Focus(focus) => {
                if unplaced {
                    device.focus.push((at, ANY_PROJECT, focus.focused));
                } else if let Some(project) = env.project_id {
                    device.focus.push((at, project, focus.focused));
                }
            }
            // Even an inconclusive check supplies context between two actions.
            Payload::Test(check) | Payload::Build(check) if adaptive => {
                if let Some(project) = env.project_id {
                    device.checks.entry(project).or_default().push(at);
                    if check.outcome == tandem_events::payload::Outcome::Fail
                        && env.actor != Actor::Agent
                        && matches!(env.source_id.as_str(), "shell" | "vscode")
                    {
                        device.failures.push((at, project));
                    }
                }
            }
            Payload::RunEnd(_) if scoped || adaptive => {
                if let Some(project) = env.project_id {
                    device.completions.entry(project).or_default().push(at);
                }
            }
            Payload::Heartbeat(_) if scoped => {}
            Payload::Prompt(_) if (scoped || adaptive) && unplaced => {}
            Payload::HumanSpan(_) if (scoped || adaptive) && !scoped::plausible(event) => {}
            Payload::Heartbeat(_) => {
                if let (Some(project), Actor::Human | Actor::Unknown) = (env.project_id, env.actor)
                {
                    device.anchors.push(Anchor {
                        span: Span::new(at, at),
                        project,
                        strong: None,
                        task: None,
                        click: false,
                        grade: Grade::Presence,
                        present_from: i64::MIN,
                        unplaced,
                    });
                }
            }
            // Input in a file while a key was held down.
            Payload::HumanSpan(span) if rules.attention.is_some() && span.typed_ms == Some(0) => {}
            _ => {
                let (Some(project), Some((measured, reason, role))) =
                    (env.project_id, human_anchor(event))
                else {
                    continue;
                };
                let measured = match &event.payload {
                    Payload::Prompt(p) if scoped || adaptive => scoped::effort(p),
                    Payload::Prompt(p) if rules.attention.is_some() => {
                        p.typed_ms.map(i64::from).or(measured)
                    }
                    _ => measured,
                };
                if (scoped || adaptive) && measured.unwrap_or(0) == 0 {
                    continue;
                }
                let span = match (&event.payload, measured) {
                    (Payload::HumanSpan(_), Some(ms)) if rules.attention.is_some() => {
                        Span::new(at + ms - typing_ms(event), at + ms)
                    }
                    // A measured span starts at its time. Prompt composition was measured up to the submit.
                    (Payload::HumanSpan(_), Some(ms)) => Span::new(at, at + ms),
                    (Payload::Prompt(_), Some(ms)) => Span::new(at - ms.min(10 * 60_000), at),
                    _ => Span::new(at, at),
                };
                match &event.payload {
                    Payload::HumanSpan(s) if s.surface == Surface::Editor => device.editor.push(at),
                    Payload::Prompt(_) => device.prompts.push(at),
                    _ => {}
                }
                device.anchors.push(Anchor {
                    span,
                    project,
                    strong: Some((reason, role)),
                    task: task_of(event),
                    click: is_click(&event.payload),
                    grade: grade(event),
                    present_from: match &event.payload {
                        Payload::Prompt(p) => p.present_ms.map(|ms| at - i64::from(ms)),
                        _ => None,
                    }
                    .unwrap_or(i64::MIN),
                    unplaced,
                });
            }
        }
    }
    for ((id, kind), from) in open {
        let device = devices.entry(id).or_default();
        device.absent.push(Span::new(from, cutoff));
        if kind == 1 {
            device.asleep.push(Span::new(from, cutoff));
        }
    }

    let mut candidates = Vec::new();
    let mut focus_seen = BTreeSet::new();
    for device in devices.values_mut() {
        device.absent = union(device.absent.drain(..));
        device.asleep = union(device.asleep.drain(..));
        device.focus.sort_unstable();
        device.sort();
        focus_seen.extend(
            device
                .focus
                .iter()
                .map(|f| f.1)
                .filter(|p| *p != ANY_PROJECT),
        );
    }
    // Keep observed absence separate from any later replay exclusions.
    let absent = union(devices.values().flat_map(|d| d.absent.iter().copied()));
    let runs = agent_runs(events, &devices, rules, cutoff);
    let mut busy: BTreeMap<Uuid, Vec<Span>> = BTreeMap::new();
    if let Some(attention) = &rules.attention {
        place(&mut devices, attention.presence_reach_ms);
        if !scoped {
            keep_near_work(&mut devices, events, attention);
        }
        if adaptive {
            scoped::index(events, &mut devices, &runs, attention);
        }
        for run in &runs {
            busy.entry(run.project).or_default().extend(&run.active);
        }
        for spans in busy.values_mut() {
            *spans = union(spans.drain(..));
        }
    }
    if let Some(a) = rules.attention.as_ref().filter(|_| scoped) {
        scoped::prepare(
            events,
            &mut devices,
            rules,
            a,
            &busy,
            cutoff,
            &mut candidates,
        );
    }
    for device in devices.values() {
        let mut push = |span: Span, project, tier, reason, task, role, click| {
            let span = Span::new(span.start, span.end.min(cutoff));
            for part in subtract(span, &device.absent) {
                candidates.push(Candidate {
                    span: part,
                    project,
                    tier,
                    reason,
                    task: Clone::clone(&task),
                    role,
                    qualified: true,
                    click,
                });
            }
        };
        // Direct input, and a short forward hold after a point observation.
        for anchor in &device.anchors {
            let Some((reason, role)) = anchor.strong else {
                continue;
            };
            let mut span = if anchor.span.is_empty() {
                let at = anchor.span.start;
                if touches(&device.absent, at, at) {
                    continue;
                }
                // A measured prompt has its time behind it, and one nobody typed has none.
                let hold = match rules.attention {
                    Some(_) if anchor.grade == Grade::Presence => 0,
                    _ => rules.direct_hold_ms,
                };
                Span::new(at, device.hold_end(anchor.project, at, at + hold))
            } else {
                anchor.span
            };
            // A background window estimate must yield to explicit editor focus.
            if adaptive
                && anchor.unplaced
                && let Some(&(at, switched, _)) = since(&device.focus, |f| f.0, span.start)
                    .iter()
                    .take_while(|f| f.0 < span.end)
                    .find(|f| f.2 && f.1 != ANY_PROJECT && f.1 != anchor.project)
            {
                // Keep only the part confirmed by the new foreground project.
                // Focus alone never creates a candidate, or proves work during a run.
                let until = span.end.min(at + rules.focus_validity_ms);
                let end = since(&device.focus, |f| f.0, at)
                    .iter()
                    .take_while(|f| f.0 < until)
                    .find(|&&(_, project, focused)| {
                        if focused {
                            project != switched && project != ANY_PROJECT
                        } else {
                            project == switched || project == ANY_PROJECT
                        }
                    })
                    .map_or(until, |f| f.0);
                if at < end
                    && !busy
                        .get(&switched)
                        .is_some_and(|runs| touches(runs, at, end - 1))
                {
                    push(
                        Span::new(at, end),
                        switched,
                        Tier::Corroborated,
                        reason,
                        None,
                        role,
                        anchor.click,
                    );
                }
                span.end = at;
            }
            let tier = match rules.attention {
                Some(_) if scoped && anchor.grade != Grade::Act => Tier::Corroborated,
                Some(_) if anchor.grade == Grade::Presence => Tier::Corroborated,
                _ => Tier::Direct,
            };
            // Preserve a reported window stay during a run only when this
            // device also recorded a project interaction near that stay.
            if adaptive
                && anchor.grade == Grade::Presence
                && let Some(active) = busy.get(&anchor.project)
                && !(anchor.unplaced
                    && since(&device.anchors, |a| a.span.start, span.start - 30_000)
                        .iter()
                        .take_while(|a| a.span.start < span.end + 30_000)
                        .any(|a| a.project == anchor.project && a.grade > Grade::Presence))
            {
                for part in subtract(span, active) {
                    push(
                        part,
                        anchor.project,
                        tier,
                        reason,
                        anchor.task.clone(),
                        role,
                        anchor.click,
                    );
                }
                continue;
            }
            push(
                span,
                anchor.project,
                tier,
                reason,
                anchor.task.clone(),
                role,
                anchor.click,
            );
        }
        // A foreground failure followed promptly by sustained work can
        // explain a brief pause to read the error and plan the next change.
        // Only the first subsequent action can close it. No hold per retry.
        for &(at, project) in &device.failures {
            let Some(next) = since(&device.anchors, |x| x.span.start, at).first() else {
                continue;
            };
            let to = next.span.start;
            if next.project == project
                && next.grade == Grade::Act
                && !next.unplaced
                && next.span.len() >= SUSTAINED_MS
                && next.span.end <= cutoff
                && to > at
                && to - at <= rules.focus_validity_ms.min(next.span.len() * 3)
                && next.present_from <= at
                && !device.left(project, at - 1, to)
                && !touches(&device.absent, at, to)
                && !busy
                    .get(&project)
                    .is_some_and(|wall| touches(wall, at, to - 1))
                && !since(&device.submissions, |s| s.0, at)
                    .first()
                    .is_some_and(|s| s.0 < to)
            {
                push(
                    Span::new(at, to),
                    project,
                    Tier::Corroborated,
                    Reason::TwoSidedBridge,
                    None,
                    Role::Evaluation,
                    false,
                );
            }
        }
        bridges(device, rules, &busy, &mut push);
    }

    match &rules.attention {
        Some(_) if scoped => {}
        Some(attention) => {
            reading_before_acts(
                events,
                &devices,
                rules,
                attention,
                cutoff,
                &mut candidates,
                private,
            );
            if let Some(cap) = attention.reflection_cap_ms {
                engagement::extend(events, &devices, &busy, cap, &mut candidates);
            }
        }
        None => reading(events, &devices, rules, cutoff, &mut candidates),
    }
    let (opportunities, closed) = match &policy.allowance {
        Allowance::TaskLinked(a) if a.attended_waiting || a.delegated => {
            delegation(&runs, &devices, rules, cutoff)
        }
        Allowance::Diminishing(d) => (
            diminishing_opportunities(&runs, d.progress_window_ms),
            BTreeSet::new(),
        ),
        _ => Default::default(),
    };
    let mut focus: Vec<(i64, Uuid, bool)> = devices
        .values()
        .flat_map(|d| d.focus.iter().copied())
        .filter(|f| f.1 != ANY_PROJECT)
        .collect();
    focus.sort_unstable();
    Reconstruction {
        candidates,
        opportunities,
        closed,
        runs,
        focus_seen,
        absent,
        focus,
    }
}

/// Caps for a quiet interval, a brief focus change and concurrent manual work.
/// A check can support time between actions but can never start a span.
fn gap_limits(
    device: &Device,
    prev: &Anchor,
    next: &Anchor,
    agent: &[Span],
    rules: &Evidence,
    a: &Attention,
) -> (i64, i64, i64) {
    let (from, to) = (prev.span.end, next.span.start);
    // Never infer the wait from a submitted prompt to the next input.
    if prev.task.is_some()
        && (touches(agent, from, to - 1)
            || device
                .completions
                .get(&prev.project)
                .is_some_and(|ts| since(ts, |t| *t, from).first().is_some_and(|t| *t < to)))
    {
        return (0, 0, 0);
    }
    let recent = |times: &BTreeMap<Uuid, Vec<i64>>, reach| {
        times.get(&prev.project).is_some_and(|ts| {
            since(ts, |t| *t, from - reach)
                .first()
                .is_some_and(|t| *t <= to)
        })
    };
    // A pair of saves can be entirely automatic.
    if prev.strong.is_none() && next.strong.is_none() {
        return (rules.heartbeat_gap_ms, 0, 0);
    }
    let checking = recent(&device.checks, 180_000);
    let engaged = checking || recent(&device.activity, 900_000);
    let windows = reporting(&device.windows, to);
    let weak = prev.grade == Grade::Presence && next.grade == Grade::Presence;
    let extended = engaged
        && !weak
        && prev.task.is_none()
        && next.present_from <= from
        && (next.task.is_none() || next.present_from != i64::MIN)
        && !prev.unplaced
        && !next.unplaced
        && !touches(agent, from, to - 1);
    let gap = if extended {
        rules.bridge_gap_ms
    } else if a.reflection_cap_ms.is_some() && to - from > 60_000 && !touches(agent, from, to - 1) {
        60_000.max(engagement::transition(prev, next, device))
    } else {
        60_000
    };
    let trip = if extended {
        a.trip_ms
    } else if !engaged && (prev.strong.is_none() || next.strong.is_none()) {
        // One end is only a save. Allow a glance, not a long absence.
        10_000
    } else {
        45_000
    };
    let concurrent = if weak && !windows {
        0
    } else if windows || (prev.grade > Grade::Presence && next.grade > Grade::Presence) {
        a.run_bridge_ms
    } else {
        a.run_bridge_ms.min(15_000)
    };
    (
        gap.min(rules.bridge_gap_ms),
        trip.min(a.trip_ms),
        concurrent,
    )
}

/// A quiet gap between two observations of one project, closed on both sides.
fn bridges(
    device: &Device,
    rules: &Evidence,
    busy: &BTreeMap<Uuid, Vec<Span>>,
    push: &mut impl FnMut(Span, Uuid, Tier, Reason, Option<String>, Role, bool),
) {
    let mut last: Option<&Anchor> = None;
    let multiple = rules.attention.as_ref().and_then(|a| a.review_multiple);
    for anchor in device.anchors.iter().filter(|a| !a.click) {
        if let Some(prev) =
            last.filter(|p| p.project == anchor.project && p.span.end < anchor.span.start)
        {
            let (from, to) = (prev.span.end, anchor.span.start);
            let both_strong = prev.strong.is_some() && anchor.strong.is_some();
            let adaptive = rules
                .attention
                .as_ref()
                .filter(|a| a.followup_words_per_minute.is_some());
            let agent = busy.get(&prev.project).map_or(&[][..], Vec::as_slice);
            let (limit, trip_limit, run_limit) = match adaptive {
                Some(a) => gap_limits(device, prev, anchor, agent, rules, a),
                None => (
                    if both_strong {
                        rules.bridge_gap_ms
                    } else {
                        rules.heartbeat_gap_ms
                    },
                    rules.attention.as_ref().map_or(0, |a| a.trip_ms),
                    rules.attention.as_ref().map_or(0, |a| a.run_bridge_ms),
                ),
            };
            if to - from <= limit
                && !touches(&device.absent, from, to)
                // A bridge across a run would bypass the review budget, even
                // if we subtracted the agent's own seconds afterwards.
                && multiple.is_none_or(|m| {
                    to - from <= (prev.span.len() + anchor.span.len()) * m
                        && !busy.get(&anchor.project).is_some_and(|b| touches(b, from, to - 1))
                        && !device.completions.get(&anchor.project).is_some_and(|ends| {
                            since(ends, |t| *t, from).first().is_some_and(|t| *t < to)
                        })
                        && !matches!((&prev.task, &anchor.task), (Some(x), Some(y)) if x != y)
                })
                && match &rules.attention {
                    None => !device.left(prev.project, from, to),
                    // Leaving at the very moment the last input ended is still leaving.
                    Some(_) => {
                        !device.left(prev.project, from - 1, to)
                            || device.trip(prev.project, from - 1, to).is_some_and(|trip| {
                                trip.len() <= trip_limit && !touches(agent, trip.start, trip.end)
                            })
                    }
                }
            {
                let (tier, reason) = if both_strong {
                    (Tier::Corroborated, Reason::TwoSidedBridge)
                } else {
                    (Tier::Legacy, Reason::LegacyHeartbeat)
                };
                let task = (prev.task == anchor.task)
                    .then(|| prev.task.clone())
                    .flatten();
                // While an agent works, a long quiet gap is its time, not yours.
                let agent = if to - from > run_limit { agent } else { &[] };
                for part in subtract(Span::new(from, to), agent) {
                    push(
                        part,
                        anchor.project,
                        tier,
                        reason,
                        task.clone(),
                        Role::Other,
                        false,
                    );
                }
            }
        }
        // Keep the observation that reaches furthest, so a point inside a long span doesn't shorten it.
        last = match last {
            Some(prev) if prev.project == anchor.project && prev.span.end > anchor.span.end => {
                Some(prev)
            }
            _ => Some(anchor),
        };
    }
}

/// Prompts in a row whose timing has to come back before it is a recording and not a habit.
const REPLAYED_PROMPTS: usize = 5;
/// They have to spread over at least this long.
const REPLAY_MS: i64 = 5 * 60_000;
/// Nobody works the same minutes twice to the second. A macro that plays a session back does.
const REPLAY_SLACK_MS: i64 = 1_000;

/// Stretches that play back earlier ones: the same gaps between prompts, with nearly everything done between them at
/// the same moments too. A prompt sent on a timer while somebody works doesn't take that work with it.
fn replays(device: &Device) -> Vec<Span> {
    let same = |a: i64, b: i64| (a - b).abs() <= REPLAY_SLACK_MS;
    let mut earlier: BTreeMap<(usize, i64), Vec<&[i64]>> = BTreeMap::new();
    let mut found = Vec::new();
    // History can be cut at a long quiet stretch and each side counted alone, so nothing is compared across one.
    let stretches = device.prompts.chunk_by(|a, b| b - a < QUIET_MS);
    let windows = stretches
        .enumerate()
        .flat_map(|(n, times)| times.windows(REPLAYED_PROMPTS).map(move |w| (n, w)));
    for (n, times) in windows {
        let (from, to) = (times[0], times[REPLAYED_PROMPTS - 1]);
        if to - from < REPLAY_MS {
            continue;
        }
        let length = to - from;
        let near = earlier.range((n, length - REPLAY_SLACK_MS)..=(n, length + REPLAY_SLACK_MS));
        let copied = near.flat_map(|(_, all)| all).any(|before| {
            let lag = from - before[0];
            let done = since(&device.anchors, |a| a.span.start, from)
                .iter()
                .take_while(|a| a.span.start <= to)
                .filter(|a| a.grade > Grade::Presence);
            let (mut all, mut again) = (0, 0);
            times.iter().zip(*before).all(|(t, b)| same(*t, b + lag)) && {
                for anchor in done {
                    let then = anchor.span.start - lag;
                    all += 1;
                    again += usize::from(
                        since(&device.anchors, |a| a.span.start, then - REPLAY_SLACK_MS)
                            .iter()
                            .take_while(|a| a.span.start <= then + REPLAY_SLACK_MS)
                            .any(|a| a.grade > Grade::Presence),
                    );
                }
                again * 5 >= all * 4
            }
        });
        if copied {
            found.push(Span::new(from, to));
        }
        earlier.entry((n, length)).or_default().push(times);
    }
    union(found)
}

/// Input the recorder couldn't place belongs with what you did next, when that came soon: you read one agent's reply
/// after sending another its prompt. Otherwise it stays with the project you last prompted in.
fn place(devices: &mut BTreeMap<Uuid, Device>, reach: i64) {
    for device in devices.values_mut() {
        let mut next: Option<(i64, Uuid)> = None;
        for anchor in device.anchors.iter_mut().rev() {
            if anchor.unplaced {
                if let Some((_, project)) = next.filter(|(at, _)| at - anchor.span.end <= reach) {
                    anchor.project = project;
                }
            } else if anchor.grade > Grade::Presence {
                next = Some((anchor.span.start, anchor.project));
            }
        }
    }
}

/// Drops what plays back earlier work, and what isn't close enough to something a person did: input with nothing done near an act or a move through
/// files, and moves through files near an act or a reply. A mouse jiggler gives the first forever.
fn keep_near_work(devices: &mut BTreeMap<Uuid, Device>, events: &[&Event], attention: &Attention) {
    // A reply is worth being there for when you typed what it answers.
    let adaptive = attention.followup_words_per_minute.is_some();
    let local = |device| if adaptive { device } else { Uuid::nil() };
    let mut replies = BTreeMap::<Uuid, BTreeMap<Uuid, Vec<Span>>>::new();
    let mut typed = BTreeMap::new();
    let mut copies: BTreeMap<Uuid, Vec<Span>> = BTreeMap::new();
    for (id, device) in devices.iter_mut() {
        let spans = replays(device);
        if !spans.is_empty() {
            let copied = |at| touches(&spans, at, at);
            device.anchors.retain(|a| !copied(a.span.start));
            if adaptive {
                device.absent = union(device.absent.drain(..).chain(spans.iter().copied()));
            }
            copies.insert(*id, spans);
        }
    }
    for event in events {
        let env = &event.envelope;
        let task = env.root_task_id.as_ref().map(|t| t.as_str());
        let id = local(env.device_id);
        let task = (id, env.project_id.filter(|_| adaptive), task);
        match (&event.payload, env.project_id) {
            (Payload::Prompt(prompt), _) => {
                let at = env.occurred_at_ms;
                let copied = copies
                    .get(&env.device_id)
                    .is_some_and(|spans| touches(spans, at, at));
                if env.actor == Actor::Human
                    && grade(event) == Grade::Act
                    && !copied
                    && (!adaptive || scoped::effort(prompt).is_some())
                {
                    typed.insert(task, env.occurred_at_ms);
                } else {
                    typed.remove(&task);
                }
            }
            // One reply for each prompt. A hook that keeps the agent going has nobody waiting for the next.
            (Payload::RunEnd(_), Some(project))
                if typed
                    .remove(&task)
                    .is_some_and(|sent| env.occurred_at_ms - sent <= attention.reply_expiry_ms) =>
            {
                let at = env.occurred_at_ms;
                replies
                    .entry(id)
                    .or_default()
                    .entry(project)
                    .or_default()
                    .push(Span::new(at, at));
            }
            _ => {}
        }
    }
    let empty = BTreeMap::new();
    if adaptive {
        for (id, device) in devices {
            near(&mut [device], replies.get(id).unwrap_or(&empty), attention);
        }
    } else {
        let mut all: Vec<_> = devices.values_mut().collect();
        near(
            &mut all,
            replies.get(&Uuid::nil()).unwrap_or(&empty),
            attention,
        );
    }
}

fn near(devices: &mut [&mut Device], replies: &BTreeMap<Uuid, Vec<Span>>, attention: &Attention) {
    for (grade, reach) in [
        (Grade::Navigation, attention.navigation_reach_ms),
        (Grade::Presence, attention.presence_reach_ms),
    ] {
        let mut above = replies.clone();
        for anchor in devices.iter().flat_map(|d| &d.anchors) {
            if anchor.grade > grade {
                above.entry(anchor.project).or_default().push(anchor.span);
            }
        }
        for spans in above.values_mut() {
            *spans = union(
                spans
                    .drain(..)
                    .map(|s| Span::new(s.start - reach, s.end + reach)),
            );
        }
        for device in devices.iter_mut() {
            let editor = &device.editor;
            let mut kept = Vec::with_capacity(device.anchors.len());
            for a in device.anchors.drain(..) {
                if a.grade != grade
                    || (attention.followup_words_per_minute.is_none()
                        && a.strong.is_none()
                        && !reporting(editor, a.span.start))
                {
                    kept.push(a);
                    continue;
                }
                let spans = above.get(&a.project).map_or(&[][..], |s| s.as_slice());
                let parts = since(spans, |s| s.end, a.span.start)
                    .iter()
                    .take_while(|s| s.start <= a.span.end)
                    .map(|s| Span::new(s.start.max(a.span.start), s.end.min(a.span.end)))
                    // A stretch cut down to nothing would be taken for a moment that holds.
                    .filter(|part| a.span.is_empty() || !part.is_empty());
                kept.extend(parts.map(|span| Anchor { span, ..a.clone() }));
            }
            device.anchors = kept;
            device.sort();
        }
    }
}

/// Reading a reply and what it changed, counted back from what you did next. Coming back an hour later to read for a
/// minute counts the minute. Focus somewhere else, a locked screen or another reply since takes its part out.
fn reading_before_acts(
    events: &[&Event],
    devices: &BTreeMap<Uuid, Device>,
    rules: &Evidence,
    attention: &Attention,
    cutoff: i64,
    candidates: &mut Vec<Candidate>,
    private: bool,
) {
    // Everything that ends a wait for a reply, in time order.
    let adaptive = attention.followup_words_per_minute.is_some();
    let mut acts: BTreeMap<_, Vec<(&Anchor, &Device)>> = BTreeMap::new();
    let local = |id| if adaptive { id } else { Uuid::nil() };
    for (&id, device) in devices {
        for a in &device.anchors {
            if a.grade > Grade::Presence && !a.click {
                acts.entry((local(id), a.project))
                    .or_default()
                    .push((a, device));
            }
        }
    }
    for times in acts.values_mut() {
        times.sort_by_key(|(a, _)| a.span.start);
    }
    let mut lines = BTreeMap::<_, i64>::new();
    for event in events {
        let env = &event.envelope;
        let (Some(project), Some(run)) = (
            env.project_id,
            env.run_id.as_ref().or(env.session_id.as_ref()),
        ) else {
            continue;
        };
        let words = match &event.payload {
            Payload::ArtifactChange(change) if env.actor == Actor::Agent => {
                *lines
                    .entry((
                        env.device_id,
                        local(project),
                        env.source_id.as_str(),
                        run.as_str(),
                    ))
                    .or_default() += i64::from(change.lines_added.unwrap_or(0))
                    + i64::from(change.lines_removed.unwrap_or(0));
                continue;
            }
            Payload::RunEnd(end) => i64::from(end.visible_words.unwrap_or(0)),
            _ => continue,
        };
        let changed = lines
            .remove(&(
                env.device_id,
                local(project),
                env.source_id.as_str(),
                run.as_str(),
            ))
            .unwrap_or_default();
        if words == 0 && changed == 0 {
            continue;
        }
        let at = env.occurred_at_ms;
        let Some(&(act, device)) = acts
            .get(&(local(env.device_id), project))
            .map(|times| since(times, |(a, _)| a.span.start, at + 1))
            .and_then(|times| times.first())
            .filter(|(a, _)| {
                a.span.start - at <= attention.reply_expiry_ms && a.span.start <= cutoff
            })
        else {
            continue;
        };
        let (to, present_from, next_task) = (act.span.start, act.present_from, act.task.as_deref());
        let same =
            next_task.is_some() && next_task == env.root_task_id.as_ref().map(|s| s.as_str());
        let mut resume = at;
        if adaptive {
            let Some(&until) = device.answers.get(&env.event_id) else {
                continue;
            };
            if to >= until {
                continue;
            }
            // Only silent interruptions of other tasks can occur before 'until'.
            let ends = &device.completions[&project];
            if let Some(&interrupted) = ends[..ends.partition_point(|&x| x <= to)].last()
                && interrupted > at
            {
                if !same || present_from == i64::MIN {
                    continue;
                }
                resume = interrupted;
            }
        }
        // A different task is at most project-level support. Without a presence
        // sample, it cannot vouch for what happened before the switch.
        if adaptive && next_task.is_some() && !same && present_from == i64::MIN {
            continue;
        }
        let speed = attention
            .followup_words_per_minute
            .filter(|_| next_task.is_some())
            .unwrap_or(rules.reading_words_per_minute);
        // In the private trial require a same-device, same-project action on the
        // reply's task. Direct observations displace inference only at the actual
        // overlap in credit::resolve. Never infer a missing review from an idle editor.
        let omit_lines = if private {
            !same
        } else {
            devices.values().any(|d| reporting(&d.editor, at))
        };
        let windows = if private {
            since(&device.windows, |t| *t, to - REPORTING_MS)
                .first()
                .is_some_and(|t| *t <= to)
        } else {
            reporting(&device.windows, to)
        };
        let budget = rules.reading_cap_ms.min(
            // Windows that report show you getting to it.
            if windows {
                0
            } else {
                rules.reading_base_ms
            } + words * 60_000 / speed
                // An editor that reports shows a review as it happens.
                + if omit_lines {
                    0
                } else {
                    changed.saturating_mul(attention.line_read_ms)
                },
        );
        // A late return to a new task is weak evidence of reading a long reply.
        let budget = if adaptive
            && next_task.is_some()
            && !same
            && present_from > at
            && to - at > 2 * budget
        {
            budget.min(60_000)
        } else {
            budget
        };
        // From when you last came back to the project's window, if you left it.
        let mut away = false;
        let mut back = at;
        for &(t, p, focused) in since(&device.focus, |f| f.0, at)
            .iter()
            .take_while(|f| f.0 <= to)
        {
            let here = focused && (p == project || p == ANY_PROJECT);
            if here && away {
                back = t;
            }
            away = !here && (away || focused || p == project || p == ANY_PROJECT);
        }
        let from = resume.max(to - budget).max(present_from).max(back);
        // Work on something else in between isn't reading this.
        let other = since(&device.anchors, |a| a.span.start, from - LONGEST_ANCHOR_MS)
            .iter()
            .take_while(|a| a.span.start < to)
            .filter(|a| a.project != project && !a.unplaced)
            .map(|a| a.span.end)
            .max();
        let mut from = from.max(other.unwrap_or(from)).min(to);
        if adaptive
            && let Some(&(sent, _)) = since(&device.submissions, |s| s.0, from)
                .iter()
                .take_while(|s| s.0 <= to)
                .filter(|s| s.1 != project)
                .last()
        {
            from = sent;
        }
        for part in subtract(Span::new(from, to), &device.absent) {
            candidates.push(Candidate {
                span: part,
                project,
                tier: Tier::Corroborated,
                reason: Reason::BoundedRead,
                task: task_of(event),
                role: Role::Evaluation,
                qualified: true,
                click: false,
            });
        }
    }
}

/// Reading an agent's reply: from the reply to your next action, only when focus and that action corroborate it
/// within a window sized to the reply. The size caps the estimate; it never creates time by itself.
fn reading(
    events: &[&Event],
    devices: &BTreeMap<Uuid, Device>,
    rules: &Evidence,
    cutoff: i64,
    candidates: &mut Vec<Candidate>,
) {
    for event in events {
        let (Payload::RunEnd(end), Some(project)) = (&event.payload, event.envelope.project_id)
        else {
            continue;
        };
        let Some(words) = end.visible_words.filter(|w| *w > 0) else {
            continue;
        };
        let at = event.envelope.occurred_at_ms;
        let window = rules.reading_cap_ms.min(
            rules.reading_base_ms + i64::from(words) * 60_000 / rules.reading_words_per_minute,
        );
        let next = devices
            .values()
            .filter_map(|device| {
                let action = since(&device.anchors, |a| a.span.start, at.saturating_add(1))
                    .iter()
                    .take_while(|a| a.span.start - at <= window)
                    .find(|a| a.project == project && a.strong.is_some() && !a.click)?;
                Some((action.span.start, device))
            })
            .min_by_key(|(start, _)| *start);
        let Some((to, device)) = next else { continue };
        let focused = since(&device.focus, |f| f.0, at - rules.focus_validity_ms)
            .iter()
            .take_while(|f| f.0 <= to)
            .any(|&(_, p, f)| f && p == project);
        if focused
            && !touches(&device.absent, at, to)
            && !device.left(project, at, to)
            && to.min(cutoff) > at
        {
            candidates.push(Candidate {
                span: Span::new(at, to.min(cutoff)),
                project,
                tier: Tier::Corroborated,
                reason: Reason::BoundedRead,
                task: task_of(event),
                role: Role::Evaluation,
                qualified: true,
                click: false,
            });
        }
    }
}

struct Building<'a> {
    source: &'a str,
    project: Uuid,
    device: Uuid,
    run: String,
    task: Option<String>,
    parent: Option<String>,
    harness: String,
    model: Option<String>,
    live: bool,
    remote: bool,
    start: i64,
    confirmed: Vec<i64>,
    end: Option<i64>,
    waits: Vec<Span>,
    waiting_since: Option<i64>,
    tools: ToolLog<'a>,
}

/// Follows one run's tool calls to spot progress and repetition.
#[derive(Default)]
struct ToolLog<'a> {
    seen: HashSet<&'a str>,
    last_boundary: i64,
    repeating: BTreeMap<&'a str, i64>,
    repeated: Vec<Span>,
    progress: bool,
    open: BTreeMap<&'a str, i64>,
    activity: Vec<Span>,
}

impl<'a> ToolLog<'a> {
    fn started(
        &mut self,
        at: i64,
        tool: ToolCategory,
        operation: &'a str,
        signature: Option<&'a str>,
    ) {
        // A repeat that never reported its end lasts until the next call.
        for (_, from) in std::mem::take(&mut self.repeating) {
            self.repeated.push(Span::new(from, at));
        }
        if tool == ToolCategory::Edit {
            self.seen.clear();
        }
        match signature {
            Some(s) if tool != ToolCategory::Edit && !self.seen.insert(s) => {
                self.repeating.insert(operation, self.last_boundary);
            }
            _ => {
                self.progress |= tool != ToolCategory::Other;
                if tool != ToolCategory::Other {
                    self.open.insert(operation, at);
                    self.activity.push(Span::new(at, at));
                }
            }
        }
    }

    /// The agent changed a file, whichever harness reported it.
    fn changed(&mut self, at: i64) {
        self.seen.clear();
        self.progress = true;
        self.activity.push(Span::new(at, at));
    }

    fn ended(&mut self, at: i64, operation: &str) {
        if let Some(from) = self.repeating.remove(operation) {
            self.repeated.push(Span::new(from, at));
        }
        if let Some(from) = self.open.remove(operation) {
            self.activity.push(Span::new(from, at));
        }
        self.last_boundary = at;
    }

    fn finish(&self, end: i64) -> Vec<Span> {
        union(
            self.repeated
                .iter()
                .copied()
                .chain(self.repeating.values().map(|&from| Span::new(from, end))),
        )
    }
}

fn agent_runs(
    events: &[&Event],
    devices: &BTreeMap<Uuid, Device>,
    rules: &Evidence,
    cutoff: i64,
) -> Vec<Run> {
    // Source-local run names can be reused on the same device in different projects.
    // Every validated lifecycle event carries a project; never borrow a boundary from another.
    // Device and run come first to keep the ordering of unaffected histories unchanged.
    let mut building = BTreeMap::new();
    for event in events {
        let env = &event.envelope;
        let (Some(project), Some(run)) = (
            env.project_id,
            env.run_id.as_ref().or(env.session_id.as_ref()),
        ) else {
            continue;
        };
        let key = (env.device_id, run.as_str(), project, env.source_id.as_str());
        let at = env.occurred_at_ms;
        if let Payload::RunStart(start) = &event.payload {
            building.entry(key).or_insert_with(|| Building {
                source: env.source_id.as_str(),
                project,
                device: env.device_id,
                run: run.as_str().to_owned(),
                task: task_of(event),
                parent: env.parent_run_id.as_ref().map(|p| p.as_str().to_owned()),
                harness: start.harness.as_str().to_owned(),
                model: start.model.as_ref().map(|m| m.as_str().to_owned()),
                live: env.coverage.iter().any(|c| c.as_str() == "agent_liveness"),
                remote: env
                    .coverage
                    .iter()
                    .any(|c| c.as_str() == "remote_execution"),
                start: at,
                confirmed: vec![at],
                end: None,
                waits: Vec::new(),
                waiting_since: None,
                tools: ToolLog {
                    last_boundary: at,
                    ..Default::default()
                },
            });
            continue;
        }
        let Some(entry) = building
            .get_mut(&key)
            .filter(|b| b.end.is_none() && at >= b.start)
        else {
            continue;
        };
        match &event.payload {
            Payload::Liveness(_) => entry.confirmed.push(at),
            Payload::ToolStart(tool) => {
                entry.confirmed.push(at);
                entry.tools.started(
                    at,
                    tool.tool,
                    tool.operation_id.as_str(),
                    tool.signature.as_ref().map(|s| s.as_str()),
                );
            }
            Payload::ToolEnd(tool) => {
                entry.confirmed.push(at);
                entry.tools.ended(at, tool.operation_id.as_str());
            }
            Payload::WaitStart(_) => {
                entry.confirmed.push(at);
                entry.waiting_since.get_or_insert(at);
            }
            Payload::WaitEnd(_) => {
                entry.confirmed.push(at);
                if let Some(from) = entry.waiting_since.take() {
                    entry.waits.push(Span::new(from, at));
                }
            }
            Payload::ArtifactChange(_) if env.actor == Actor::Agent => {
                entry.confirmed.push(at);
                entry.tools.changed(at);
            }
            Payload::RunEnd(_) => {
                entry.confirmed.push(at);
                entry.end = Some(at);
            }
            _ => {}
        }
    }

    // A child may inherit its parent's task only inside the same project and device.
    let root_task = |b: &Building| {
        let mut current = b.run.as_str();
        for _ in 0..16 {
            let Some(node) = building.get(&(b.device, current, b.project, b.source)) else {
                break;
            };
            if let Some(task) = &node.task {
                return task.clone();
            }
            let Some(parent) = node.parent.as_deref() else {
                break;
            };
            current = parent;
        }
        current.to_owned()
    };

    building
        .values()
        .map(|b| {
            let last = *b.confirmed.iter().max().expect("a run has its start");
            let mut active = Vec::new();
            let mut uncertain = false;
            if b.live {
                // Adapters that send liveness: a silence longer than the window ends that stretch.
                let mut times = b.confirmed.clone();
                times.sort_unstable();
                let mut from = times[0];
                for pair in times.windows(2) {
                    if pair[1] - pair[0] > rules.liveness_ms {
                        active.push(Span::new(from, pair[0] + rules.liveness_tolerance_ms));
                        from = pair[1];
                        uncertain = true;
                    }
                }
                let tail = if b.end.is_some() {
                    last
                } else {
                    last + rules.liveness_tolerance_ms
                };
                active.push(Span::new(from, tail));
            } else if let Some(end) = b.end {
                active.push(Span::new(b.start, end));
            } else {
                // No stop observed: the run is only known as far as its last sign of life.
                active.push(Span::new(b.start, last + rules.liveness_ms));
                uncertain = true;
            }
            uncertain |= b.end.is_none();
            let mut holes = b.waits.clone();
            if let Some(from) = b.waiting_since {
                holes.push(Span::new(from, b.end.unwrap_or(cutoff)));
            }
            if !b.remote {
                if let Some(device) = devices.get(&b.device) {
                    holes.extend(device.asleep.iter().copied());
                }
            }
            let holes = union(holes);
            let active = union(
                active
                    .into_iter()
                    .flat_map(|s| subtract(Span::new(s.start, s.end.min(cutoff)), &holes)),
            );
            let end = active.last().map_or(b.start, |s| s.end);
            let repeated = b.tools.finish(end);
            let mut activity = b.tools.activity.clone();
            // An operation with no reported end runs until the run does.
            activity.extend(b.tools.open.values().map(|&from| Span::new(from, end)));
            activity.push(Span::new(b.start, b.start));
            activity.sort_unstable();
            Run {
                activity,
                progress: b.tools.progress,
                repeated,
                project: b.project,
                device: b.device,
                source: b.source.to_owned(),
                run: b.run.clone(),
                task: root_task(b),
                harness: b.harness.clone(),
                model: b.model.clone(),
                active,
                ended: b.end.is_some(),
                uncertain_tail: uncertain,
            }
        })
        .collect()
}

/// Delegated execution that could earn under the diminishing model: runs that stopped and made progress,
/// without their repeated stretches. Whether a person directed and evaluated each one is decided with the ledger.
fn diminishing_opportunities(runs: &[Run], progress_window: i64) -> Vec<Opportunity> {
    let mut out = Vec::new();
    for run in runs.iter().filter(|r| r.ended && r.progress) {
        let (Some(first), Some(last)) = (run.active.first(), run.active.last()) else {
            continue;
        };
        // A run keeps earning only while its work moves on: a while after each operation, and while one runs.
        let moving = union(
            run.activity
                .iter()
                .map(|a| Span::new(a.start, a.end + progress_window)),
        );
        for span in moving
            .iter()
            .flat_map(|m| run.active.iter().filter_map(|a| a.clip(*m)))
        {
            for part in subtract(span, &run.repeated) {
                out.push(Opportunity {
                    span: part,
                    project: run.project,
                    task: run.task.clone(),
                    lane: Lane::Agent,
                    run_start: first.start,
                    run_end: last.end,
                });
            }
        }
    }
    out
}

/// For shadow policies: where agent execution could carry a task's allowance. A task is closed once every run
/// of it stopped, within a day of the first one.
fn delegation(
    runs: &[Run],
    devices: &BTreeMap<Uuid, Device>,
    rules: &Evidence,
    cutoff: i64,
) -> (Vec<Opportunity>, BTreeSet<TaskKey>) {
    let mut opportunities = Vec::new();
    let mut tasks: BTreeMap<TaskKey, (bool, i64, i64)> = BTreeMap::new();
    for run in runs {
        let (Some(first), Some(last)) = (run.active.first(), run.active.last()) else {
            continue;
        };
        let entry =
            tasks
                .entry((run.project, run.task.clone()))
                .or_insert((true, first.start, last.end));
        entry.0 &= run.ended;
        entry.1 = entry.1.min(first.start);
        entry.2 = entry.2.max(last.end);
        let focused = union(devices.values().flat_map(|d| {
            d.focus
                .iter()
                .filter(|f| f.2 && f.1 == run.project)
                .map(|f| Span::new(f.0, (f.0 + rules.focus_validity_ms).min(cutoff)))
        }));
        for span in &run.active {
            for part in subtract(*span, &focused) {
                opportunities.push(Opportunity {
                    span: part,
                    project: run.project,
                    task: run.task.clone(),
                    lane: Lane::Agent,
                    run_start: first.start,
                    run_end: last.end,
                });
            }
            for part in focused.iter().filter_map(|f| f.clip(*span)) {
                opportunities.push(Opportunity {
                    span: part,
                    project: run.project,
                    task: run.task.clone(),
                    lane: Lane::Waiting,
                    run_start: first.start,
                    run_end: last.end,
                });
            }
        }
    }
    let closed = tasks
        .into_iter()
        .filter(|(_, (ended, first, last))| *ended && last - first <= 24 * 3_600_000)
        .map(|(key, _)| key)
        .collect();
    (opportunities, closed)
}
