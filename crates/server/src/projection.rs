// SPDX-License-Identifier: AGPL-3.0-only
//! Turns one feature segment into the inference crate's input (PRD v4 6.2, 6.3, M27).
//!
//! Every number here has one actor, one unit and one source, listed beside the feature in
//! [`tandem_inference::segment::Feature`]. Two rules hold throughout. A person's count never includes what an
//! agent or an unknown actor did. A question the records cannot answer is `Missing`, never zero, and silence is
//! never read as absence: only a lock, suspend, pause or idle report says a person was away.

use std::collections::{BTreeSet, HashMap};
use tandem_events::feature::{FeatureRecord, Intent, SimilarityBucket};
use tandem_events::payload::Activity;
use tandem_events::{Actor, Event, Payload};
use tandem_features::{Boundary, Graph, ObsKind, Observation, Segment, Trace, human_initiated};
use tandem_inference::segment::{FeatureValue, MAX_SEGMENT_MS, MissingReason, SourceCoverage};
use tandem_inference::{Coverage, Feature, HardGates, SegmentInput, SourceKind};
use uuid::Uuid;

/// What one pass knows beyond a single segment, indexed once so a long history is not rescanned per segment.
pub struct Projection<'a> {
    observations: HashMap<Uuid, &'a Observation>,
    records: HashMap<Uuid, &'a FeatureRecord>,
    /// Event id to the objective that holds it.
    objective_of: HashMap<Uuid, usize>,
    objectives: Vec<Objective>,
    /// Merged, sorted intervals in which a sensor said the person was away.
    away: Vec<(i64, i64)>,
    /// Merged, sorted window focus per project. Empty when no source reports focus.
    focus: HashMap<Uuid, Vec<(i64, i64)>>,
    focus_reported: bool,
}

/// What the evidence graph says about one reconstructed objective.
#[derive(Clone, Copy, Default)]
struct Objective {
    /// A harness or provider named a task for it. Soft links alone are not a task.
    task: bool,
    /// A person checked, previewed, decided on or commented on it.
    evaluated: bool,
    human_actions: u32,
}

impl<'a> Projection<'a> {
    pub fn new(events: &'a [Event], trace: &'a Trace, graph: &Graph, cutoff: i64) -> Self {
        let observations: HashMap<Uuid, &Observation> =
            trace.observations.iter().map(|o| (o.event_id, o)).collect();
        let records: HashMap<Uuid, &FeatureRecord> = events
            .iter()
            .filter_map(|event| match &event.payload {
                Payload::FeatureRecord(record) => Some((event.envelope.event_id, record)),
                _ => None,
            })
            .collect();
        let mut objective_of = HashMap::new();
        let objectives = graph
            .objectives
            .iter()
            .enumerate()
            .map(|(index, objective)| {
                let mut summary = Objective {
                    task: !objective.tasks.is_empty(),
                    ..Objective::default()
                };
                for id in &objective.events {
                    objective_of.insert(*id, index);
                    let Some(o) = observations.get(id) else {
                        continue;
                    };
                    if o.occurred_at_ms > cutoff || o.actor != Actor::Human {
                        continue;
                    }
                    if human_initiated(o.kind, o.actor) {
                        summary.human_actions += 1;
                    }
                    summary.evaluated |= matches!(
                        o.kind,
                        ObsKind::Check | ObsKind::Surface | ObsKind::Intervention
                    ) || records.get(id).is_some_and(|r| {
                        r.features.references_feedback || !r.features.evaluation.is_empty()
                    });
                }
                summary
            })
            .collect();
        let (away, focus, focus_reported) = intervals(trace, cutoff);
        Projection {
            observations,
            records,
            objective_of,
            objectives,
            away,
            focus,
            focus_reported,
        }
    }

    /// `None` is a reason the pass records, never a guess it makes: the segment must name exactly one project
    /// and fit one estimate.
    pub fn input(&self, segment: &Segment, cutoff: i64) -> Option<SegmentInput> {
        let [project] = segment.projects.as_slice() else {
            return None;
        };
        let (start, end) = (segment.start_ms, segment.end_ms.min(cutoff));
        if end <= start || end - start > MAX_SEGMENT_MS {
            return None;
        }
        let span = end - start;
        let features = &segment.span;
        let members: Vec<&Observation> = segment
            .events
            .iter()
            .filter_map(|id| self.observations.get(id).copied())
            .collect();
        let by = |kind: ObsKind, actor: Actor| {
            members
                .iter()
                .filter(|o| o.kind == kind && o.actor == actor)
                .count() as f64
        };

        // Sorted starts and the union of what the person did, for the two gap features.
        let mut acts: Vec<(i64, i64)> = members
            .iter()
            .filter(|o| human_initiated(o.kind, o.actor))
            .map(|o| o.span())
            .collect();
        acts.sort_unstable();
        let edits = members
            .iter()
            .filter(|o| {
                o.kind == ObsKind::HumanSpan
                    && o.actor == Actor::Human
                    && matches!(o.activity, Some(Activity::Edit | Activity::Compose))
            })
            .count() as f64;
        let human_ms = features.human_ms + features.shared_ms;
        let agent_ms = features.agent_ms + features.shared_ms;
        let away = overlap(&self.away, start, end);

        let sources: Vec<SourceKind> = features
            .coverage
            .iter()
            .filter_map(|c| source_kind(c.source.as_str()))
            .collect();
        let coverage = Coverage::from_milliseconds(
            i64::try_from(features.active_ms).unwrap_or(i64::MAX),
            span,
            SourceCoverage::from_kinds(sources),
            u16::try_from(features.gaps.len()).unwrap_or(u16::MAX),
        );
        let gates = HardGates {
            // Only a sensor's own report, and only when the person did nothing here. The lock and suspend
            // intervals are also global gates on allocation.
            known_absent: away > 0 && acts.is_empty() && human_ms == 0,
            remote_activity_linked: false,
            // The allocator resolves two projects claiming one instant, and reports it when it cannot. Zeroing
            // both here would hide the conflict instead of showing it.
            other_project_active: false,
            unobserved_gap: features.gaps.contains(&tandem_features::Gap::Tail),
        };
        let mut input = SegmentInput::new(start, end, *project)
            .with_coverage(coverage)
            .with_gates(gates);

        // What the person did.
        set(&mut input, Feature::HumanEditCount, edits);
        set(
            &mut input,
            Feature::HumanPromptCount,
            by(ObsKind::Prompt, Actor::Human),
        );
        set(
            &mut input,
            Feature::HumanTestCount,
            by(ObsKind::Check, Actor::Human),
        );
        set(
            &mut input,
            Feature::AgentCheckCount,
            by(ObsKind::Check, Actor::Agent),
        );
        set(
            &mut input,
            Feature::UnknownCheckCount,
            by(ObsKind::Check, Actor::Unknown),
        );
        set_ms(&mut input, Feature::HumanActiveMs, human_ms, span);
        set_ms(
            &mut input,
            Feature::SharedActiveMs,
            features.shared_ms,
            span,
        );
        if self.focus_reported {
            let focused = self
                .focus
                .get(project)
                .map_or(0, |list| overlap(list, start, end));
            set_ms(&mut input, Feature::FocusProjectMs, focused, span);
        } else {
            missing(
                &mut input,
                Feature::FocusProjectMs,
                MissingReason::NotInstrumented,
            );
        }
        match median_gap(&acts) {
            Some(gap) => set_ms(&mut input, Feature::InteractionGapMs, gap, span),
            None => missing(
                &mut input,
                Feature::InteractionGapMs,
                MissingReason::OutOfWindow,
            ),
        }
        set_ms(
            &mut input,
            Feature::QuietGapMs,
            longest_quiet(&acts, start, end),
            span,
        );

        // What the agent did.
        set(
            &mut input,
            Feature::AgentRunActive,
            if agent_ms > 0 { 1.0 } else { 0.0 },
        );
        let operations: BTreeSet<&str> = members
            .iter()
            .filter(|o| o.kind == ObsKind::ToolStart)
            .filter_map(|o| o.operation_id.as_ref().map(|id| id.as_str()))
            .collect();
        set(
            &mut input,
            Feature::AgentRunOpCount,
            operations.len() as f64,
        );
        let mut writing: Vec<(i64, i64)> = members
            .iter()
            .filter(|o| {
                o.kind == ObsKind::Artifact && o.actor == Actor::Agent && o.duration_ms.is_some()
            })
            .map(|o| o.span())
            .collect();
        if writing.is_empty() {
            missing(
                &mut input,
                Feature::AgentFileChangeMs,
                MissingReason::NotInstrumented,
            );
        } else {
            merge(&mut writing);
            set_ms(
                &mut input,
                Feature::AgentFileChangeMs,
                overlap(&writing, start, end),
                span,
            );
        }

        // The objective the graph put this segment in.
        let linked: BTreeSet<usize> = segment
            .events
            .iter()
            .filter_map(|id| self.objective_of.get(id).copied())
            .filter(|&i| self.objectives[i].task)
            .collect();
        set(
            &mut input,
            Feature::TaskLinked,
            if linked.is_empty() { 0.0 } else { 1.0 },
        );
        if linked.is_empty() {
            for feature in [Feature::TaskEvaluated, Feature::TaskHumanActionCount] {
                missing(&mut input, feature, MissingReason::OutOfWindow);
            }
        } else {
            let evaluated = linked.iter().any(|&i| self.objectives[i].evaluated);
            set(
                &mut input,
                Feature::TaskEvaluated,
                f64::from(u8::from(evaluated)),
            );
            let actions: u32 = linked
                .iter()
                .map(|&i| self.objectives[i].human_actions)
                .sum();
            set(
                &mut input,
                Feature::TaskHumanActionCount,
                f64::from(actions),
            );
        }

        self.semantic(&mut input, segment);

        set(
            &mut input,
            Feature::ReportingSourceCount,
            features.coverage.len() as f64,
        );
        // The recorder reports no separate preview, repeated-operation or pending-evaluation measure yet.
        for feature in [
            Feature::HumanTerminalCount,
            Feature::HumanPreviewCount,
            Feature::AgentRunRepeatedOpCount,
            Feature::TaskPendingMs,
        ] {
            missing(&mut input, feature, MissingReason::NotInstrumented);
        }
        let windows = [
            Feature::ContextEditCount30s,
            Feature::ContextEditCount2m,
            Feature::ContextEditCount10m,
        ];
        for (index, feature) in windows.into_iter().enumerate() {
            match segment.windows.get(index) {
                Some(window) => set(&mut input, feature, f64::from(window.human_input)),
                None => missing(&mut input, feature, MissingReason::OutOfWindow),
            }
        }
        match segment.windows.last() {
            Some(window) => set(
                &mut input,
                Feature::ContextAgentActiveMs,
                (window.agent_ms + window.shared_ms) as f64,
            ),
            None => missing(
                &mut input,
                Feature::ContextAgentActiveMs,
                MissingReason::OutOfWindow,
            ),
        }
        Some(input)
    }

    /// Labels the device extracted from this segment's prompts and changes. Without a record every one is
    /// missing: extraction is optional, and its absence says nothing about the work.
    fn semantic(&self, input: &mut SegmentInput, segment: &Segment) {
        let records: Vec<(&FeatureRecord, Actor)> = segment
            .events
            .iter()
            .filter_map(|id| {
                let actor = self.observations.get(id)?.actor;
                Some((*self.records.get(id)?, actor))
            })
            .collect();
        set(
            input,
            Feature::SemanticAvailable,
            if records.is_empty() { 0.0 } else { 1.0 },
        );
        // What a person asked for or said. A record an agent's change produced says nothing about that.
        let said: Vec<&FeatureRecord> = records
            .iter()
            .filter(|(_, actor)| *actor == Actor::Human)
            .map(|(record, _)| *record)
            .collect();
        let flags: [(Feature, fn(&FeatureRecord) -> bool); 6] = [
            (Feature::SemanticReferencesFeedback, |r| {
                r.features.references_feedback
            }),
            (Feature::SemanticHypothesis, |r| r.features.has_hypothesis),
            (Feature::SemanticReasoning, |r| r.features.has_reasoning),
            (Feature::SemanticDesignIntent, |r| {
                r.features.intent.iter().any(|i| {
                    matches!(
                        i,
                        Intent::Plan | Intent::Compare | Intent::Learn | Intent::Explain
                    )
                })
            }),
            (Feature::SemanticDebugIntent, |r| {
                r.features
                    .intent
                    .iter()
                    .any(|i| matches!(i, Intent::Debug | Intent::Test | Intent::Revise))
            }),
            (Feature::SemanticRepeatedRequest, |r| {
                r.features.similarity_bucket == SimilarityBucket::Repeat
            }),
        ];
        for (feature, holds) in flags {
            if said.is_empty() {
                missing(input, feature, MissingReason::NotInstrumented);
            } else {
                set(
                    input,
                    feature,
                    f64::from(u8::from(said.iter().any(|r| holds(r)))),
                );
            }
        }
        if said.is_empty() {
            missing(
                input,
                Feature::SemanticConstraintCount,
                MissingReason::NotInstrumented,
            );
        } else {
            let count: u32 = said
                .iter()
                .map(|r| u32::from(r.features.constraint_count))
                .sum();
            set(input, Feature::SemanticConstraintCount, f64::from(count));
        }
        if records.is_empty() {
            missing(
                input,
                Feature::SemanticStructuralCount,
                MissingReason::NotInstrumented,
            );
        } else {
            let kinds: BTreeSet<_> = records
                .iter()
                .flat_map(|(r, _)| r.features.structural.iter().copied())
                .collect();
            set(input, Feature::SemanticStructuralCount, kinds.len() as f64);
        }
    }
}

type Intervals = (Vec<(i64, i64)>, HashMap<Uuid, Vec<(i64, i64)>>, bool);

/// Away and focus intervals for the whole trace. An interval still open at the cutoff ends there.
fn intervals(trace: &Trace, cutoff: i64) -> Intervals {
    let mut away = Vec::new();
    let mut focus: HashMap<Uuid, Vec<(i64, i64)>> = HashMap::new();
    let mut left: Option<i64> = None;
    let mut focused: Option<(Uuid, i64)> = None;
    let mut focus_reported = false;
    for o in trace
        .observations
        .iter()
        .take_while(|o| o.occurred_at_ms < cutoff)
    {
        let at = o.occurred_at_ms;
        match (o.kind, o.boundary) {
            (
                ObsKind::Presence,
                Boundary::Lock | Boundary::Suspend | Boundary::Pause | Boundary::Idle,
            ) => {
                left.get_or_insert(at);
            }
            (
                ObsKind::Presence,
                Boundary::Unlock | Boundary::Resume | Boundary::Unpause | Boundary::Active,
            ) => {
                if let Some(from) = left.take() {
                    away.push((from, at));
                }
            }
            (ObsKind::Focus, boundary) => {
                focus_reported = true;
                if let Some((project, from)) = focused.take() {
                    focus.entry(project).or_default().push((from, at));
                }
                if boundary == Boundary::FocusGained {
                    focused = o.project_id.map(|project| (project, at));
                }
            }
            _ => {}
        }
    }
    if let Some(from) = left {
        away.push((from, cutoff));
    }
    if let Some((project, from)) = focused {
        focus.entry(project).or_default().push((from, cutoff));
    }
    merge(&mut away);
    focus.values_mut().for_each(merge);
    (away, focus, focus_reported)
}

/// Sorts and fuses, so no two pieces overlap.
fn merge(list: &mut Vec<(i64, i64)>) {
    list.sort_unstable();
    let mut out: Vec<(i64, i64)> = Vec::with_capacity(list.len());
    for &(start, end) in list.iter() {
        match out.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => out.push((start, end)),
        }
    }
    *list = out;
}

/// Milliseconds of `from..to` inside a merged list.
fn overlap(list: &[(i64, i64)], from: i64, to: i64) -> u64 {
    list[list.partition_point(|(_, end)| *end <= from)..]
        .iter()
        .take_while(|(start, _)| *start < to)
        .map(|(start, end)| (end.min(&to) - start.max(&from)).max(0) as u64)
        .sum()
}

/// Median time between the starts of two of the person's acts, or `None` with fewer than two.
fn median_gap(acts: &[(i64, i64)]) -> Option<u64> {
    let mut gaps: Vec<i64> = acts.windows(2).map(|pair| pair[1].0 - pair[0].0).collect();
    gaps.sort_unstable();
    gaps.get(gaps.len() / 2).map(|gap| (*gap).max(0) as u64)
}

/// The longest stretch of `from..to` in which the person did nothing observable. `acts` is sorted by start.
fn longest_quiet(acts: &[(i64, i64)], from: i64, to: i64) -> u64 {
    let (mut quiet_from, mut longest) = (from, 0);
    for &(start, end) in acts {
        longest = longest.max(start.min(to) - quiet_from);
        quiet_from = quiet_from.max(end);
    }
    longest.max(to - quiet_from).max(0) as u64
}

/// A count, clamped into the feature's own bounds so one out-of-range number cannot reject the whole segment.
fn set(input: &mut SegmentInput, feature: Feature, value: f64) {
    let (low, high) = feature.bounds();
    let value = if value.is_finite() {
        value.clamp(low, high)
    } else {
        low
    };
    input.features.set(feature, FeatureValue::Observed(value));
}

/// A duration inside this segment: clamped to the segment's own length as well as the feature's bounds.
fn set_ms(input: &mut SegmentInput, feature: Feature, value: u64, span: i64) {
    let ms = i64::try_from(value).unwrap_or(i64::MAX).clamp(0, span);
    set(input, feature, ms as f64);
}

fn missing(input: &mut SegmentInput, feature: Feature, reason: MissingReason) {
    input.features.set(feature, FeatureValue::Missing(reason));
}

/// Which inference source kind a recorder slug reports. An unknown slug reports no kind: its seconds still count
/// toward coverage, but it cannot corroborate a source group.
fn source_kind(source: &str) -> Option<SourceKind> {
    Some(match source {
        "vscode" | "cursor" | "windsurf" | "zed" | "idea" | "jetbrains" | "vim" | "neovim"
        | "sublime" | "emacs" | "helix" => SourceKind::Editor,
        "terminal" | "shell" | "tmux" | "zsh" | "fish" => SourceKind::Terminal,
        "browser" | "chrome" | "firefox" | "safari" | "edge" => SourceKind::Browser,
        "claude" | "codex" | "opencode" | "copilot" | "gemini" | "kilo" | "aider" => {
            SourceKind::AgentNative
        }
        "harness" => SourceKind::Harness,
        "focus" | "window" => SourceKind::WindowFocus,
        "recorder" | "wakatime" | "daemon" | "cli" => SourceKind::Device,
        "remote" | "ssh" => SourceKind::RemoteSession,
        _ => return None,
    })
}
