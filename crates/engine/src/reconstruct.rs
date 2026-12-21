// SPDX-License-Identifier: AGPL-3.0-only
//! Turns observations into bounded candidates (PRD §7). Nothing here fills a gap that isn't closed on both
//! sides, and no agent event ever becomes evidence that a person was there.

use crate::credit::{Candidate, Lane, Opportunity, Role, TaskKey, Tier};
use crate::policy::{Allowance, Evidence, Policy};
use crate::reason::Reason;
use crate::span::{Span, subtract, touches, union};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use tandem_events::payload::{Activity, InterventionKind, PresenceState, Surface, ToolCategory};
use tandem_events::{Actor, Event, Payload};
use uuid::Uuid;

/// One agent execution, kept for runtime analytics whatever the policy credits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub project: Uuid,
    pub device: Uuid,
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
}

/// The entries of a time-ordered list from `from` onwards. Scanning the whole list for every observation made a
/// long history cost its square.
fn since<T>(list: &[T], at: impl Fn(&T) -> i64, from: i64) -> &[T] {
    &list[list.partition_point(|item| at(item) < from)..]
}

impl Device {
    /// Whether anything on this device points away from `project` between two moments.
    fn left(&self, project: Uuid, from: i64, to: i64) -> bool {
        self.hold_end(project, from, to) < to
    }

    /// Where a forward hold from `at` on `project` must stop.
    fn hold_end(&self, project: Uuid, at: i64, mut end: i64) -> i64 {
        let away = since(&self.focus, |f| f.0, at.saturating_add(1))
            .iter()
            .take_while(|f| f.0 < end)
            .find(|&&(_, p, focused)| (focused && p != project) || (!focused && p == project));
        if let Some(&(t, ..)) = away {
            end = t;
        }
        let other = since(&self.anchors, |a| a.span.start, at.saturating_add(1))
            .iter()
            .take_while(|a| a.span.start < end)
            .find(|a| a.project != project);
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
    let rules = &policy.evidence;
    let mut devices: BTreeMap<Uuid, Device> = BTreeMap::new();
    let mut open: BTreeMap<(Uuid, u8), i64> = BTreeMap::new();

    for event in events {
        let env = &event.envelope;
        let at = env.occurred_at_ms;
        let device = devices.entry(env.device_id).or_default();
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
                if let Some(project) = env.project_id {
                    device.focus.push((at, project, focus.focused));
                }
            }
            Payload::Heartbeat(_) => {
                if let (Some(project), Actor::Human | Actor::Unknown) = (env.project_id, env.actor)
                {
                    device.anchors.push(Anchor {
                        span: Span::new(at, at),
                        project,
                        strong: None,
                        task: None,
                        click: false,
                    });
                }
            }
            _ => {
                let (Some(project), Some((measured, reason, role))) =
                    (env.project_id, human_anchor(event))
                else {
                    continue;
                };
                let span = match (&event.payload, measured) {
                    // A measured span starts at its time. Prompt composition was measured up to the submit.
                    (Payload::HumanSpan(_), Some(ms)) => Span::new(at, at + ms),
                    (Payload::Prompt(_), Some(ms)) => Span::new(at - ms.min(10 * 60_000), at),
                    _ => Span::new(at, at),
                };
                device.anchors.push(Anchor {
                    span,
                    project,
                    strong: Some((reason, role)),
                    task: task_of(event),
                    click: is_click(&event.payload),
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
        device
            .anchors
            .sort_by_key(|a| (a.span.start, a.span.end, a.project));
        focus_seen.extend(device.focus.iter().map(|f| f.1));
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
            let span = if anchor.span.is_empty() {
                let at = anchor.span.start;
                if touches(&device.absent, at, at) {
                    continue;
                }
                Span::new(
                    at,
                    device.hold_end(anchor.project, at, at + rules.direct_hold_ms),
                )
            } else {
                anchor.span
            };
            push(
                span,
                anchor.project,
                Tier::Direct,
                reason,
                anchor.task.clone(),
                role,
                anchor.click,
            );
        }
        bridges(device, rules, &mut push);
    }

    reading(events, &devices, rules, cutoff, &mut candidates);
    let runs = agent_runs(events, &devices, rules, cutoff);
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
    let absent = union(devices.values().flat_map(|d| d.absent.iter().copied()));
    let mut focus: Vec<(i64, Uuid, bool)> = devices
        .values()
        .flat_map(|d| d.focus.iter().copied())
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

/// A quiet gap between two observations of one project, closed on both sides.
fn bridges(
    device: &Device,
    rules: &Evidence,
    push: &mut impl FnMut(Span, Uuid, Tier, Reason, Option<String>, Role, bool),
) {
    let mut last: Option<&Anchor> = None;
    for anchor in device.anchors.iter().filter(|a| !a.click) {
        if let Some(prev) = last.filter(|p| p.project == anchor.project) {
            let (from, to) = (prev.span.end, anchor.span.start);
            let both_strong = prev.strong.is_some() && anchor.strong.is_some();
            let limit = if both_strong {
                rules.bridge_gap_ms
            } else {
                rules.heartbeat_gap_ms
            };
            if to > from
                && to - from <= limit
                && !touches(&device.absent, from, to)
                && !device.left(prev.project, from, to)
            {
                let (tier, reason) = if both_strong {
                    (Tier::Corroborated, Reason::TwoSidedBridge)
                } else {
                    (Tier::Legacy, Reason::LegacyHeartbeat)
                };
                let task = (prev.task == anchor.task)
                    .then(|| prev.task.clone())
                    .flatten();
                push(
                    Span::new(from, to),
                    anchor.project,
                    tier,
                    reason,
                    task,
                    Role::Other,
                    false,
                );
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

struct Building {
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
    tools: ToolLog,
}

/// Follows one run's tool calls to spot progress and repetition.
#[derive(Default)]
struct ToolLog {
    seen: BTreeSet<String>,
    last_boundary: i64,
    repeating: BTreeMap<String, i64>,
    repeated: Vec<Span>,
    progress: bool,
    open: BTreeMap<String, i64>,
    activity: Vec<Span>,
}

impl ToolLog {
    fn started(&mut self, at: i64, tool: ToolCategory, operation: &str, signature: Option<&str>) {
        // A repeat that never reported its end lasts until the next call.
        for (_, from) in std::mem::take(&mut self.repeating) {
            self.repeated.push(Span::new(from, at));
        }
        if tool == ToolCategory::Edit {
            self.seen.clear();
        }
        match signature {
            Some(s) if tool != ToolCategory::Edit && !self.seen.insert(s.to_owned()) => {
                self.repeating
                    .insert(operation.to_owned(), self.last_boundary);
            }
            _ => {
                self.progress |= tool != ToolCategory::Other;
                if tool != ToolCategory::Other {
                    self.open.insert(operation.to_owned(), at);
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
    let mut building: BTreeMap<(Uuid, &str, Uuid), Building> = BTreeMap::new();
    for event in events {
        let env = &event.envelope;
        let (Some(project), Some(run)) = (
            env.project_id,
            env.run_id.as_ref().or(env.session_id.as_ref()),
        ) else {
            continue;
        };
        let key = (env.device_id, run.as_str(), project);
        let at = env.occurred_at_ms;
        if let Payload::RunStart(start) = &event.payload {
            building.entry(key).or_insert_with(|| Building {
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
            let Some(node) = building.get(&(b.device, current, b.project)) else {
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
