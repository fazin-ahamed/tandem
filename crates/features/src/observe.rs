// SPDX-License-Identifier: AGPL-3.0-only
//! Normalized observations (PRD §4.2 step 1). The segmenter and the evidence graph never look at
//! an envelope: they look at this one flat record, which keeps only ids, times, closed categories
//! and the anchors an edge can be built from. Sorting, exact-report deduplication and isolation of
//! conflicting ids all happen here, so every downstream path starts from one canonical order.

use serde::{Deserialize, Serialize};
use tandem_events::feature::SourceGroup;
use tandem_events::payload::{Activity, Bucket, FileCategory, Outcome, PresenceState, Surface};
use tandem_events::{Actor, Event, Opaque, Payload, ProjectBasis, Slug};
use uuid::Uuid;

/// What kind of thing happened. Closed, and it mirrors the payload variants one to one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObsKind {
    Heartbeat,
    HumanSpan,
    Focus,
    Presence,
    Prompt,
    Intervention,
    RunStart,
    Liveness,
    RunEnd,
    ToolStart,
    ToolEnd,
    WaitStart,
    WaitEnd,
    Artifact,
    TerminalStart,
    TerminalEnd,
    Check,
    Surface,
    GitRef,
    SourceHealth,
    ProjectMapping,
    FeatureRecord,
    Other,
}

/// An observation boundary the segmenter must cut at. Only transitions that mean "the situation
/// changed" are here: a tool call inside a run is not one.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Boundary {
    /// Nothing that ends a segment.
    #[default]
    None,
    Lock,
    Unlock,
    Suspend,
    Resume,
    Pause,
    Unpause,
    Idle,
    Active,
    FocusLost,
    FocusGained,
    AgentStarted,
    AgentWaiting,
    AgentResumed,
    AgentEnded,
}

impl Boundary {
    /// Whether this transition ends a segment.
    pub fn cuts(self) -> bool {
        !matches!(self, Boundary::None)
    }

    /// Whether the person was demonstrably away from the machine.
    pub fn signals_absence(self) -> bool {
        matches!(self, Boundary::Lock | Boundary::Suspend | Boundary::Idle)
    }
}

/// One normalized event. Every field is an id, a time, or a closed category.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Observation {
    pub event_id: Uuid,
    /// The content digest of the envelope this came from, so a replay is recognisable.
    pub digest: [u8; 32],
    pub occurred_at_ms: i64,
    /// End of the observation: `occurred_at_ms` for an instant, `occurred + duration` for a span.
    pub end_ms: i64,
    pub duration_ms: Option<u64>,
    pub project_id: Option<Uuid>,
    pub project_basis: Option<ProjectBasis>,
    /// Which computer reported it. Presence and pause are facts about one device.
    #[serde(default)]
    pub device_id: Uuid,
    pub actor: Actor,
    pub kind: ObsKind,
    pub boundary: Boundary,
    pub surface: Option<Surface>,
    pub activity: Option<Activity>,
    pub file_category: Option<FileCategory>,
    pub outcome: Option<Outcome>,
    pub run_id: Option<Opaque>,
    pub parent_run_id: Option<Opaque>,
    pub session_id: Option<Opaque>,
    pub root_task_id: Option<Opaque>,
    pub operation_id: Option<Opaque>,
    /// An opaque resource token, such as a file id or a tool signature. Never a path.
    pub resource: Option<Opaque>,
    /// Which check target this event refers to, as a keyed id.
    pub check_target: Option<Opaque>,
    /// The device-keyed digest of a changed file as it was left, and of the one it started from.
    #[serde(default)]
    pub revision: Option<Opaque>,
    #[serde(default)]
    pub parent_revision: Option<Opaque>,
    /// The revisions a check could have evaluated: what its run had changed when it ran.
    #[serde(default)]
    pub revisions: Vec<Opaque>,
    /// Changed files a check had beyond the revisions it names.
    #[serde(default)]
    pub omitted_revisions: u32,
    pub source_id: Slug,
    pub source_group: SourceGroup,
    pub sequence: u64,
    /// Whether the adapter measured this or inferred it.
    pub observed: bool,
}

impl Default for Observation {
    fn default() -> Self {
        Observation {
            event_id: Uuid::nil(),
            digest: [0; 32],
            occurred_at_ms: 0,
            end_ms: 0,
            duration_ms: None,
            project_id: None,
            project_basis: None,
            device_id: Uuid::nil(),
            actor: Actor::Unknown,
            kind: ObsKind::Other,
            boundary: Boundary::None,
            surface: None,
            activity: None,
            file_category: None,
            outcome: None,
            run_id: None,
            parent_run_id: None,
            session_id: None,
            root_task_id: None,
            operation_id: None,
            resource: None,
            check_target: None,
            revision: None,
            parent_revision: None,
            revisions: Vec::new(),
            omitted_revisions: 0,
            source_id: Slug::new("unknown").expect("literal slug"),
            source_group: SourceGroup::Other,
            sequence: 0,
            observed: false,
        }
    }
}

impl Observation {
    /// Read one checked event into an observation. No text is available here: the envelope has
    /// already refused anything that was not an id, a number or a closed label.
    pub fn from_event(event: &Event) -> Self {
        let env = &event.envelope;
        let mut observation = Observation {
            event_id: env.event_id,
            digest: event.digest(),
            occurred_at_ms: env.occurred_at_ms,
            end_ms: env.occurred_at_ms,
            duration_ms: env.duration_ms,
            project_id: env.project_id,
            project_basis: Some(env.project_basis),
            device_id: env.device_id,
            actor: env.actor,
            source_id: env.source_id.clone(),
            source_group: source_group_of(&env.source_id),
            sequence: env.sequence,
            session_id: env.session_id.clone(),
            root_task_id: env.root_task_id.clone(),
            run_id: env.run_id.clone(),
            parent_run_id: env.parent_run_id.clone(),
            observed: matches!(
                env.actor_basis,
                tandem_events::ActorBasis::ObservedInteraction
                    | tandem_events::ActorBasis::NativeAgentEvent
            ),
            ..Default::default()
        };
        if let Some(ms) = env.duration_ms {
            observation.end_ms = env.occurred_at_ms.saturating_add(ms as i64);
        }
        match &event.payload {
            // No model has seen this source, so to them it is nothing.
            _ if env.source_id.as_str() == tandem_events::PRESENCE_SOURCE => {}
            Payload::Heartbeat(_) => observation.kind = ObsKind::Heartbeat,
            Payload::HumanSpan(span) => {
                observation.kind = ObsKind::HumanSpan;
                observation.surface = Some(span.surface);
                observation.activity = Some(span.activity);
            }
            Payload::Focus(focus) => {
                observation.kind = ObsKind::Focus;
                observation.surface = Some(focus.surface);
                observation.boundary = if focus.focused {
                    Boundary::FocusGained
                } else {
                    Boundary::FocusLost
                };
            }
            Payload::Presence(presence) => {
                observation.kind = ObsKind::Presence;
                observation.boundary = match presence.state {
                    PresenceState::Lock => Boundary::Lock,
                    PresenceState::Unlock => Boundary::Unlock,
                    PresenceState::Suspend => Boundary::Suspend,
                    PresenceState::Resume => Boundary::Resume,
                    PresenceState::Pause => Boundary::Pause,
                    PresenceState::Unpause => Boundary::Unpause,
                    PresenceState::Idle => Boundary::Idle,
                    PresenceState::Active => Boundary::Active,
                };
            }
            Payload::Prompt(prompt) => {
                observation.kind = ObsKind::Prompt;
                observation.operation_id = Some(prompt.turn_id.clone());
                observation.surface = Some(Surface::AiChat);
            }
            Payload::Intervention(_) => observation.kind = ObsKind::Intervention,
            Payload::RunStart(_) => {
                observation.kind = ObsKind::RunStart;
                observation.boundary = Boundary::AgentStarted;
            }
            Payload::Liveness(_) => observation.kind = ObsKind::Liveness,
            Payload::RunEnd(_) => {
                observation.kind = ObsKind::RunEnd;
                observation.boundary = Boundary::AgentEnded;
            }
            Payload::ToolStart(tool) => {
                observation.kind = ObsKind::ToolStart;
                observation.operation_id = Some(tool.operation_id.clone());
                observation.resource = tool.signature.clone();
            }
            Payload::ToolEnd(tool) => {
                observation.kind = ObsKind::ToolEnd;
                observation.operation_id = Some(tool.operation_id.clone());
            }
            Payload::WaitStart(_) => {
                observation.kind = ObsKind::WaitStart;
                observation.boundary = Boundary::AgentWaiting;
            }
            Payload::WaitEnd(_) => {
                observation.kind = ObsKind::WaitEnd;
                observation.boundary = Boundary::AgentResumed;
            }
            Payload::ArtifactChange(change) => {
                observation.kind = ObsKind::Artifact;
                observation.file_category = Some(change.category);
                observation.resource = change.resource.clone();
                observation.revision = change.revision.clone();
                observation.parent_revision = change.parent_revision.clone();
                observation.surface = Some(Surface::Editor);
            }
            Payload::TerminalStart(run) => {
                observation.kind = ObsKind::TerminalStart;
                observation.operation_id = Some(run.operation_id.clone());
                observation.surface = Some(Surface::Terminal);
            }
            Payload::TerminalEnd(run) => {
                observation.kind = ObsKind::TerminalEnd;
                observation.operation_id = Some(run.operation_id.clone());
                observation.surface = Some(Surface::Terminal);
            }
            Payload::Test(check) | Payload::Build(check) => {
                observation.kind = ObsKind::Check;
                observation.outcome = Some(check.outcome);
                observation.operation_id = check.operation_id.clone();
                observation.check_target = check.target.clone();
                observation.revisions = check.revisions.clone();
                observation.omitted_revisions = check.omitted_revisions;
            }
            Payload::Preview(activity) | Payload::Research(activity) => {
                observation.kind = ObsKind::Surface;
                observation.surface = Some(activity.surface);
            }
            Payload::Commit(reference) | Payload::Push(reference) | Payload::Ci(reference) => {
                observation.kind = ObsKind::GitRef;
                observation.resource = Some(reference.reference.clone());
            }
            Payload::SourceHealth(_) => observation.kind = ObsKind::SourceHealth,
            Payload::ProjectMapping(_) => observation.kind = ObsKind::ProjectMapping,
            Payload::FeatureRecord(_) => observation.kind = ObsKind::FeatureRecord,
            // Every payload variant is named above. `ObsKind::Other` is left for a caller that
            // builds an observation by hand, and `from_event` cannot reach it.
        }
        observation
    }

    /// The interval this observation covers. Instants are zero length, never invented spans.
    pub fn span(&self) -> (i64, i64) {
        (self.occurred_at_ms, self.end_ms.max(self.occurred_at_ms))
    }

    /// A project and a workspace mapping are not the same claim. Only an explicit mapping lets an
    /// inference cross a project boundary.
    pub fn explicitly_mapped(&self) -> bool {
        matches!(
            self.project_basis,
            Some(ProjectBasis::ExplicitMapping | ProjectBasis::ProviderId)
        )
    }
}

/// Which common-origin group a source id belongs to. Two reports from one group are one report.
pub fn source_group_of(source: &Slug) -> SourceGroup {
    match source.as_str() {
        "vscode" | "cursor" | "windsurf" | "browser" | "zed" => SourceGroup::EditorExtension,
        "recorder" | "wakatime" => SourceGroup::LocalDaemon,
        "claude" | "codex" | "opencode" | "copilot" | "gemini" | "kilo" | "pi" | "omp"
        | "qoder" | "kimi" | "grok" | "devin" | "antigravity" | "fx" | "dsh" | "vscode-copilot"
        | "droid" | "qwen" | "hermes" | "amp" | "cline" | "aider" | "kiro-agent" | "junie"
        | "trae-agent" | "cascade" | "crush" | "vibe" | "commandcode" | "augment" | "roo"
        | "t3code" | "freebuff" | "warp" | "zed-agent" | "capy" | "pi-durable" | "coco"
        | "acp-v1" | "acp-v2" | "mcp" => SourceGroup::HarnessLocal,
        "amp-orb" | "claude-cloud" | "copilot-cloud" | "cursor-cloud" | "codex-cloud"
        | "capy-cloud" => SourceGroup::Hook,
        other if other.starts_with("hook-") => SourceGroup::Hook,
        _ => SourceGroup::Other,
    }
}

/// A checked trace: canonical order, exact repeats removed, conflicting ids set aside.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Trace {
    pub observations: Vec<Observation>,
    /// Event ids that arrived twice with different contents. They are dropped, not averaged.
    pub conflicted: Vec<Uuid>,
    /// Reports that repeated one event exactly.
    pub duplicates: usize,
}

impl Trace {
    pub fn new(events: &[Event]) -> Self {
        let mut trace = Trace::default();
        let mut by_id: std::collections::BTreeMap<Uuid, Vec<Observation>> = Default::default();
        let mut seen: std::collections::BTreeSet<[u8; 32]> = Default::default();
        for event in events {
            let observation = Observation::from_event(event);
            if !seen.insert(observation.digest) {
                trace.duplicates += 1;
            }
            by_id
                .entry(observation.event_id)
                .or_default()
                .push(observation);
        }
        let mut observations: Vec<Observation> =
            Vec::with_capacity(events.len() - trace.duplicates);
        for (_, mut group) in by_id {
            group.sort_by(|a, b| {
                (a.source_id.as_str(), a.sequence, a.digest).cmp(&(
                    b.source_id.as_str(),
                    b.sequence,
                    b.digest,
                ))
            });
            let distinct: std::collections::BTreeSet<[u8; 32]> =
                group.iter().map(|o| o.digest).collect();
            if distinct.len() > 1 {
                // One id, more than one set of contents: nobody gets the benefit of the doubt.
                trace.conflicted.push(group[0].event_id);
                continue;
            }
            observations.push(group.into_iter().next().expect("a group has one member"));
        }
        // Effective time, then a stable source order, then the event id. Same input set, same order.
        observations.sort_by(|a, b| {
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
        trace.observations = observations;
        trace.conflicted.sort();
        trace
    }

    /// A trace from observations that were not read from envelopes, already in canonical order.
    pub fn from(observations: Vec<Observation>) -> Self {
        Trace::new_from(observations)
    }

    fn new_from(mut observations: Vec<Observation>) -> Self {
        observations.sort_by(|a, b| {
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
        Trace {
            observations,
            ..Default::default()
        }
    }

    /// The last time any observation reaches, or the earliest time when there are none.
    pub fn horizon_end_ms(&self) -> i64 {
        self.observations.last().map_or(0, |o| o.end_ms)
    }
}

/// Whether a payload's own category says "this was a person acting".
pub fn human_initiated(kind: ObsKind, actor: Actor) -> bool {
    actor == Actor::Human
        && matches!(
            kind,
            ObsKind::HumanSpan
                | ObsKind::Prompt
                | ObsKind::Intervention
                | ObsKind::Artifact
                | ObsKind::TerminalStart
                | ObsKind::Check
                | ObsKind::Surface
        )
}

/// Buckets let a count travel without the number itself mattering downstream.
pub fn bucket_of(count: u32) -> Bucket {
    tandem_events::feature::bucket_of_count(count)
}
