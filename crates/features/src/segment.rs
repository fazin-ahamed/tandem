// SPDX-License-Identifier: AGPL-3.0-only
//! Elementary segmentation (PRD §6.1). Work is split into non-overlapping segments at the points
//! where the situation demonstrably changed, and each segment is read again at three time scales.
//!
//! Two entry points, deliberately separate functions: [`segment_finalized`] closes a trace and may
//! look at all of it, [`segment_online`] is handed a cutoff and cannot see past it. The online path
//! marks its trailing segment `open`, because the next event could still extend it.
//!
//! Absence is reported, never guessed. A window with no presence event says presence was not
//! observed, not that the person was away.

use crate::observe::{Boundary, ObsKind, Observation, Trace, human_initiated, source_group_of};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use tandem_events::feature::SourceGroup;
use tandem_events::payload::{Activity, Outcome};
use tandem_events::{Actor, Slug};
use uuid::Uuid;

/// The three scales the spec names: 30 s, 2 min, 10 min.
pub const DEFAULT_SCALES_MS: [u64; 3] = [30_000, 120_000, 600_000];
/// Silence longer than this closes a segment: nothing connects the two sides.
pub const DEFAULT_MAX_STRIDE_MS: u64 = 15_000;
/// Most events one segment lists. Counts stay exact; the id list is flagged as cut.
pub const MAX_SEGMENT_EVENTS: usize = 4096;
/// Most sources a coverage list names.
pub const MAX_SOURCES: usize = 24;

/// Tuning for one segmentation pass.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SegmentOptions {
    /// Quiet longer than this starts a new segment.
    pub max_stride_ms: u64,
    /// The trailing windows each segment is read at, shortest first.
    pub scales_ms: Vec<u64>,
    /// Set to skip the multiscale pass when only the cuts are wanted.
    pub multiscale: bool,
}

impl Default for SegmentOptions {
    fn default() -> Self {
        SegmentOptions {
            max_stride_ms: DEFAULT_MAX_STRIDE_MS,
            scales_ms: DEFAULT_SCALES_MS.to_vec(),
            multiscale: true,
        }
    }
}

/// Something this window could not answer. Listing these is how absence is recorded rather than
/// inferred.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Gap {
    /// No presence or focus event reached this window.
    Presence,
    /// Nothing here was measurably done by a person.
    HumanSignal,
    /// No agent activity reached this window.
    Agent,
    /// No artifact change reached this window.
    Artifact,
    /// No test, build or check reached this window.
    Check,
    /// The window spans no project, or more than one.
    Project,
    /// Some times here were reported rather than measured.
    Clock,
    /// This window ends at the horizon or the cutoff, not at a real boundary.
    Tail,
    /// The list was cut at a cap.
    Truncated,
}

/// How much of a window one source covered.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceCoverage {
    pub source: Slug,
    pub observations: u32,
    pub span_ms: u64,
    /// Another source here shares this one's origin group, so the two are one report, not two.
    pub shared_origin: bool,
}

/// The counts for one fixed time range.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowFeatures {
    pub scale_ms: u64,
    pub start_ms: i64,
    pub end_ms: i64,
    /// Union of human-only and agent-only time, never the sum of the two.
    pub active_ms: u64,
    /// Time with a person acting and no agent running.
    pub human_ms: u64,
    /// Time an agent was running with no person acting.
    pub agent_ms: u64,
    /// Time both were active, so neither side's claim covers it alone.
    pub shared_ms: u64,
    /// Agent time while the person was away or the agent was waiting on an answer.
    pub unattended_ms: u64,
    /// Time with neither a human action nor an agent run, bounded by a real away signal.
    pub away_ms: u64,
    pub prompts: u32,
    pub tool_calls: u32,
    pub artifacts: u32,
    pub checks: u32,
    pub checks_passed: u32,
    pub checks_failed: u32,
    /// Tool calls whose device-keyed signature an earlier call of the same run already had. Derived from the calls
    /// themselves: what a client says about its own repetition is never read.
    pub repeated_calls: u32,
    /// Checks that name a revision this run produced, so the evaluation is tied to those changes and not to the project.
    pub linked_checks: u32,
    /// Checks that name no revision their own run produced, but one a related run did: a parent or child run, or a
    /// run under the same root task. The relation is read from the events' run ids, never assumed.
    pub related_checks: u32,
    /// Checks of a run, or of nothing in particular, that name no revision of their own or of a related run.
    pub unlinked_checks: u32,
    /// Checks that left changed files out of their list because it is cut at eight. Their missing links say nothing
    /// about what they evaluated, so they are counted apart.
    pub truncated_checks: u32,
    /// Artifact changes in the window whose parent revision this device had already seen, so they continue a chain.
    pub chained_changes: u32,
    pub agent_runs: u32,
    /// Human spans that were typing or editing. A count, never what was typed.
    pub human_input: u32,
    pub coverage: Vec<SourceCoverage>,
    pub gaps: Vec<Gap>,
}

/// One non-overlapping piece of work.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Segment {
    /// Position in this pass. Order is canonical, so the index is stable for one input set.
    pub index: u32,
    pub start_ms: i64,
    pub end_ms: i64,
    /// True only for the trailing segment of an online pass: it may still grow.
    pub open: bool,
    /// The transition that started the next segment, or `None` at the end of the trace.
    pub cut: Boundary,
    pub projects: Vec<Uuid>,
    pub events: Vec<Uuid>,
    /// Features over exactly this segment.
    pub span: WindowFeatures,
    /// This range read at each configured scale, shortest first.
    pub windows: Vec<WindowFeatures>,
}

impl Segment {
    pub fn duration_ms(&self) -> u64 {
        self.end_ms.saturating_sub(self.start_ms).max(0) as u64
    }
}

/// Segment a closed trace. Nothing is provisional: every segment ended at a boundary, a project
/// change or a gap wider than the stride.
pub fn segment_finalized(trace: &Trace, options: &SegmentOptions) -> Vec<Segment> {
    segment_over(&trace.observations, options, None)
}

/// Segment only what arrived by `cutoff_ms`. Later events are dropped before anything is counted, so
/// the result cannot depend on the future. The same observations in any arrival order, plus any set
/// of later ones, give the same segments.
pub fn segment_online(
    observations: &[Observation],
    cutoff_ms: i64,
    options: &SegmentOptions,
) -> Vec<Segment> {
    let prefix: Vec<Observation> = observations
        .iter()
        .filter(|observation| observation.occurred_at_ms <= cutoff_ms)
        .cloned()
        .collect();
    let mut segments = segment_over(&prefix, options, Some(cutoff_ms));
    if let Some(last) = segments.last_mut() {
        last.open = true;
        push_gap(&mut last.span.gaps, Gap::Tail);
    }
    segments
}

fn segment_over(
    observations: &[Observation],
    options: &SegmentOptions,
    cutoff_ms: Option<i64>,
) -> Vec<Segment> {
    if observations.is_empty() {
        return Vec::new();
    }
    // Cuts walk the list in order, so the order has to be the canonical one and not the arrival one.
    let mut ordered: Vec<Observation> = observations.to_vec();
    ordered.sort_by(|a, b| {
        (
            a.occurred_at_ms,
            a.end_ms,
            a.source_id.as_str(),
            a.sequence,
            a.event_id,
        )
            .cmp(&(
                b.occurred_at_ms,
                b.end_ms,
                b.source_id.as_str(),
                b.sequence,
                b.event_id,
            ))
    });
    let observations = ordered.as_slice();
    let longest = observations
        .iter()
        .map(|o| o.end_ms.saturating_sub(o.occurred_at_ms))
        .max()
        .unwrap_or(0)
        .max(0);
    let intervals = Intervals::build(observations, cutoff_ms);
    let groups = cut(observations, options.max_stride_ms);
    let mut segments: Vec<Segment> = Vec::with_capacity(groups.len());
    for (position, group) in groups.iter().enumerate() {
        let next_cut = groups
            .get(position + 1)
            .and_then(|next| next.first())
            .map(|observation| observation.boundary)
            .unwrap_or(Boundary::None);
        // A segment may reach as far as the work it started, but not into the next segment.
        let limit = groups
            .get(position + 1)
            .and_then(|next| next.first())
            .map(|observation| observation.occurred_at_ms);
        segments.push(summarize_segment(
            group,
            next_cut,
            observations,
            longest,
            &intervals,
            options,
            segments.len() as u32,
            limit,
        ));
    }
    segments
}

/// Split into groups: a new one starts at a boundary that cuts, a project change, or a gap wider
/// than the stride. Groups stay in the trace's canonical order and never share an observation.
fn cut(observations: &[Observation], max_stride_ms: u64) -> Vec<Vec<&Observation>> {
    let mut groups: Vec<Vec<&Observation>> = Vec::new();
    let mut current: Vec<&Observation> = Vec::new();
    for observation in observations {
        let starts_new = match current.last() {
            None => true,
            Some(previous) => {
                let quiet = observation
                    .occurred_at_ms
                    .saturating_sub(previous.end_ms)
                    .max(0);
                let moved_project = match (previous.project_id, observation.project_id) {
                    (Some(a), Some(b)) => a != b,
                    _ => false,
                };
                observation.boundary.cuts()
                    || moved_project
                    || quiet > i64::try_from(max_stride_ms).unwrap_or(i64::MAX)
            }
        };
        if starts_new && !current.is_empty() {
            groups.push(std::mem::take(&mut current));
        }
        current.push(observation);
    }
    if !current.is_empty() {
        groups.push(current);
    }
    groups
}

fn summarize_segment(
    group: &[&Observation],
    cut: Boundary,
    all: &[Observation],
    longest: i64,
    intervals: &Intervals,
    options: &SegmentOptions,
    index: u32,
    limit: Option<i64>,
) -> Segment {
    let start_ms = group
        .iter()
        .map(|observation| observation.occurred_at_ms)
        .min()
        .unwrap_or(0);
    let end_ms = group
        .iter()
        .map(|observation| observation.end_ms)
        .max()
        .unwrap_or(start_ms);
    let end_ms = match limit {
        Some(edge) => end_ms.max(intervals.reaches(start_ms, end_ms).min(edge)),
        None => intervals.reaches(start_ms, end_ms),
    };
    let members: Vec<Observation> = group
        .iter()
        .map(|observation| (**observation).clone())
        .collect();

    let mut events: Vec<Uuid> = group
        .iter()
        .map(|observation| observation.event_id)
        .collect();
    events.sort_unstable();
    events.dedup();
    let truncated = events.len() > MAX_SEGMENT_EVENTS;
    if truncated {
        events.truncate(MAX_SEGMENT_EVENTS);
    }

    let mut projects: Vec<Uuid> = group
        .iter()
        .filter_map(|observation| observation.project_id)
        .collect();
    projects.sort_unstable();
    projects.dedup();

    let mut span = count(&members, all, intervals, start_ms, end_ms);
    span.scale_ms = end_ms.saturating_sub(start_ms).max(0) as u64;
    if truncated {
        push_gap(&mut span.gaps, Gap::Truncated);
    }

    let windows = options
        .multiscale
        .then(|| {
            options
                .scales_ms
                .iter()
                .map(|&scale_ms| {
                    let from = start_ms.saturating_sub(scale_ms as i64);
                    let reachable = near(all, |o| o.occurred_at_ms, longest, from, end_ms);
                    let mut window = count(reachable, all, intervals, from, end_ms);
                    window.scale_ms = scale_ms;
                    window.start_ms = from;
                    window.end_ms = end_ms;
                    window
                })
                .collect()
        })
        .unwrap_or_default();

    Segment {
        index,
        start_ms,
        end_ms,
        open: false,
        cut,
        projects,
        events,
        span,
        windows,
    }
}

/// How far back a call or a change can be and still be the earlier one. A check can come long after the edit it tests.
const LINK_REACH_MS: i64 = 6 * 60 * 60 * 1000;

/// What the events say about each other, read from the events and never from a count a client reported about itself.
/// `context` is everything within reach of the window in canonical order, so a call or a change from before the
/// window still counts as the earlier one. A check is linked when it names a revision its own run produced.
fn links(features: &mut WindowFeatures, context: &[Observation], from: i64, to: i64) {
    let mut signatures: BTreeSet<(Option<&str>, &str)> = BTreeSet::new();
    // Which runs produced each revision, and how runs relate. A revision is a digest of the file's bytes, so two runs
    // that name the same one mean the same content.
    let mut producers: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut parents: BTreeMap<&str, &str> = BTreeMap::new();
    let mut roots: BTreeMap<&str, &str> = BTreeMap::new();
    let mut revisions: BTreeSet<&str> = BTreeSet::new();
    for observation in context {
        let inside = observation.end_ms >= from && observation.occurred_at_ms <= to;
        let run = observation.run_id.as_ref().map(|id| id.as_str());
        if let Some(run) = run {
            if let Some(parent) = observation.parent_run_id.as_ref() {
                parents.entry(run).or_insert(parent.as_str());
            }
            if let Some(root) = observation.root_task_id.as_ref() {
                roots.entry(run).or_insert(root.as_str());
            }
        }
        match observation.kind {
            ObsKind::ToolStart => {
                if let Some(signature) = observation.resource.as_ref().map(|id| id.as_str()) {
                    if !signatures.insert((run, signature)) && inside {
                        features.repeated_calls += 1;
                    }
                }
            }
            ObsKind::Artifact => {
                if inside
                    && observation
                        .parent_revision
                        .as_ref()
                        .is_some_and(|parent| revisions.contains(parent.as_str()))
                {
                    features.chained_changes += 1;
                }
                if let Some(revision) = observation.revision.as_ref().map(|id| id.as_str()) {
                    if let Some(run) = run {
                        producers.entry(revision).or_default().insert(run);
                    }
                    revisions.insert(revision);
                }
            }
            ObsKind::Check if inside => {
                let named = || observation.revisions.iter().map(|r| r.as_str());
                let by = |wanted: &dyn Fn(&str) -> bool| {
                    named().any(|revision| {
                        producers
                            .get(revision)
                            .is_some_and(|runs| runs.iter().any(|other| wanted(other)))
                    })
                };
                match run {
                    Some(run) if by(&|other| other == run) => features.linked_checks += 1,
                    Some(run) if by(&|other| related(&parents, &roots, run, other)) => {
                        features.related_checks += 1
                    }
                    _ => features.unlinked_checks += 1,
                }
                if observation.omitted_revisions > 0 {
                    features.truncated_checks += 1;
                }
            }
            _ => {}
        }
    }
}

/// Whether two different runs are one task's: one descends from the other through the parent links the events
/// report, or both name the same root task. A run with no such link to the other is not related to it.
fn related<'a>(
    parents: &BTreeMap<&'a str, &'a str>,
    roots: &BTreeMap<&'a str, &'a str>,
    a: &'a str,
    b: &'a str,
) -> bool {
    if a == b {
        return true;
    }
    let descends = |mut child: &'a str, ancestor: &'a str| {
        // Bounded, so a cycle in what a client reported cannot loop.
        for _ in 0..16 {
            match parents.get(child) {
                Some(&parent) if parent == ancestor => return true,
                Some(&parent) => child = parent,
                None => return false,
            }
        }
        false
    };
    descends(a, b)
        || descends(b, a)
        || matches!((roots.get(a), roots.get(b)), (Some(x), Some(y)) if x == y)
}

/// Count the observations and intervals that reach `from..to`. An interval that began earlier and
/// runs through the range still counts for the part inside it.
fn count(
    observations: &[Observation],
    context: &[Observation],
    intervals: &Intervals,
    from: i64,
    to: i64,
) -> WindowFeatures {
    let mut features = WindowFeatures {
        start_ms: from,
        end_ms: to,
        ..Default::default()
    };
    // Only these targets can change a link counter. Most windows need no six-hour history.
    if intervals
        .link_targets
        .near(from, to)
        .iter()
        .any(|&(_, end)| end >= from)
    {
        links(
            &mut features,
            near(context, |o| o.occurred_at_ms, LINK_REACH_MS, from, to),
            from,
            to,
        );
    }
    let mut by_source: BTreeMap<String, (u32, i64, i64)> = BTreeMap::new();
    let mut projects: Vec<Uuid> = Vec::new();
    let mut presence_seen = false;
    let mut reported_time = false;

    for observation in observations
        .iter()
        .filter(|o| o.end_ms >= from && o.occurred_at_ms <= to)
    {
        match observation.kind {
            ObsKind::Prompt => features.prompts += 1,
            ObsKind::ToolStart => features.tool_calls += 1,
            ObsKind::Artifact => features.artifacts += 1,
            ObsKind::Check => {
                features.checks += 1;
                match observation.outcome {
                    Some(Outcome::Pass) => features.checks_passed += 1,
                    Some(Outcome::Fail) => features.checks_failed += 1,
                    // A run whose verdict was never reported moves no claim either way.
                    Some(Outcome::Ran) | None => {}
                }
            }
            ObsKind::RunStart => features.agent_runs += 1,
            ObsKind::HumanSpan => {
                if observation.actor == Actor::Human
                    && matches!(
                        observation.activity,
                        Some(Activity::Edit | Activity::Compose)
                    )
                {
                    features.human_input += 1;
                }
            }
            ObsKind::Presence | ObsKind::Focus => presence_seen = true,
            _ => {}
        }
        if let Some(project) = observation.project_id {
            projects.push(project);
        }
        reported_time |= !observation.observed;
        let entry = by_source
            .entry(observation.source_id.as_str().to_owned())
            .or_insert((0, observation.occurred_at_ms, observation.occurred_at_ms));
        entry.0 += 1;
        entry.1 = entry.1.min(observation.occurred_at_ms);
        entry.2 = entry.2.max(observation.end_ms);
    }

    // Only the part of an interval that falls inside the window counts.
    let clip = |list: &Timeline| -> Vec<(i64, i64)> {
        merge(
            &list
                .near(from, to)
                .iter()
                .filter_map(|(start, end)| {
                    let start = (*start).max(from);
                    let end = (*end).min(to);
                    (end > start).then_some((start, end))
                })
                .collect::<Vec<(i64, i64)>>(),
        )
    };
    let human = clip(&intervals.human);
    let running = clip(&intervals.agent);
    let idle = merge(&[clip(&intervals.away), clip(&intervals.waiting)].concat());
    let both = intersect(&human, &running);
    let busy = merge(&[human.as_slice(), running.as_slice()].concat());

    features.human_ms = total(&minus(&human, &running));
    features.agent_ms = total(&minus(&running, &human));
    features.shared_ms = total(&both);
    features.active_ms = total(&busy);
    features.unattended_ms = total(&intersect(&running, &idle));
    features.away_ms = total(&minus(&idle, &busy));

    projects.sort_unstable();
    projects.dedup();

    let mut group_counts: BTreeMap<&'static str, u32> = BTreeMap::new();
    for name in by_source.keys() {
        *group_counts.entry(origin_group(name)).or_insert(0) += 1;
    }
    let mut coverage: Vec<SourceCoverage> = by_source
        .iter()
        .map(|(name, (observations, start, end))| SourceCoverage {
            source: slug(name),
            observations: *observations,
            span_ms: (end.max(start) - start).max(0) as u64,
            shared_origin: group_counts.get(origin_group(name)).copied().unwrap_or(0) > 1,
        })
        .collect();
    coverage.sort_by(|a, b| a.source.as_str().cmp(b.source.as_str()));
    if coverage.len() > MAX_SOURCES {
        coverage.truncate(MAX_SOURCES);
        push_gap(&mut features.gaps, Gap::Truncated);
    }
    features.coverage = coverage;

    // A presence change outside this window can still describe it, so the window is not blind.
    let covered_by_presence = intervals
        .away
        .near(from, to)
        .iter()
        .chain(intervals.waiting.near(from, to))
        .any(|(start, end)| *start < to && *end > from);
    if !presence_seen && !covered_by_presence {
        push_gap(&mut features.gaps, Gap::Presence);
    }
    if features.human_ms == 0 && features.shared_ms == 0 && features.human_input == 0 {
        push_gap(&mut features.gaps, Gap::HumanSignal);
    }
    if features.agent_ms == 0 && features.shared_ms == 0 && features.agent_runs == 0 {
        push_gap(&mut features.gaps, Gap::Agent);
    }
    if features.artifacts == 0 {
        push_gap(&mut features.gaps, Gap::Artifact);
    }
    if features.checks == 0 {
        push_gap(&mut features.gaps, Gap::Check);
    }
    if projects.len() != 1 {
        push_gap(&mut features.gaps, Gap::Project);
    }
    if reported_time {
        push_gap(&mut features.gaps, Gap::Clock);
    }
    features
}

fn push_gap(gaps: &mut Vec<Gap>, gap: Gap) {
    if !gaps.contains(&gap) {
        gaps.push(gap);
        gaps.sort();
    }
}

/// A stable name for an origin group, used only to count how many sources share one origin.
fn origin_group(source: &str) -> &'static str {
    match source_group_of(&slug(source)) {
        SourceGroup::HarnessLocal => "harness_local",
        SourceGroup::EditorExtension => "editor_extension",
        SourceGroup::LocalDaemon => "local_daemon",
        SourceGroup::Hook => "hook",
        SourceGroup::ProviderShared => "provider_shared",
        SourceGroup::OsSensor => "os_sensor",
        SourceGroup::Other => "other",
    }
}

fn slug(value: &str) -> Slug {
    Slug::new(value).unwrap_or_else(|| Slug::new("unknown").expect("literal slug"))
}

/// The part of a list ordered by start that can reach `from..=to`, given that nothing in it lasts longer than
/// `longest`. Reading the whole history for every segment made a long one cost its square.
fn near<T>(list: &[T], start: impl Fn(&T) -> i64, longest: i64, from: i64, to: i64) -> &[T] {
    let first = list.partition_point(|item| start(item) < from.saturating_sub(longest));
    let end = list.partition_point(|item| start(item) <= to);
    &list[first..end.max(first)]
}

/// Intervals ordered by start, with the length of the longest.
#[derive(Clone, Debug, Default)]
struct Timeline {
    list: Vec<(i64, i64)>,
    longest: i64,
}

impl Timeline {
    fn new(mut list: Vec<(i64, i64)>) -> Self {
        list.sort_unstable();
        let longest = list
            .iter()
            .map(|(start, end)| end.saturating_sub(*start))
            .max()
            .unwrap_or(0)
            .max(0);
        Timeline { list, longest }
    }

    fn near(&self, from: i64, to: i64) -> &[(i64, i64)] {
        near(&self.list, |item| item.0, self.longest, from, to)
    }
}

/// Human, agent, waiting and away intervals for a whole trace, paired across start and end events.
#[derive(Clone, Debug, Default)]
struct Intervals {
    human: Timeline,
    agent: Timeline,
    waiting: Timeline,
    away: Timeline,
    /// Every interval this pass paired, before fusing. A segment uses it to reach as far as the
    /// work its own events started.
    opened: Timeline,
    link_targets: Timeline,
}

/// An activity whose end event had not arrived yet.
struct Pending {
    start_ms: i64,
    end_ms: Option<i64>,
}

impl Pending {
    fn closed(&mut self, at: i64) -> (i64, i64) {
        let end = self.end_ms.unwrap_or(at).max(self.start_ms);
        self.end_ms = Some(end);
        (self.start_ms, end)
    }
}

impl Intervals {
    fn build(observations: &[Observation], cutoff_ms: Option<i64>) -> Self {
        let horizon = cutoff_ms
            .or_else(|| observations.iter().map(|o| o.end_ms).max())
            .unwrap_or(0);
        let (mut human, mut agent) = (Vec::new(), Vec::new());
        let (mut waiting, mut away) = (Vec::new(), Vec::new());
        let mut runs: BTreeMap<String, Pending> = BTreeMap::new();
        let mut tools: BTreeMap<String, Pending> = BTreeMap::new();
        let mut waits: BTreeMap<String, Pending> = BTreeMap::new();
        let mut away_from: Option<i64> = None;
        let mut link_targets = Vec::new();

        for observation in observations {
            let at = observation.occurred_at_ms;
            if matches!(observation.kind, ObsKind::Check)
                || (observation.kind == ObsKind::ToolStart && observation.resource.is_some())
                || (observation.kind == ObsKind::Artifact && observation.parent_revision.is_some())
            {
                link_targets.push((at, observation.end_ms));
            }
            let run_key = observation.run_id.as_ref().map_or_else(
                || format!("event:{}", observation.event_id),
                |id| id.as_str().to_owned(),
            );
            let op_key = observation.operation_id.as_ref().map_or_else(
                || format!("event:{}", observation.event_id),
                |id| id.as_str().to_owned(),
            );
            match observation.kind {
                ObsKind::HumanSpan | ObsKind::Prompt
                    if human_initiated(observation.kind, observation.actor) =>
                {
                    human.push(observation.span());
                }
                ObsKind::Artifact | ObsKind::TerminalStart | ObsKind::Surface
                    if observation.actor == Actor::Human =>
                {
                    human.push(observation.span());
                }
                ObsKind::RunStart => {
                    let duration = observation
                        .duration_ms
                        .map(|ms| at + i64::try_from(ms).unwrap_or(i64::MAX));
                    runs.insert(
                        run_key,
                        Pending {
                            start_ms: at,
                            end_ms: duration,
                        },
                    );
                }
                ObsKind::RunEnd => {
                    if let Some(mut run) = runs.remove(&run_key) {
                        agent.push(run.closed(at));
                    } else {
                        // An end with no start: the run was already going. Count the instant only.
                        agent.push((at, at));
                    }
                }
                ObsKind::ToolStart => {
                    tools.insert(
                        op_key,
                        Pending {
                            start_ms: at,
                            end_ms: None,
                        },
                    );
                }
                ObsKind::ToolEnd => {
                    if let Some(mut tool) = tools.remove(&op_key) {
                        agent.push(tool.closed(at));
                    }
                }
                ObsKind::WaitStart => {
                    waits.insert(
                        run_key,
                        Pending {
                            start_ms: at,
                            end_ms: None,
                        },
                    );
                }
                ObsKind::WaitEnd => {
                    if let Some(mut wait) = waits.remove(&run_key) {
                        waiting.push(wait.closed(at));
                    }
                }
                ObsKind::Presence | ObsKind::Focus => {
                    if observation.boundary.signals_absence() {
                        away_from.get_or_insert(at);
                    } else if reaches_attention(observation.boundary)
                        && let Some(start) = away_from.take()
                    {
                        away.push((start, at.max(start)));
                    }
                }
                _ => {}
            }
        }
        // Anything still open ran to the edge of what this pass knows. That edge is the horizon, not
        // a measured stop, so the trailing segment stays marked open by the caller.
        for pending in runs
            .values_mut()
            .chain(tools.values_mut())
            .chain(waits.values_mut())
        {
            let (start, end) = pending.closed(horizon);
            if end > start {
                agent.push((start, end));
            }
        }
        if let Some(start) = away_from {
            away.push((start, horizon.max(start)));
        }
        let opened = [&human, &agent, &waiting, &away]
            .into_iter()
            .flatten()
            .copied()
            .collect();
        Intervals {
            opened: Timeline::new(opened),
            link_targets: Timeline::new(link_targets),
            human: Timeline::new(human),
            agent: Timeline::new(agent),
            waiting: Timeline::new(waiting),
            away: Timeline::new(away),
        }
    }

    /// How far an interval that begins inside `from..=to` runs. Never nearer than `to`.
    fn reaches(&self, from: i64, to: i64) -> i64 {
        let list = &self.opened.list;
        list[list.partition_point(|(start, _)| *start < from)..]
            .iter()
            .take_while(|(start, _)| *start <= to)
            .map(|(_, end)| *end)
            .max()
            .unwrap_or(to)
            .max(to)
    }
}

/// Transitions that put a person back at the machine.
fn reaches_attention(boundary: Boundary) -> bool {
    matches!(
        boundary,
        Boundary::Unlock
            | Boundary::Resume
            | Boundary::Unpause
            | Boundary::Active
            | Boundary::FocusGained
    )
}

/// Sort and fuse an interval list so no two pieces overlap.
fn merge(intervals: &[(i64, i64)]) -> Vec<(i64, i64)> {
    let mut sorted = intervals.to_vec();
    sorted.sort_unstable();
    let mut out: Vec<(i64, i64)> = Vec::with_capacity(sorted.len());
    for (start, end) in sorted {
        match out.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => out.push((start, end)),
        }
    }
    out
}

/// `a` with every part of `b` removed. Both inputs must already be merged and sorted.
fn minus(a: &[(i64, i64)], b: &[(i64, i64)]) -> Vec<(i64, i64)> {
    let mut out: Vec<(i64, i64)> = Vec::new();
    for &(start, end) in a {
        let mut from = start;
        for &(cut_start, cut_end) in b {
            if cut_end <= from || cut_start >= end {
                continue;
            }
            if cut_start > from {
                out.push((from, cut_start));
            }
            from = cut_end;
            if from >= end {
                break;
            }
        }
        if from < end {
            out.push((from, end));
        }
    }
    out
}

/// The overlap of two merged interval lists.
fn intersect(a: &[(i64, i64)], b: &[(i64, i64)]) -> Vec<(i64, i64)> {
    let mut out: Vec<(i64, i64)> = Vec::new();
    for &(start, end) in a {
        for &(other_start, other_end) in b {
            if other_end <= start {
                continue;
            }
            if other_start >= end {
                break;
            }
            let piece = (start.max(other_start), end.min(other_end));
            if piece.1 > piece.0 {
                out.push(piece);
            }
        }
    }
    merge(&out)
}

fn total(intervals: &[(i64, i64)]) -> u64 {
    intervals
        .iter()
        .map(|(start, end)| end.saturating_sub(*start).max(0) as u64)
        .sum()
}

#[cfg(test)]
mod tests {
    use super::Timeline;

    #[test]
    fn a_long_interval_is_still_found_behind_many_later_ones() {
        let mut list: Vec<(i64, i64)> = (1..100).map(|i| (i * 10, i * 10 + 1)).collect();
        list.push((0, 5_000));
        let timeline = Timeline::new(list);
        assert!(timeline.near(2_000, 2_001).contains(&(0, 5_000)));
    }
}
