// SPDX-License-Identifier: AGPL-3.0-only
//! Reason codes (PRD §10.1). Each one says why a moment was or wasn't credited, without any content.
//! The order is also the tie-break when several observations support one moment: earlier wins.

use serde::{Deserialize, Serialize};

macro_rules! reasons {
    ($($variant:ident = ($code:literal, $text:literal)),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        pub enum Reason { $(#[serde(rename = $code)] $variant),+ }

        impl Reason {
            pub fn code(self) -> &'static str {
                match self { $(Reason::$variant => $code),+ }
            }

            /// One plain sentence for the evidence view.
            pub fn explain(self) -> &'static str {
                match self { $(Reason::$variant => $text),+ }
            }
        }
    };
}

reasons!(
    HumanEdit = ("HUMAN_EDIT", "You edited the project."),
    HumanPromptCompose = ("HUMAN_PROMPT_COMPOSE", "You wrote a prompt for your agent."),
    HumanPreview = ("HUMAN_PREVIEW", "You used a preview of the project."),
    HumanTest = ("HUMAN_TEST", "You ran or checked a test or build."),
    HumanTerminal = ("HUMAN_TERMINAL", "You ran a command."),
    HumanActivity = ("HUMAN_ACTIVITY", "You worked in the project."),
    ResearchLinked = ("RESEARCH_LINKED", "You researched for the project."),
    BoundedRead = (
        "BOUNDED_READ",
        "Estimated: you read your agent's reply, then acted on the project."
    ),
    TwoSidedBridge = (
        "TWO_SIDED_BRIDGE",
        "Estimated: a short quiet gap with your activity on both sides."
    ),
    QuietNearActivity = (
        "QUIET_NEAR_ACTIVITY",
        "Estimated: a quiet stretch close to something you did."
    ),
    LegacyHeartbeat = (
        "LEGACY_HEARTBEAT",
        "Estimated from editor heartbeats, which don't say who typed."
    ),
    AttendedWait = (
        "ATTENDED_WAIT",
        "Policy allowance: you waited on your agent with the project open."
    ),
    PolicyDelegation = (
        "POLICY_DELEGATION",
        "Policy allowance for delegated work you directed and checked."
    ),
    AgentExecOnly = (
        "AGENT_EXEC_ONLY",
        "Your agent ran and nothing shows you were there."
    ),
    CrossProjectConflict = (
        "CROSS_PROJECT_CONFLICT",
        "Equal evidence for two projects at once, so neither got it."
    ),
    DeviceLock = ("DEVICE_LOCK", "The screen was locked."),
    DeviceSuspend = ("DEVICE_SUSPEND", "The computer was asleep."),
    MissingFocus = (
        "MISSING_FOCUS",
        "No window focus was reported, so reading time is limited."
    ),
    UnknownActor = ("UNKNOWN_ACTOR", "Some activity doesn't say who made it."),
    TaskPendingEval = (
        "TASK_PENDING_EVAL",
        "A delegated task has no evaluation yet."
    ),
    ClockConflict = ("CLOCK_CONFLICT", "A device clock went backwards."),
    Duplicate = ("DUPLICATE", "A repeated delivery was counted once."),
    ConflictingEventPayload = (
        "CONFLICTING_EVENT_PAYLOAD",
        "One event arrived with two different contents, so neither counts."
    ),
    RepeatedOperation = (
        "REPEATED_OPERATION",
        "The agent repeated the same operation without changing anything, so the repeat earns nothing."
    ),
    NoProgress = (
        "NO_PROGRESS",
        "The agent run reported no development operations, so it earns no delegated credit."
    ),
    SourceExpired = (
        "SOURCE_EXPIRED",
        "An agent run ended without a stop, so its tail is uncertain."
    ),
    RetentionExpired = (
        "RETENTION_EXPIRED",
        "Older detailed records were deleted. Their totals are kept as they were."
    ),
    TaskReflection = (
        "TASK_REFLECTION",
        "Estimated review between a requested result and your measured follow-up on the same task."
    ),
    CheckIteration = (
        "CHECK_ITERATION",
        "You followed up on a change that was checked in this task, even if the check failed."
    ),
    PriorEstimate = (
        "PRIOR_ESTIMATE",
        "V2 credited this time before prompt timing was available. The server kept that estimate."
    ),
);
