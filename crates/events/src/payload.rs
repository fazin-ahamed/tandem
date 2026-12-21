// SPDX-License-Identifier: AGPL-3.0-only
//! One strict payload per event type (PRD §14.2). Unknown fields are rejected.

use crate::feature::FeatureRecord;
use crate::{Actor, Label, Opaque, Rejected, Slug};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

macro_rules! closed_enum {
    ($(#[$doc:meta])* $name:ident { $($variant:ident),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($variant),+ }
    };
}

closed_enum!(Surface {
    Editor,
    Terminal,
    Preview,
    Design,
    Research,
    AiChat,
    Other
});
closed_enum!(Activity {
    Edit,
    Navigate,
    Compose,
    Evaluate,
    Test,
    Design,
    Read,
    Other
});
closed_enum!(PresenceState {
    Lock,
    Unlock,
    Suspend,
    Resume,
    Pause,
    Unpause,
    Idle,
    Active
});
closed_enum!(Bucket { Xs, S, M, L, Xl });
closed_enum!(InterventionKind {
    Approve,
    Reject,
    Interrupt,
    Redirect,
    PlanChange,
    Review
});
closed_enum!(RunStatus {
    Completed,
    Failed,
    Interrupted,
    Unknown
});
closed_enum!(ToolCategory {
    Edit,
    Read,
    Search,
    Shell,
    Test,
    Build,
    Web,
    Subagent,
    Other
});
closed_enum!(ToolResult { Ok, Error, Unknown });
closed_enum!(WaitReason {
    Approval,
    Queue,
    External
});
closed_enum!(FileCategory {
    Source,
    Test,
    Docs,
    Config,
    Asset,
    Design,
    Other
});
closed_enum!(ExitStatus {
    Ok,
    Error,
    Interrupted,
    Unknown
});
closed_enum!(CommandCategory {
    Test,
    Build,
    Lint,
    Run,
    Other
});
closed_enum!(Outcome { Pass, Fail, Ran });
closed_enum!(Interaction {
    Click,
    Type,
    Scroll,
    Navigate,
    View
});
closed_enum!(MappingAction {
    Bind,
    Rename,
    Exclude,
    Include
});
closed_enum!(CodingCategory {
    Coding,
    Debugging,
    Building,
    Designing,
    Browsing,
    Writing,
    Reviewing,
    Other
});

fn is_zero(n: &u32) -> bool {
    *n == 0
}

macro_rules! body {
    ($(#[$doc:meta])* $name:ident { $($(#[$meta:meta])* $field:ident : $ty:ty),* $(,)? }) => {
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(deny_unknown_fields)]
        pub struct $name { $($(#[$meta])* pub $field: $ty),* }
    };
}

body!(Heartbeat {
    #[serde(default, skip_serializing_if = "Option::is_none")] entity: Option<Opaque>,
    #[serde(default, skip_serializing_if = "Option::is_none")] language: Option<Label>,
    #[serde(default, skip_serializing_if = "Option::is_none")] editor: Option<Slug>,
    #[serde(default, skip_serializing_if = "Option::is_none")] os: Option<Slug>,
    #[serde(default, skip_serializing_if = "Option::is_none")] category: Option<CodingCategory>,
    #[serde(default)] write: bool,
});
body!(HumanSpan {
    #[serde(default, skip_serializing_if = "Option::is_none")] language: Option<Label>,
    surface: Surface,
    activity: Activity,
    /// How long the typing that ended with this went on, which can start before it. Zero for a key held down. Only for
    /// policies that ask.
    #[serde(default, skip_serializing_if = "Option::is_none")] typed_ms: Option<u32>,
});
body!(Focus {
    surface: Surface,
    focused: bool
});
body!(Presence {
    state: PresenceState
});
body!(Prompt {
    turn_id: Opaque,
    /// How long it took to write, as measured where it was written. Every policy counts it.
    #[serde(default, skip_serializing_if = "Option::is_none")] composition_ms: Option<u32>,
    /// How long there was typing on the computer before it was sent, zero for none. A desktop can't say what was typed
    /// where, so only policies that ask count it.
    #[serde(default, skip_serializing_if = "Option::is_none")] typed_ms: Option<u32>,
    /// How long you had been at the computer when you sent it, with no minute without input. At most 15 minutes.
    #[serde(default, skip_serializing_if = "Option::is_none")] present_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")] length_bucket: Option<Bucket>,
});
body!(Intervention {
    kind: InterventionKind
});
body!(RunStart {
    harness: Slug,
    #[serde(default, skip_serializing_if = "Option::is_none")] model: Option<Label>,
});
body!(Empty {});
body!(RunEnd {
    status: RunStatus,
    /// How much the agent showed the person. Caps a reading estimate, never earns time by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")] visible_words: Option<u32>,
    /// Model tokens the run used, as the harness recorded them. Cache reads aren't counted. Never earns time.
    #[serde(default, skip_serializing_if = "Option::is_none")] input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] output_tokens: Option<u64>,
});
body!(ToolStart {
    tool: ToolCategory,
    operation_id: Opaque,
    /// A keyed hash of the tool and its arguments, made on the device, so a repeat is recognisable without its content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    signature: Option<Opaque>
});
body!(ToolEnd {
    tool: ToolCategory,
    operation_id: Opaque,
    result: ToolResult
});
body!(WaitStart { reason: WaitReason });
body!(ArtifactChange {
    category: FileCategory,
    #[serde(default, skip_serializing_if = "Option::is_none")] resource: Option<Opaque>,
    #[serde(default, skip_serializing_if = "Option::is_none")] size_bucket: Option<Bucket>,
    /// Line counts of the change, when the source knows them. Never the lines themselves.
    #[serde(default, skip_serializing_if = "Option::is_none")] lines_added: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")] lines_removed: Option<u32>,
    /// A keyed digest of the file as it was left, made on the device. Two changes that left the same file share it.
    /// Never a hash of the content that anyone else could recompute.
    #[serde(default, skip_serializing_if = "Option::is_none")] revision: Option<Opaque>,
    /// The revision this change started from, when this device had seen the file before. Chains changes in any
    /// arrival order, because each link names its own parent.
    #[serde(default, skip_serializing_if = "Option::is_none")] parent_revision: Option<Opaque>,
});
body!(TerminalStart {
    operation_id: Opaque
});
body!(TerminalEnd {
    operation_id: Opaque,
    status: ExitStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")] category: Option<CommandCategory>,
});
body!(CheckResult {
    outcome: Outcome,
    #[serde(default, skip_serializing_if = "Option::is_none")] operation_id: Option<Opaque>,
    /// A tool name from the recorder's fixed list, such as "cargo test".
    #[serde(default, skip_serializing_if = "Option::is_none")] tool: Option<Label>,
    /// A keyed hash telling one check target from another.
    #[serde(default, skip_serializing_if = "Option::is_none")] target: Option<Opaque>,
    /// Whether this ran the whole suite.
    #[serde(default)] broad: bool,
    /// The revisions of the files this run had changed when the check ran, newest first, at most eight. A check names
    /// what it could have evaluated, so a pass is tied to those changes and not to the project in general.
    #[serde(default, skip_serializing_if = "Vec::is_empty")] revisions: Vec<Opaque>,
    /// How many more changed files the run had than are named above. The list is cut at eight, and a check that
    /// leaves some out says so, so a missing link reads as coverage that was cut and not as nothing evaluated.
    #[serde(default, skip_serializing_if = "is_zero")] omitted_revisions: u32,
});
body!(SurfaceActivity {
    surface: Surface,
    interaction: Interaction
});
body!(GitRef {
    reference: Opaque,
    #[serde(default, skip_serializing_if = "Option::is_none")] witnessed_at_ms: Option<i64>,
});
body!(SourceHealth {
    #[serde(default)] capabilities: Vec<Slug>,
    #[serde(default, skip_serializing_if = "Option::is_none")] gap_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] code: Option<Slug>,
});
body!(ProjectMapping {
    mapping_version: u32,
    action: MappingAction
});

macro_rules! payloads {
    ($($variant:ident($ty:ty) = $name:literal),+ $(,)?) => {
        #[derive(Clone, Debug, PartialEq, Eq)]
        pub enum Payload { $($variant($ty)),+ }

        impl Payload {
            pub const TYPES: &'static [&'static str] = &[$($name),+];

            pub fn parse(event_type: &str, value: &Value) -> Result<Self, Rejected> {
                match event_type {
                    $($name => decode(value).map(Payload::$variant),)+
                    _ => Err(Rejected::EventType),
                }
            }

            pub fn event_type(&self) -> &'static str {
                match self { $(Payload::$variant(_) => $name),+ }
            }

            pub fn to_value(&self) -> Value {
                match self { $(Payload::$variant(body) => serde_json::to_value(body).expect("payloads serialize")),+ }
            }
        }
    };
}

payloads!(
    Heartbeat(Heartbeat) = "editor.heartbeat",
    HumanSpan(HumanSpan) = "human.activity.span",
    Focus(Focus) = "focus.sample",
    Presence(Presence) = "presence.change",
    Prompt(Prompt) = "human.prompt.submit",
    Intervention(Intervention) = "human.intervention",
    RunStart(RunStart) = "agent.run.start",
    Liveness(Empty) = "agent.run.liveness",
    RunEnd(RunEnd) = "agent.run.end",
    ToolStart(ToolStart) = "agent.tool.start",
    ToolEnd(ToolEnd) = "agent.tool.end",
    WaitStart(WaitStart) = "agent.wait.start",
    WaitEnd(Empty) = "agent.wait.end",
    ArtifactChange(ArtifactChange) = "artifact.change",
    TerminalStart(TerminalStart) = "terminal.run.start",
    TerminalEnd(TerminalEnd) = "terminal.run.end",
    Test(CheckResult) = "test.result",
    Build(CheckResult) = "build.result",
    Preview(SurfaceActivity) = "preview.activity",
    Research(SurfaceActivity) = "research.activity",
    Commit(GitRef) = "git.commit",
    Push(GitRef) = "git.push",
    Ci(GitRef) = "ci.result",
    SourceHealth(SourceHealth) = "source.health",
    ProjectMapping(ProjectMapping) = "project.mapping",
    FeatureRecord(FeatureRecord) = "feature.record",
);

fn decode<T: DeserializeOwned>(value: &Value) -> Result<T, Rejected> {
    T::deserialize(value).map_err(|_| Rejected::Payload)
}

impl Payload {
    pub fn is_span(&self) -> bool {
        matches!(self, Payload::HumanSpan(_))
    }

    pub fn needs_project(&self) -> bool {
        !matches!(self, Payload::Presence(_) | Payload::SourceHealth(_))
    }

    /// An adapter cannot report an agent's lifecycle as a person's, or an agent's activity as human activity.
    pub fn actor_allowed(&self, actor: Actor) -> bool {
        use Payload::*;
        match self {
            HumanSpan(_) | Intervention(_) => actor == Actor::Human,
            RunStart(_) | Liveness(_) | RunEnd(_) | ToolStart(_) | ToolEnd(_) | WaitStart(_)
            | WaitEnd(_) => actor != Actor::Human,
            _ => true,
        }
    }
}
