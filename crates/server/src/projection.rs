// SPDX-License-Identifier: AGPL-3.0-only
//! Turns one feature segment into the inference crate's input (PRD v4 6.2, 6.3, M27).
//!
//! Every number here has one actor, one unit and one source, listed beside the feature in
//! [`tandem_inference::segment::Feature`]. Two rules hold throughout. A person's count never includes what an
//! agent or an unknown actor did. A question the records cannot answer is `Missing`, never zero, and silence is
//! never read as absence: only a lock, suspend or pause report says a person was away, a report speaks for its own
//! device, and an idle keyboard is not an empty chair.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use tandem_engine::{Run, Span, union};
use tandem_events::feature::{FeatureRecord, Intent, MissingField, SimilarityBucket};
use tandem_events::payload::Activity;
use tandem_events::{Actor, Event, Opaque, Payload};
use tandem_features::{Boundary, Graph, ObsKind, Observation, Segment, Trace, human_initiated};
use tandem_inference::segment::{FeatureValue, MAX_SEGMENT_MS, MissingReason, SourceCoverage};
use tandem_inference::{Coverage, Feature, HardGates, SegmentInput, SourceKind};
use uuid::Uuid;

/// A person's time needs the person. A model may read this far before and after something they did, as composing
/// and reading leave no events, and no further: beyond it an agent's activity is the agent's, or unknown.
pub(crate) const HUMAN_REACH_MS: i64 = 10 * 60_000;
/// A quiet stretch is put to the model in pieces this long, so how likely it was theirs can change across it.
const QUIET_PIECE_MS: i64 = 2 * 60_000;
/// A person's assessment counts for work it follows by at most this long. Later review of an older result is a
/// research question (the plan's linking horizon), not something to assume.
const EVALUATION_HORIZON_MS: i64 = 24 * 60 * 60 * 1000;

/// What one pass knows beyond a single segment, indexed once so a long history is not rescanned per segment.
pub struct Projection<'a> {
    observations: HashMap<Uuid, &'a Observation>,
    records: HashMap<Uuid, &'a FeatureRecord>,
    /// Event id to the objective that holds it.
    objective_of: HashMap<Uuid, usize>,
    objectives: Vec<Objective>,
    /// What the person did on each native task, from events that name it themselves.
    tasks: HashMap<(Uuid, Opaque), Objective>,
    /// Merged intervals in which a device said its user left and no other device said they were there.
    away: Vec<(i64, i64)>,
    /// Merged, sorted window focus per project. Empty when no source reports focus.
    focus: HashMap<Uuid, Vec<(i64, i64)>>,
    focus_reported: bool,
    /// Merged intervals an agent was observed executing, per project. Empty unless the pass asked for them.
    executing: HashMap<Uuid, Vec<(i64, i64)>>,
    /// The same, per task: one task's direction and evaluation never carry another task's runtime.
    by_task: Execution,
    /// The person's acts in order of start.
    acts: Vec<Act>,
    /// For each of `acts`, which act up to and including it ends last.
    latest: Vec<usize>,
    /// Where the person's acts reach, merged.
    reach: Vec<(i64, i64)>,
}

#[derive(Clone, Copy)]
struct Act {
    start: i64,
    end: i64,
    project: Option<Uuid>,
}

/// When each task's agent was observed executing on a project.
pub(crate) type Execution = HashMap<(Uuid, String), Vec<(i64, i64)>>;

/// What the evidence graph says about one reconstructed objective.
#[derive(Default)]
struct Objective {
    project: Option<Uuid>,
    /// The native task ids a harness or provider named. Soft links alone are not a task.
    tasks: Vec<Opaque>,
    /// When the person directed it, sorted.
    directed: Vec<i64>,
    /// When the person assessed something in it, sorted.
    assessed: Vec<i64>,
}

impl<'a> Projection<'a> {
    pub fn new(
        events: &'a [Event],
        trace: &'a Trace,
        graph: &Graph,
        cutoff: i64,
        runs: &[Run],
    ) -> Self {
        let observations: HashMap<Uuid, &Observation> =
            trace.observations.iter().map(|o| (o.event_id, o)).collect();
        // A record is admitted only with the observation that carried it, for the project it was sent under.
        let records: HashMap<Uuid, &FeatureRecord> = events
            .iter()
            .filter_map(|event| match &event.payload {
                Payload::FeatureRecord(record)
                    if observations.contains_key(&event.envelope.event_id)
                        && event.envelope.project_id == Some(record.project_id) =>
                {
                    Some((event.envelope.event_id, record))
                }
                _ => None,
            })
            .collect();
        // The files an agent changed, so a person changing one of them again is looking at its work.
        let agent_files: BTreeSet<_> = trace
            .observations
            .iter()
            .filter(|o| o.kind == ObsKind::Artifact && o.actor == Actor::Agent)
            .filter_map(|o| Some((o.project_id?, o.resource.as_ref()?)))
            .collect();
        // A person's act directs work. Some acts also look at its result.
        let note = |summary: &mut Objective, o: &Observation| {
            if o.actor != Actor::Human {
                return;
            }
            if human_initiated(o.kind, o.actor) {
                summary.directed.push(o.occurred_at_ms);
            }
            // Being back at the keyboard is not looking at the result: an edit counts when it names the task or
            // touches a file an agent changed.
            let assessed = matches!(
                o.kind,
                ObsKind::Check | ObsKind::Surface | ObsKind::Intervention | ObsKind::GitRef
            ) || (o.kind == ObsKind::HumanSpan && o.root_task_id.is_some())
                || (o.kind == ObsKind::Artifact
                    && o.project_id
                        .zip(o.resource.as_ref())
                        .is_some_and(|key| agent_files.contains(&key)))
                || records.get(&o.event_id).is_some_and(|r| {
                    r.features.references_feedback || !r.features.evaluation.is_empty()
                });
            if assessed {
                summary.assessed.push(o.occurred_at_ms);
            }
        };
        let mut objective_of = HashMap::new();
        let mut objectives: Vec<Objective> = graph
            .objectives
            .iter()
            .enumerate()
            .map(|(index, objective)| {
                let mut summary = Objective {
                    project: objective.project_id,
                    tasks: objective.tasks.clone(),
                    ..Objective::default()
                };
                for id in &objective.events {
                    objective_of.insert(*id, index);
                    // An event that names its own task is indexed under it, so a soft link cannot lend one
                    // task's review to another.
                    if let Some(o) = observations.get(id).filter(|o| o.root_task_id.is_none()) {
                        note(&mut summary, o);
                    }
                }
                summary
            })
            .collect();
        let mut tasks: HashMap<(Uuid, Opaque), Objective> = HashMap::new();
        for o in &trace.observations {
            if let (Some(project), Some(task)) = (o.project_id, &o.root_task_id) {
                note(tasks.entry((project, task.clone())).or_default(), o);
            }
        }
        for summary in objectives.iter_mut().chain(tasks.values_mut()) {
            summary.directed.sort_unstable();
            summary.assessed.sort_unstable();
        }
        let presence = intervals(trace, cutoff);
        let mut executing: HashMap<Uuid, Vec<(i64, i64)>> = HashMap::new();
        let mut by_task: Execution = HashMap::new();
        for run in runs {
            // A pause is the person saying not to collect, so nothing that device ran during it counts. Neither
            // does time spent repeating an operation with nothing changed.
            let excluded: Vec<Span> = run
                .repeated
                .iter()
                .copied()
                .chain(
                    presence
                        .paused
                        .get(&run.device)
                        .into_iter()
                        .flatten()
                        .map(|&(from, to)| Span::new(from, to)),
                )
                .collect();
            let active: Vec<(i64, i64)> = run.active.iter().map(|s| (s.start, s.end)).collect();
            let excluded: Vec<(i64, i64)> =
                union(excluded).iter().map(|s| (s.start, s.end)).collect();
            let ran = minus(&active, &excluded);
            by_task
                .entry((run.project, run.task.clone()))
                .or_default()
                .extend(ran.iter().copied());
            executing.entry(run.project).or_default().extend(ran);
        }
        executing.values_mut().for_each(merge);
        by_task.values_mut().for_each(merge);
        // The trace is in time order, so these are too.
        let acts: Vec<Act> = trace
            .observations
            .iter()
            .filter(|o| o.occurred_at_ms < cutoff && human_initiated(o.kind, o.actor))
            .map(|o| {
                let (start, end) = o.span();
                Act {
                    start,
                    end: end.min(cutoff),
                    project: o.project_id,
                }
            })
            .collect();
        let mut last = 0;
        let latest = (0..acts.len())
            .map(|index| {
                if acts[index].end >= acts[last].end {
                    last = index;
                }
                last
            })
            .collect();
        Projection {
            observations,
            records,
            objective_of,
            objectives,
            tasks,
            away: presence.away,
            focus: presence.focus,
            focus_reported: presence.focus_reported,
            executing,
            by_task,
            acts,
            latest,
            reach: reach(trace, HUMAN_REACH_MS),
        }
    }

    /// `None` is a reason the pass records, never a guess it makes: the segment must name exactly one project
    /// and fit one estimate. `next` is where the following segment starts.
    pub fn input(&self, segment: &Segment, next: i64, cutoff: i64) -> Option<SegmentInput> {
        let [project] = segment.projects.as_slice() else {
            return None;
        };
        let (start, mut end) = (segment.start_ms, segment.end_ms.min(cutoff));
        // Segments are cut around events, and a quiet agent sends few. When the pass reconstructed execution, a
        // segment reaches on for as long as that execution continues, up to the next segment.
        if let Some(list) = self.executing.get(project) {
            if let Some(&(from, to)) = list.get(list.partition_point(|&(_, to)| to <= end)) {
                if from <= end {
                    end = to
                        .min(next)
                        .min(cutoff)
                        .min(start.saturating_add(MAX_SEGMENT_MS))
                        .max(end);
                }
            }
        }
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
        let executing = self
            .executing
            .get(project)
            .map_or(0, |list| overlap(list, start, end));
        // An agent observed executing is observation too.
        let coverage = Coverage::from_milliseconds(
            i64::try_from(features.active_ms.max(executing)).unwrap_or(i64::MAX),
            span,
            SourceCoverage::from_kinds(sources),
            u16::try_from(features.gaps.len()).unwrap_or(u16::MAX),
        );
        let gates = HardGates {
            // Only a sensor's own report, and only when the person did nothing here. It takes human time; what an
            // agent did is judged on its own evidence.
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
            if agent_ms > 0 || executing > 0 {
                1.0
            } else {
                0.0
            },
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

        // The task this segment belongs to: the one its own events name, else the only one its objective has.
        // Two candidates are left unresolved rather than settled by whichever would credit more.
        let linked: BTreeSet<usize> = segment
            .events
            .iter()
            .filter_map(|id| self.objective_of.get(id).copied())
            .filter(|&i| {
                self.objectives[i].project == Some(*project) && !self.objectives[i].tasks.is_empty()
            })
            .collect();
        let named: BTreeSet<&Opaque> = members
            .iter()
            .filter_map(|o| o.root_task_id.as_ref())
            .collect();
        let possible: BTreeSet<&Opaque> = if named.is_empty() {
            linked
                .iter()
                .flat_map(|&i| &self.objectives[i].tasks)
                .collect()
        } else {
            named
        };
        input.task_link = match possible.len() {
            1 => possible.into_iter().next().cloned(),
            _ => None,
        };
        let has_link = f64::from(u8::from(input.task_link.is_some()));
        set(&mut input, Feature::TaskLinked, has_link);
        if input.task_link.is_none() {
            for feature in [Feature::TaskEvaluated, Feature::TaskHumanActionCount] {
                missing(&mut input, feature, MissingReason::OutOfWindow);
            }
        } else {
            // Direction is what the person had done by the end of this segment. Assessment is what they did
            // after it: a check made before the work cannot be a check of it.
            let own: Vec<&Objective> = linked
                .iter()
                .map(|&i| &self.objectives[i])
                .chain(
                    input
                        .task_link
                        .as_ref()
                        .and_then(|t| self.tasks.get(&(*project, t.clone()))),
                )
                .collect();
            let directed: usize = own
                .iter()
                .map(|o| o.directed.partition_point(|&at| at < end))
                .sum();
            let assessed = own.iter().any(|o| {
                o.assessed
                    .get(o.assessed.partition_point(|&at| at < end))
                    .is_some_and(|&at| at <= end.saturating_add(EVALUATION_HORIZON_MS))
            });
            set(
                &mut input,
                Feature::TaskEvaluated,
                f64::from(u8::from(assessed)),
            );
            set(&mut input, Feature::TaskHumanActionCount, directed as f64);
        }
        // Delegated credit rests on the linked task's own execution, not on whatever else ran in the project.
        let own = input.task_link.as_ref().map_or(0, |task| {
            self.by_task
                .get(&(*project, task.as_str().to_owned()))
                .map_or(0, |list| overlap(list, start, end))
        });
        // Reading and thinking between two acts are not capped by how long the acts themselves took.
        input = input
            .with_execution_ms(own as i64)
            .with_admissible_ms(overlap(&self.reach, start, end) as i64);

        self.semantic(&mut input, segment);
        self.around(&mut input, *project, start, end, cutoff);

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

    /// Hands over the per-task execution once the inputs are built.
    pub(crate) fn into_execution(self) -> Execution {
        self.by_task
    }

    /// The stretches near the person's acts that no segment covers, cut into pieces. Nothing was recorded in them,
    /// so what a piece says is how far off the person's acts are, and what surrounded the segment before it.
    pub fn quiet(
        &self,
        segments: &[Segment],
        inputs: &[Option<SegmentInput>],
        cutoff: i64,
    ) -> Vec<SegmentInput> {
        let Some(first) = segments.first() else {
            return Vec::new();
        };
        let mut covered: Vec<(i64, i64)> = segments
            .iter()
            .zip(inputs)
            .map(|(segment, input)| {
                let end = input.as_ref().map_or(segment.end_ms, |i| i.end_ms);
                (segment.start_ms, end)
            })
            .collect();
        merge(&mut covered);
        let near: Vec<(i64, i64)> = self
            .reach
            .iter()
            .map(|&(from, to)| (from.max(first.start_ms), to.min(cutoff)))
            .filter(|(from, to)| from < to)
            .collect();
        let mut out = Vec::new();
        for (from, to) in minus(&near, &covered) {
            // The project the person was last seen on.
            let before = segments.partition_point(|s| s.start_ms <= from);
            let Some((segment, context)) =
                before.checked_sub(1).map(|i| (&segments[i], &inputs[i]))
            else {
                continue;
            };
            let [project] = segment.projects.as_slice() else {
                continue;
            };
            let mut at = from;
            while at < to {
                let end = at.saturating_add(QUIET_PIECE_MS).min(to);
                out.push(self.piece(*project, context.as_ref(), at, end, cutoff));
                at = end;
            }
        }
        out
    }

    fn piece(
        &self,
        project: Uuid,
        context: Option<&SegmentInput>,
        start: i64,
        end: i64,
        cutoff: i64,
    ) -> SegmentInput {
        let span = end - start;
        // Nothing was observed here. A piece lies within the person's reach, so it may be estimated.
        let mut input = SegmentInput::new(start, end, project)
            .with_admissible_ms(span)
            .with_gates(HardGates {
                known_absent: overlap(&self.away, start, end) > 0,
                ..HardGates::none()
            });
        for feature in [
            Feature::HumanEditCount,
            Feature::HumanPromptCount,
            Feature::HumanTestCount,
            Feature::AgentCheckCount,
            Feature::UnknownCheckCount,
            Feature::HumanActiveMs,
            Feature::SharedActiveMs,
            Feature::AgentRunActive,
            Feature::AgentRunOpCount,
            Feature::TaskLinked,
            Feature::SemanticAvailable,
            Feature::ReportingSourceCount,
        ] {
            set(&mut input, feature, 0.0);
        }
        set_ms(&mut input, Feature::QuietGapMs, span as u64, span);
        for feature in [
            Feature::ContextEditCount30s,
            Feature::ContextEditCount2m,
            Feature::ContextEditCount10m,
            Feature::ContextAgentActiveMs,
        ] {
            match context.and_then(|c| c.features.value(feature)) {
                Some(value) => set(&mut input, feature, value),
                None => missing(&mut input, feature, MissingReason::OutOfWindow),
            }
        }
        self.around(&mut input, project, start, end, cutoff);
        // Everything else is unanswerable here, and says so.
        for feature in Feature::ALL {
            if input.features.is_absent(feature) {
                missing(&mut input, feature, MissingReason::NotInstrumented);
            }
        }
        input
    }

    /// How far off the person's nearest acts are, before and after, and whether they were on this project. An act
    /// inside the segment is neither: the counts above already hold it.
    fn around(&self, input: &mut SegmentInput, project: Uuid, start: i64, end: i64, cutoff: i64) {
        let before = self.acts.partition_point(|a| a.start < start);
        let last = before.checked_sub(1).map(|i| self.acts[self.latest[i]]);
        let next = self
            .acts
            .get(self.acts.partition_point(|a| a.start < end))
            .copied();
        let since = last.map_or(MAX_SEGMENT_MS, |a| start.saturating_sub(a.end));
        let until = next.map_or(cutoff, |a| a.start).saturating_sub(end);
        set(input, Feature::SinceHumanActMs, since as f64);
        set(input, Feature::UntilHumanActMs, until as f64);
        for (feature, act) in [
            (Feature::LastActSameProject, last),
            (Feature::NextActSameProject, next),
        ] {
            match act.and_then(|a| a.project) {
                Some(on) => set(input, feature, f64::from(u8::from(on == project))),
                None => missing(input, feature, MissingReason::OutOfWindow),
            }
        }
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
        type Flag = (Feature, MissingField, fn(&FeatureRecord) -> bool);
        let flags: [Flag; 6] = [
            (
                Feature::SemanticReferencesFeedback,
                MissingField::Evaluation,
                |r| r.features.references_feedback,
            ),
            (
                Feature::SemanticHypothesis,
                MissingField::Investigation,
                |r| r.features.has_hypothesis,
            ),
            (
                Feature::SemanticReasoning,
                MissingField::Investigation,
                |r| r.features.has_reasoning,
            ),
            (Feature::SemanticDesignIntent, MissingField::Intent, |r| {
                r.features.intent.iter().any(|i| {
                    matches!(
                        i,
                        Intent::Plan | Intent::Compare | Intent::Learn | Intent::Explain
                    )
                })
            }),
            (Feature::SemanticDebugIntent, MissingField::Intent, |r| {
                r.features
                    .intent
                    .iter()
                    .any(|i| matches!(i, Intent::Debug | Intent::Test | Intent::Revise))
            }),
            (
                Feature::SemanticRepeatedRequest,
                MissingField::Similarity,
                |r| r.features.similarity_bucket == SimilarityBucket::Repeat,
            ),
        ];
        // One positive settles a flag. "No" needs every record to have been able to tell.
        for (feature, field, holds) in flags {
            let unknown = said.iter().any(|r| r.missing.contains(&field));
            if said.iter().any(|r| holds(r)) {
                set(input, feature, 1.0);
            } else if said.is_empty() || unknown {
                missing(input, feature, MissingReason::NotInstrumented);
            } else {
                set(input, feature, 0.0);
            }
        }
        let counted: Vec<&&FeatureRecord> = said
            .iter()
            .filter(|r| !r.missing.contains(&MissingField::ConstraintCount))
            .collect();
        if counted.is_empty() {
            missing(
                input,
                Feature::SemanticConstraintCount,
                MissingReason::NotInstrumented,
            );
        } else {
            let count: u32 = counted
                .iter()
                .map(|r| u32::from(r.features.constraint_count))
                .sum();
            set(input, Feature::SemanticConstraintCount, f64::from(count));
        }
        let records: Vec<_> = records
            .into_iter()
            .filter(|(r, _)| !r.missing.contains(&MissingField::StructuralChange))
            .collect();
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

/// What presence and focus reports say about the whole trace. An interval still open at the cutoff ends there.
pub struct Presence {
    /// Lock, suspend or pause on some device while no other device reported its user there.
    pub away: Vec<(i64, i64)>,
    /// Collection was paused, per device.
    paused: HashMap<Uuid, Vec<(i64, i64)>>,
    focus: HashMap<Uuid, Vec<(i64, i64)>>,
    focus_reported: bool,
}

/// One device's states, kept apart: waking does not undo a pause, nor unpausing a lock.
#[derive(Default)]
struct Device {
    locked: bool,
    suspended: bool,
    paused: Option<i64>,
    /// Since when any of the three has held.
    left: Option<i64>,
    /// Since when it has reported its user there.
    here: Option<i64>,
    /// Its last report of any kind.
    seen: i64,
    focused: Option<(Uuid, i64)>,
}

pub fn intervals(trace: &Trace, cutoff: i64) -> Presence {
    let mut devices: BTreeMap<Uuid, Device> = BTreeMap::new();
    let (mut away, mut here) = (Vec::new(), Vec::new());
    let mut paused: HashMap<Uuid, Vec<(i64, i64)>> = HashMap::new();
    let mut focus: HashMap<Uuid, Vec<(i64, i64)>> = HashMap::new();
    let mut focus_reported = false;
    for o in trace
        .observations
        .iter()
        .take_while(|o| o.occurred_at_ms < cutoff)
    {
        let at = o.occurred_at_ms;
        // What the person did is the best sign they were somewhere, whichever device reported leaving.
        if human_initiated(o.kind, o.actor) {
            here.push(o.span());
        }
        let device = devices.entry(o.device_id).or_default();
        // A report that its user is there goes stale once the device falls silent.
        if let Some(from) = device.here {
            if at - device.seen > HUMAN_REACH_MS {
                here.push((from, device.seen + HUMAN_REACH_MS));
                device.here = None;
            }
        }
        device.seen = at;
        match (o.kind, o.boundary) {
            (ObsKind::Presence, boundary) => {
                match boundary {
                    Boundary::Lock => device.locked = true,
                    Boundary::Suspend => device.suspended = true,
                    Boundary::Pause => {
                        device.paused.get_or_insert(at);
                    }
                    Boundary::Unlock | Boundary::Active => {
                        (device.locked, device.suspended) = (false, false);
                    }
                    Boundary::Resume => device.suspended = false,
                    Boundary::Unpause => {
                        if let Some(from) = device.paused.take() {
                            paused.entry(o.device_id).or_default().push((from, at));
                        }
                    }
                    _ => continue,
                }
                if device.locked || device.suspended || device.paused.is_some() {
                    device.left.get_or_insert(at);
                    if let Some(from) = device.here.take() {
                        here.push((from, at));
                    }
                } else {
                    if let Some(from) = device.left.take() {
                        away.push((from, at));
                    }
                    device.here.get_or_insert(at);
                }
            }
            (ObsKind::Focus, boundary) => {
                focus_reported = true;
                if let Some((project, from)) = device.focused.take() {
                    focus.entry(project).or_default().push((from, at));
                }
                if boundary == Boundary::FocusGained {
                    device.focused = o.project_id.map(|project| (project, at));
                }
            }
            _ => {}
        }
    }
    for (id, device) in devices {
        if let Some(from) = device.left {
            away.push((from, cutoff));
        }
        if let Some(from) = device.here {
            here.push((from, (device.seen + HUMAN_REACH_MS).min(cutoff)));
        }
        if let Some(from) = device.paused {
            paused.entry(id).or_default().push((from, cutoff));
        }
        if let Some((project, from)) = device.focused {
            focus.entry(project).or_default().push((from, cutoff));
        }
    }
    merge(&mut away);
    merge(&mut here);
    paused.values_mut().for_each(merge);
    focus.values_mut().for_each(merge);
    Presence {
        away: minus(&away, &here),
        paused,
        focus,
        focus_reported,
    }
}

/// What is left of one merged list after another is taken out of it.
/// Where the person's own acts reach: each one widened by `by` on both sides, joined.
pub(crate) fn reach(trace: &Trace, by: i64) -> Vec<(i64, i64)> {
    let mut out: Vec<(i64, i64)> = trace
        .observations
        .iter()
        .filter(|o| human_initiated(o.kind, o.actor))
        .map(|o| {
            let (from, to) = o.span();
            (from.saturating_sub(by), to.saturating_add(by))
        })
        .collect();
    merge(&mut out);
    out
}

fn minus(list: &[(i64, i64)], take: &[(i64, i64)]) -> Vec<(i64, i64)> {
    let mut out = Vec::new();
    for &(start, end) in list {
        let mut from = start;
        for &(a, b) in &take[take.partition_point(|(_, b)| *b <= start)..] {
            if a >= end {
                break;
            }
            if a > from {
                out.push((from, a));
            }
            from = from.max(b);
        }
        if from < end {
            out.push((from, end));
        }
    }
    out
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
pub(crate) fn overlap(list: &[(i64, i64)], from: i64, to: i64) -> u64 {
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
        "claude" | "codex" | "opencode" | "copilot" | "gemini" | "kilo" | "aider" | "pi"
        | "omp" | "qoder" | "kimi" | "grok" | "devin" | "antigravity" | "fx" | "dsh" | "coco"
        | "vscode-copilot" | "droid" | "qwen" | "hermes" | "amp" | "cline" | "kiro-agent"
        | "junie" | "trae-agent" | "cascade" | "crush" | "vibe" | "commandcode" | "augment"
        | "roo" | "t3code" | "freebuff" | "freebuff-desktop" | "warp" | "zed-agent" | "capy"
        | "pi-durable" => SourceKind::AgentNative,
        "harness" | "acp-v1" | "acp-v2" | "mcp" => SourceKind::Harness,
        "focus" | "window" => SourceKind::WindowFocus,
        "recorder" | "wakatime" | "daemon" | "cli" => SourceKind::Device,
        "remote" | "ssh" | "amp-orb" | "claude-cloud" | "copilot-cloud" | "cursor-cloud"
        | "codex-cloud" | "capy-cloud" => SourceKind::RemoteSession,
        _ => return None,
    })
}

#[cfg(test)]
mod project_scope_regressions {
    use super::*;
    use serde_json::json;
    use tandem_engine::{Policy, compute};
    use tandem_features::{GraphOptions, SegmentOptions, build_graph, segment_finalized};

    #[test]
    fn independent_projects_reusing_turn_names_do_not_borrow_review_in_shadow() {
        let a = Uuid::from_u128(100);
        let b = Uuid::from_u128(200);
        let t = 1_795_000_000_000i64;
        let make = |i: u128,
                    off: i64,
                    p: Uuid,
                    kind: &str,
                    actor: &str,
                    payload: serde_json::Value| {
            Event::parse(&json!({"schema_version":1,"event_id":Uuid::from_u128(900+i),"sequence":i as u64,
             "device_id":Uuid::from_u128(1),"boot_id":Uuid::from_u128(2),"source_id":"fixture.scope","source_version":"unit",
             "event_type":kind,"actor":actor,"actor_basis":if actor=="agent" {"native_agent_event"}else{"observed_interaction"},
             "project_basis":"workspace","project_id":p,"occurred_at_ms":t+off,"root_task_id":"coincident-id","run_id":"r","payload":payload})).unwrap()
        };
        for (review_project, expected) in [(a, 1.), (b, 0.)] {
            let events = vec![
                make(
                    1,
                    0,
                    a,
                    "agent.run.start",
                    "agent",
                    json!({"harness":"claude"}),
                ),
                make(
                    2,
                    15_000,
                    a,
                    "agent.tool.start",
                    "agent",
                    json!({"operation_id":"o","tool":"test"}),
                ),
                make(
                    3,
                    16_000,
                    a,
                    "agent.tool.end",
                    "agent",
                    json!({"operation_id":"o","tool":"test","result":"ok"}),
                ),
                make(
                    4,
                    60_000,
                    a,
                    "agent.run.end",
                    "agent",
                    json!({"status":"completed"}),
                ),
                make(
                    5,
                    160_000,
                    review_project,
                    "test.result",
                    "human",
                    json!({"outcome":"pass","target":"check"}),
                ),
            ];
            let limit = t + 200000;
            let trace = Trace::from(events.iter().map(Observation::from_event).collect());
            let graph = build_graph(&trace, &GraphOptions::default(), None);
            let runs = compute(&events, &Policy::strict_v5(), limit).runs;

            let scoped = Projection::new(&events, &trace, &graph, limit, &runs);
            let segments = segment_finalized(&trace, &SegmentOptions::default());
            let mut checked = 0;
            for (i, s) in segments
                .iter()
                .enumerate()
                .filter(|(_, s)| s.projects.as_slice() == [a] && s.start_ms < t + 60_000)
            {
                let next = segments.get(i + 1).map_or(limit, |s| s.start_ms);
                let Some(y) = scoped.input(s, next, limit) else {
                    continue;
                };

                assert_eq!(y.features.value(Feature::TaskEvaluated), Some(expected));
                checked += 1;
            }
            assert!(checked > 0);
        }
    }
}
