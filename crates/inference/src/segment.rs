// SPDX-License-Identifier: AGPL-3.0-only
//! What one elementary segment says (PRD v4 6.1, 6.2, 11.2).
//!
//! A segment is a bounded slice of wall time with a closed set of numbers attached to it. Nothing here
//! carries a path, a command, a prompt or free text: features come from a fixed vocabulary, coverage is
//! a bitset of known source kinds, and a task link is an opaque identifier that already travelled in an
//! event envelope. Missingness is its own value, so an uninstrumented field never reads as a zero.

use crate::digest::{Digest, DigestBuilder};
use serde::{Deserialize, Serialize};
use std::fmt;
use tandem_events::Opaque;
use uuid::Uuid;

/// Bump when the feature vocabulary changes. A model trained against another version is incompatible.
pub const FEATURE_SCHEMA_VERSION: u32 = 4;
/// The longest segment we will estimate. A day is the accounting unit; longer is a caller error.
pub const MAX_SEGMENT_MS: i64 = 86_400_000;
/// Bounds on a feature value. Anything larger is a broken extractor, not a measurement.
pub const MAX_FEATURE_VALUE: f64 = 1e9;

/// The closed vocabulary of segment features. Names are the artifact spelling, so an exported model
/// refers to features by these strings and nothing else.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Feature {
    /// The person's edit or compose spans in the segment. Count.
    HumanEditCount,
    /// Prompts reported with a person as the actor. Count.
    HumanPromptCount,
    HumanTerminalCount,
    /// Tests and builds a person ran. Count.
    HumanTestCount,
    HumanPreviewCount,
    /// Milliseconds with the person acting, with or without an agent running.
    HumanActiveMs,
    /// Milliseconds a window of this project had focus, from focus reports.
    FocusProjectMs,
    /// Median time between the starts of two of the person's acts, in milliseconds.
    InteractionGapMs,
    /// Longest stretch with none of the person's acts, in milliseconds. Not a claim of absence or of thought.
    QuietGapMs,
    /// 1 when an agent run was active for part of the segment, with or without the person.
    AgentRunActive,
    /// Distinct operation ids the agent started. Count.
    AgentRunOpCount,
    /// Operations that repeated a previous one without changing state.
    AgentRunRepeatedOpCount,
    /// Milliseconds of agent file changes that reported a duration.
    AgentFileChangeMs,
    /// 1 when exactly one native task can be named for the segment: its own events', or its objective's.
    TaskLinked,
    /// 1 when a person checked, previewed, edited, committed, decided on or commented on that objective after
    /// this segment ended, within 24 hours and before the pass's cutoff. Agent checks do not count. A figure
    /// read before the assessment exists is provisional.
    TaskEvaluated,
    /// Milliseconds the linked task has been awaiting evaluation.
    TaskPendingMs,
    /// The person's edit spans in the trailing 30 s, 2 min and 10 min.
    ContextEditCount30s,
    ContextEditCount2m,
    ContextEditCount10m,
    /// Milliseconds an agent ran in the trailing 10 min.
    ContextAgentActiveMs,
    /// 1 when a device extraction record describes this segment.
    SemanticAvailable,
    /// How many sources reported at all in the segment.
    ReportingSourceCount,
    /// Tests and builds an agent ran. Count.
    AgentCheckCount,
    /// Tests and builds with no established actor. Count.
    UnknownCheckCount,
    /// Milliseconds with the person acting while an agent ran.
    SharedActiveMs,
    /// The person's acts in the linked objective before this segment ended. Count.
    TaskHumanActionCount,
    /// Constraints named in the person's prompts, from extraction records. Count.
    SemanticConstraintCount,
    /// 1 when a prompt referred to a failure, error or other feedback.
    SemanticReferencesFeedback,
    /// 1 when a prompt stated a hypothesis.
    SemanticHypothesis,
    /// 1 when a prompt gave a reason.
    SemanticReasoning,
    /// 1 when a prompt asked to plan, compare, learn or explain.
    SemanticDesignIntent,
    /// 1 when a prompt asked to debug, test or revise.
    SemanticDebugIntent,
    /// 1 when a prompt repeated an earlier request. A fact about the text, not about who sent it.
    SemanticRepeatedRequest,
    /// Distinct kinds of structural change in the segment's extraction records. Count.
    SemanticStructuralCount,
    /// Milliseconds from the end of the person's last act before this segment to its start, on any project.
    /// A day when there is none.
    SinceHumanActMs,
    /// Milliseconds from this segment's end to the person's next act, or to the cutoff while there is none yet, up
    /// to a day. A figure read before they return is provisional.
    UntilHumanActMs,
    /// 1 when that last act was on this segment's project.
    LastActSameProject,
    /// 1 when that next act was on this segment's project.
    NextActSameProject,
}

impl Feature {
    /// Every feature the vocabulary defines, in index order.
    pub const ALL: [Feature; 38] = [
        Feature::HumanEditCount,
        Feature::HumanPromptCount,
        Feature::HumanTerminalCount,
        Feature::HumanTestCount,
        Feature::HumanPreviewCount,
        Feature::HumanActiveMs,
        Feature::FocusProjectMs,
        Feature::InteractionGapMs,
        Feature::QuietGapMs,
        Feature::AgentRunActive,
        Feature::AgentRunOpCount,
        Feature::AgentRunRepeatedOpCount,
        Feature::AgentFileChangeMs,
        Feature::TaskLinked,
        Feature::TaskEvaluated,
        Feature::TaskPendingMs,
        Feature::ContextEditCount30s,
        Feature::ContextEditCount2m,
        Feature::ContextEditCount10m,
        Feature::ContextAgentActiveMs,
        Feature::SemanticAvailable,
        Feature::ReportingSourceCount,
        Feature::AgentCheckCount,
        Feature::UnknownCheckCount,
        Feature::SharedActiveMs,
        Feature::TaskHumanActionCount,
        Feature::SemanticConstraintCount,
        Feature::SemanticReferencesFeedback,
        Feature::SemanticHypothesis,
        Feature::SemanticReasoning,
        Feature::SemanticDesignIntent,
        Feature::SemanticDebugIntent,
        Feature::SemanticRepeatedRequest,
        Feature::SemanticStructuralCount,
        Feature::SinceHumanActMs,
        Feature::UntilHumanActMs,
        Feature::LastActSameProject,
        Feature::NextActSameProject,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Feature::HumanEditCount => "human_edit_count",
            Feature::HumanPromptCount => "human_prompt_count",
            Feature::HumanTerminalCount => "human_terminal_count",
            Feature::HumanTestCount => "human_test_count",
            Feature::HumanPreviewCount => "human_preview_count",
            Feature::HumanActiveMs => "human_active_ms",
            Feature::FocusProjectMs => "focus_project_ms",
            Feature::InteractionGapMs => "interaction_gap_ms",
            Feature::QuietGapMs => "quiet_gap_ms",
            Feature::AgentRunActive => "agent_run_active",
            Feature::AgentRunOpCount => "agent_run_op_count",
            Feature::AgentRunRepeatedOpCount => "agent_run_repeated_op_count",
            Feature::AgentFileChangeMs => "agent_file_change_ms",
            Feature::TaskLinked => "task_linked",
            Feature::TaskEvaluated => "task_evaluated",
            Feature::TaskPendingMs => "task_pending_ms",
            Feature::ContextEditCount30s => "context_edit_count_30s",
            Feature::ContextEditCount2m => "context_edit_count_2m",
            Feature::ContextEditCount10m => "context_edit_count_10m",
            Feature::ContextAgentActiveMs => "context_agent_active_ms",
            Feature::SemanticAvailable => "semantic_available",
            Feature::ReportingSourceCount => "reporting_source_count",
            Feature::AgentCheckCount => "agent_check_count",
            Feature::UnknownCheckCount => "unknown_check_count",
            Feature::SharedActiveMs => "shared_active_ms",
            Feature::TaskHumanActionCount => "task_human_action_count",
            Feature::SemanticConstraintCount => "semantic_constraint_count",
            Feature::SemanticReferencesFeedback => "semantic_references_feedback",
            Feature::SemanticHypothesis => "semantic_hypothesis",
            Feature::SemanticReasoning => "semantic_reasoning",
            Feature::SemanticDesignIntent => "semantic_design_intent",
            Feature::SemanticDebugIntent => "semantic_debug_intent",
            Feature::SemanticRepeatedRequest => "semantic_repeated_request",
            Feature::SemanticStructuralCount => "semantic_structural_count",
            Feature::SinceHumanActMs => "since_human_act_ms",
            Feature::UntilHumanActMs => "until_human_act_ms",
            Feature::LastActSameProject => "last_act_same_project",
            Feature::NextActSameProject => "next_act_same_project",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Feature::ALL.into_iter().find(|f| f.as_str() == name)
    }

    pub fn index(self) -> usize {
        Feature::ALL
            .into_iter()
            .position(|f| f == self)
            .expect("closed vocabulary")
    }

    /// Inclusive bounds. A flag feature only ever holds 0 or 1, which keeps a model from reading a
    /// count where a switch was meant.
    pub fn bounds(self) -> (f64, f64) {
        match self {
            Feature::AgentRunActive
            | Feature::TaskLinked
            | Feature::TaskEvaluated
            | Feature::SemanticAvailable
            | Feature::SemanticReferencesFeedback
            | Feature::SemanticHypothesis
            | Feature::SemanticReasoning
            | Feature::SemanticDesignIntent
            | Feature::SemanticDebugIntent
            | Feature::SemanticRepeatedRequest
            | Feature::LastActSameProject
            | Feature::NextActSameProject => (0.0, 1.0),
            Feature::AgentCheckCount
            | Feature::UnknownCheckCount
            | Feature::TaskHumanActionCount
            | Feature::SemanticConstraintCount
            | Feature::SemanticStructuralCount => (0.0, 100_000.0),
            Feature::HumanEditCount
            | Feature::HumanPromptCount
            | Feature::HumanTerminalCount
            | Feature::HumanTestCount
            | Feature::HumanPreviewCount => (0.0, 10_000.0),
            Feature::AgentRunOpCount | Feature::AgentRunRepeatedOpCount => (0.0, 100_000.0),
            Feature::ContextEditCount30s
            | Feature::ContextEditCount2m
            | Feature::ContextEditCount10m => (0.0, 100_000.0),
            Feature::ReportingSourceCount => (0.0, 64.0),
            // Every millisecond feature is a duration inside one segment, and a segment is a day.
            _ => (0.0, MAX_SEGMENT_MS as f64),
        }
    }
}

/// Why a feature has no number. Missing is never a negative label (PRD v4 M27).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissingReason {
    /// The source does not report this at all.
    NotInstrumented,
    /// The adapter or platform cannot observe it.
    SourceUnsupported,
    /// The builder turned the scope off.
    OptedOut,
    /// The context window reaches before the records do.
    OutOfWindow,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FeatureValue {
    Observed(f64),
    Missing(MissingReason),
}

/// The known source kinds. The bitset is a `u64`, so the vocabulary is capped at 64 and closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    Editor,
    Terminal,
    Browser,
    AgentNative,
    Harness,
    WindowFocus,
    Device,
    RemoteSession,
}

impl SourceKind {
    /// Every source kind, in bit order.
    pub const ALL: [SourceKind; 8] = [
        SourceKind::Editor,
        SourceKind::Terminal,
        SourceKind::Browser,
        SourceKind::AgentNative,
        SourceKind::Harness,
        SourceKind::WindowFocus,
        SourceKind::Device,
        SourceKind::RemoteSession,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            SourceKind::Editor => "editor",
            SourceKind::Terminal => "terminal",
            SourceKind::Browser => "browser",
            SourceKind::AgentNative => "agent-native",
            SourceKind::Harness => "harness",
            SourceKind::WindowFocus => "window-focus",
            SourceKind::Device => "device",
            SourceKind::RemoteSession => "remote-session",
        }
    }

    pub fn bit(self) -> u64 {
        1u64 << SourceKind::ALL
            .into_iter()
            .position(|k| k == self)
            .expect("closed vocabulary")
    }

    pub fn from_index(index: u32) -> Option<Self> {
        SourceKind::ALL.get(usize::try_from(index).ok()?).copied()
    }
}

/// Which sources reported. Bits outside the closed vocabulary are refused, never ignored.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SourceCoverage(u64);

impl SourceCoverage {
    pub fn empty() -> Self {
        SourceCoverage(0)
    }

    pub fn from_kinds(kinds: impl IntoIterator<Item = SourceKind>) -> Self {
        SourceCoverage(kinds.into_iter().fold(0, |bits, k| bits | k.bit()))
    }

    /// A bitset that only names known kinds.
    pub fn from_bits(bits: u64) -> Option<Self> {
        let known = SourceKind::ALL
            .into_iter()
            .fold(0u64, |acc, k| acc | k.bit());
        (bits & !known == 0).then_some(SourceCoverage(bits))
    }

    pub fn bits(self) -> u64 {
        self.0
    }

    pub fn contains(self, kind: SourceKind) -> bool {
        self.0 & kind.bit() != 0
    }

    pub fn insert(&mut self, kind: SourceKind) {
        self.0 |= kind.bit();
    }

    pub fn count(self) -> u32 {
        self.0.count_ones()
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The kinds, in vocabulary order. For evidence text and diagnostics only.
    pub fn kinds(self) -> Vec<SourceKind> {
        SourceKind::ALL
            .into_iter()
            .filter(|k| self.contains(*k))
            .collect()
    }
}

/// How much of the segment the records actually cover.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Coverage {
    /// Observed fraction of the segment in parts per million. A true zero means nothing was seen.
    pub observed_ppm: u32,
    pub sources: SourceCoverage,
    /// Runs inside the segment with no observation at all.
    pub gaps: u16,
}

impl Coverage {
    pub fn full(sources: SourceCoverage) -> Self {
        Coverage {
            observed_ppm: crate::estimate::PPM_UNIT,
            sources,
            gaps: 0,
        }
    }

    pub fn none() -> Self {
        Coverage::default()
    }

    /// From milliseconds seen. `observed_ms` above the segment length is clamped, and a zero-length
    /// segment covers nothing rather than dividing by zero.
    pub fn from_milliseconds(
        observed_ms: i64,
        segment_ms: i64,
        sources: SourceCoverage,
        gaps: u16,
    ) -> Self {
        let observed_ppm = if segment_ms <= 0 {
            0
        } else {
            let ratio = i128::from(observed_ms.clamp(0, segment_ms))
                * i128::from(crate::estimate::PPM_UNIT)
                / i128::from(segment_ms);
            ratio.clamp(0, i128::from(crate::estimate::PPM_UNIT)) as u32
        };
        Coverage {
            observed_ppm,
            sources,
            gaps,
        }
    }
}

/// Evidence that decides a segment before any model runs. A model cannot trade these away (7.4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HardGates {
    /// The screen was locked, the machine slept, or tracking was paused.
    pub known_absent: bool,
    /// Independently observed remote activity, the only thing that can speak for a locked device.
    pub remote_activity_linked: bool,
    /// Direct evidence of work on a different project in this same interval.
    pub other_project_active: bool,
    /// Part of the interval was never observed, so inference may not claim it.
    pub unobserved_gap: bool,
}

impl HardGates {
    pub fn none() -> Self {
        HardGates::default()
    }

    pub fn any(self) -> bool {
        self.known_absent || self.other_project_active || self.unobserved_gap
    }
}

/// The numbers a model may read for one segment. Entries stay sorted and unique, so two equal vectors
/// serialize to the same bytes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FeatureVector {
    pub schema_version: u32,
    entries: Vec<(Feature, FeatureValue)>,
}

impl FeatureVector {
    pub fn new(schema_version: u32) -> Self {
        FeatureVector {
            schema_version,
            entries: Vec::new(),
        }
    }

    pub fn observed(mut self, feature: Feature, value: f64) -> Self {
        self.set(feature, FeatureValue::Observed(value));
        self
    }

    pub fn missing(mut self, feature: Feature, reason: MissingReason) -> Self {
        self.set(feature, FeatureValue::Missing(reason));
        self
    }

    /// Replace or insert, keeping the vector ordered by feature index.
    pub fn set(&mut self, feature: Feature, value: FeatureValue) {
        match self
            .entries
            .binary_search_by_key(&feature.index(), |&(f, _)| f.index())
        {
            Ok(at) => self.entries[at] = (feature, value),
            Err(at) => self.entries.insert(at, (feature, value)),
        }
    }

    pub fn value(&self, feature: Feature) -> Option<f64> {
        match self.get(feature) {
            Some(FeatureValue::Observed(v)) => Some(v),
            _ => None,
        }
    }

    pub fn get(&self, feature: Feature) -> Option<FeatureValue> {
        self.entries
            .binary_search_by_key(&feature.index(), |&(f, _)| f.index())
            .ok()
            .map(|at| self.entries[at].1)
    }

    pub fn is_missing(&self, feature: Feature) -> bool {
        matches!(self.get(feature), Some(FeatureValue::Missing(_)))
    }

    /// A feature the vector says nothing about at all, which differs from a recorded missing flag.
    pub fn is_absent(&self, feature: Feature) -> bool {
        self.get(feature).is_none()
    }

    pub fn entries(&self) -> &[(Feature, FeatureValue)] {
        &self.entries
    }

    pub fn present_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|(_, v)| matches!(v, FeatureValue::Observed(_)))
            .count()
    }

    pub fn missing_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|(_, v)| matches!(v, FeatureValue::Missing(_)))
            .count()
    }

    /// Reject a value the vocabulary does not define. Used when reading a feature vector from JSON.
    pub fn feature_name_is_known(name: &str) -> bool {
        Feature::from_name(name).is_some()
    }

    pub fn validate(&self, allowed: &FeatureSchema) -> Result<(), SegmentError> {
        if self.schema_version != allowed.version {
            return Err(SegmentError::SchemaVersion {
                expected: allowed.version,
                found: self.schema_version,
            });
        }
        for (feature, value) in &self.entries {
            if !allowed.allows(*feature) {
                return Err(SegmentError::FeatureNotAllowed(feature.as_str()));
            }
            match value {
                FeatureValue::Observed(v) if !v.is_finite() => {
                    return Err(SegmentError::NotFinite(feature.as_str()));
                }
                FeatureValue::Observed(v) => {
                    let (low, high) = feature.bounds();
                    if *v < low || *v > high || *v > MAX_FEATURE_VALUE {
                        return Err(SegmentError::FeatureOutOfRange(feature.as_str()));
                    }
                }
                FeatureValue::Missing(_) => {}
            }
        }
        Ok(())
    }
}

/// The features one release was built with, and the digest of that list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeatureSchema {
    pub version: u32,
    features: Vec<Feature>,
}

impl FeatureSchema {
    /// The schema the crate ships with: the whole closed vocabulary.
    pub fn current() -> Self {
        FeatureSchema {
            version: FEATURE_SCHEMA_VERSION,
            features: Feature::ALL.to_vec(),
        }
    }

    pub fn new(version: u32, features: Vec<Feature>) -> Result<Self, SegmentError> {
        if version == 0 {
            return Err(SegmentError::SchemaVersion {
                expected: 1,
                found: version,
            });
        }
        let mut sorted = features.clone();
        sorted.sort_by_key(|f| f.index());
        if let Some(duplicate) = sorted.windows(2).find(|w| w[0] == w[1]) {
            return Err(SegmentError::DuplicateFeature(duplicate[0].as_str()));
        }
        if sorted.is_empty() {
            return Err(SegmentError::FeatureNotAllowed("none"));
        }
        Ok(FeatureSchema {
            version,
            features: sorted,
        })
    }

    pub fn allows(&self, feature: Feature) -> bool {
        self.features.contains(&feature)
    }

    pub fn features(&self) -> &[Feature] {
        &self.features
    }

    /// Feature order, for a model that reads numbers by index.
    pub fn index_of(&self, feature: Feature) -> Option<usize> {
        self.features.iter().position(|f| *f == feature)
    }

    /// Freezes the vocabulary: version, names and bounds, in that order.
    pub fn digest(&self) -> Digest {
        let mut builder = DigestBuilder::new();
        builder.text("feature-schema", &format!("v{}", self.version));
        for feature in &self.features {
            builder.text(feature.as_str(), &format!("{:?}", feature.bounds()));
        }
        builder.finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SegmentError {
    Empty(&'static str),
    TimeOrder,
    TooLong,
    ProjectMissing,
    SchemaVersion { expected: u32, found: u32 },
    FeatureNotAllowed(&'static str),
    DuplicateFeature(&'static str),
    FeatureOutOfRange(&'static str),
    NotFinite(&'static str),
    CoverageOutOfRange,
}

impl fmt::Display for SegmentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SegmentError::Empty(field) => write!(f, "{field} is missing"),
            SegmentError::TimeOrder => f.write_str("a segment must end after it starts"),
            SegmentError::TooLong => f.write_str("a segment is longer than a day"),
            SegmentError::ProjectMissing => f.write_str("a segment needs a project"),
            SegmentError::SchemaVersion { expected, found } => {
                write!(
                    f,
                    "features use schema {found}, the release expects {expected}"
                )
            }
            SegmentError::FeatureNotAllowed(name) => {
                write!(f, "the feature {name:?} is not in this release's schema")
            }
            SegmentError::DuplicateFeature(name) => {
                write!(f, "the feature {name:?} is listed twice")
            }
            SegmentError::FeatureOutOfRange(name) => {
                write!(f, "the feature {name:?} holds a value outside its bounds")
            }
            SegmentError::NotFinite(name) => {
                write!(f, "the feature {name:?} is not a finite number")
            }
            SegmentError::CoverageOutOfRange => {
                f.write_str("coverage must be within one million ppm")
            }
        }
    }
}

impl std::error::Error for SegmentError {}

/// One elementary segment, as the model sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct SegmentInput {
    pub start_ms: i64,
    pub end_ms: i64,
    pub project: Uuid,
    pub features: FeatureVector,
    pub coverage: Coverage,
    pub gates: HardGates,
    /// A task or run link, as it arrived in an event envelope. None means no link, not a bad link.
    pub task_link: Option<Opaque>,
    /// How much of the segment an agent was observed executing (waits, stalls and repeats excluded), in ppm.
    /// Delegated credit can never exceed it, and a known absence does not erase it.
    pub execution_ppm: u32,
    /// How much of the segment lies close enough to something the person did that their engagement may be inferred
    /// there, in ppm. It is permission to estimate, never observation: `coverage` stays what was actually seen.
    pub admissible_ppm: u32,
}

impl SegmentInput {
    pub fn new(start_ms: i64, end_ms: i64, project: Uuid) -> Self {
        SegmentInput {
            start_ms,
            end_ms,
            project,
            features: FeatureVector::new(FEATURE_SCHEMA_VERSION),
            coverage: Coverage::none(),
            gates: HardGates::none(),
            task_link: None,
            execution_ppm: 0,
            admissible_ppm: 0,
        }
    }

    pub fn duration_ms(&self) -> i64 {
        self.end_ms.saturating_sub(self.start_ms).max(0)
    }

    /// Observed milliseconds, from coverage.
    pub fn observed_ms(&self) -> i64 {
        crate::estimate::scale_milliseconds(self.duration_ms(), self.coverage.observed_ppm)
    }

    pub fn validate(&self, schema: &FeatureSchema) -> Result<(), SegmentError> {
        if self.start_ms == i64::MIN || self.end_ms == i64::MIN {
            return Err(SegmentError::Empty("time"));
        }
        if self.end_ms <= self.start_ms {
            return Err(SegmentError::TimeOrder);
        }
        if self.duration_ms() > MAX_SEGMENT_MS {
            return Err(SegmentError::TooLong);
        }
        if self.project.is_nil() {
            return Err(SegmentError::ProjectMissing);
        }
        if self.coverage.observed_ppm > crate::estimate::PPM_UNIT {
            return Err(SegmentError::CoverageOutOfRange);
        }
        self.features.validate(schema)
    }

    /// Builders, so a test reads as one sentence.
    pub fn with_end(mut self, end_ms: i64) -> Self {
        self.end_ms = end_ms;
        self
    }

    pub fn with_feature(mut self, feature: Feature, value: f64) -> Self {
        self.features.set(feature, FeatureValue::Observed(value));
        self
    }

    pub fn with_missing(mut self, feature: Feature, reason: MissingReason) -> Self {
        self.features.set(feature, FeatureValue::Missing(reason));
        self
    }

    pub fn with_schema_version(mut self, version: u32) -> Self {
        self.features.schema_version = version;
        self
    }

    pub fn with_coverage(mut self, coverage: Coverage) -> Self {
        self.coverage = coverage;
        self
    }

    pub fn with_full_coverage(mut self, sources: &[SourceKind]) -> Self {
        self.coverage = Coverage::full(SourceCoverage::from_kinds(sources.iter().copied()));
        self
    }

    pub fn with_gates(mut self, gates: HardGates) -> Self {
        self.gates = gates;
        self
    }

    /// The most of the segment an estimate may claim: what was observed, or what may be inferred.
    pub fn supported_ppm(&self) -> u32 {
        self.coverage.observed_ppm.max(self.admissible_ppm)
    }

    /// [`supported_ppm`](Self::supported_ppm) as milliseconds of this segment.
    pub fn supported_ms(&self) -> i64 {
        crate::estimate::scale_milliseconds(self.duration_ms(), self.supported_ppm())
    }

    pub fn with_admissible_ms(mut self, admissible_ms: i64) -> Self {
        let span = self.duration_ms();
        self.admissible_ppm =
            Coverage::from_milliseconds(admissible_ms, span, SourceCoverage::default(), 0)
                .observed_ppm;
        self
    }

    pub fn with_execution_ms(mut self, executing_ms: i64) -> Self {
        let span = self.duration_ms();
        self.execution_ppm =
            Coverage::from_milliseconds(executing_ms, span, SourceCoverage::default(), 0)
                .observed_ppm;
        self
    }

    pub fn with_task_link(mut self, link: &str) -> Self {
        self.task_link = Some(
            Opaque::new(link).expect("a task link is an opaque identifier from an event envelope"),
        );
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> Uuid {
        Uuid::from_u128(7)
    }

    #[test]
    fn feature_names_and_indexes_are_a_closed_vocabulary() {
        assert_eq!(Feature::ALL.len(), 38);
        assert_eq!(
            Feature::ALL.len(),
            Feature::ALL
                .iter()
                .map(|f| f.index())
                .collect::<std::collections::BTreeSet<usize>>()
                .len(),
            "indexes are unique"
        );
        assert_eq!(Feature::HumanTestCount.index(), 3);
        for feature in Feature::ALL {
            assert_eq!(Feature::from_name(feature.as_str()), Some(feature));
            let (low, high) = feature.bounds();
            assert!(low <= high, "{feature:?} bounds");
            assert!(high <= MAX_FEATURE_VALUE, "{feature:?} bound");
        }
        assert_eq!(Feature::from_name("raw_prompt"), None);
        assert_eq!(Feature::from_name(""), None);
        assert_eq!(Feature::AgentRunActive.bounds(), (0.0, 1.0));
    }

    #[test]
    fn a_vector_stays_sorted_and_unique() {
        let vector = FeatureVector::new(FEATURE_SCHEMA_VERSION)
            .observed(Feature::QuietGapMs, 1500.0)
            .observed(Feature::HumanEditCount, 3.0)
            .observed(Feature::HumanEditCount, 4.0)
            .missing(Feature::FocusProjectMs, MissingReason::SourceUnsupported);
        let names: Vec<&str> = vector.entries().iter().map(|(f, _)| f.as_str()).collect();
        assert_eq!(
            names,
            vec!["human_edit_count", "focus_project_ms", "quiet_gap_ms"],
            "entries follow feature index order, not insertion order"
        );
        assert_eq!(vector.value(Feature::HumanEditCount), Some(4.0));
        assert!(vector.is_missing(Feature::FocusProjectMs));
        assert!(vector.is_absent(Feature::TaskLinked));
        assert_eq!(vector.present_count(), 2);
        assert_eq!(vector.missing_count(), 1);
    }

    #[test]
    fn validation_refuses_values_the_vocabulary_cannot_hold() {
        let schema = FeatureSchema::current();
        let good = SegmentInput::new(0, 1000, project());
        good.validate(&schema)
            .expect("an empty segment is still a segment");
        assert_eq!(
            good.clone().with_end(-1).validate(&schema),
            Err(SegmentError::TimeOrder)
        );
        assert_eq!(
            SegmentInput::new(0, MAX_SEGMENT_MS + 1, project()).validate(&schema),
            Err(SegmentError::TooLong)
        );
        assert_eq!(
            SegmentInput::new(0, 1000, Uuid::nil()).validate(&schema),
            Err(SegmentError::ProjectMissing)
        );

        let nan =
            SegmentInput::new(0, 1000, project()).with_feature(Feature::InteractionGapMs, f64::NAN);
        assert_eq!(
            nan.validate(&schema),
            Err(SegmentError::NotFinite("interaction_gap_ms"))
        );
        let huge =
            SegmentInput::new(0, 1000, project()).with_feature(Feature::HumanEditCount, 1e12);
        assert_eq!(
            huge.validate(&schema),
            Err(SegmentError::FeatureOutOfRange("human_edit_count"))
        );
        let wrong_schema = SegmentInput::new(0, 1000, project())
            .with_feature(Feature::HumanEditCount, 1.0)
            .with_schema_version(FEATURE_SCHEMA_VERSION + 1);
        assert_eq!(
            wrong_schema.validate(&schema),
            Err(SegmentError::SchemaVersion {
                expected: FEATURE_SCHEMA_VERSION,
                found: FEATURE_SCHEMA_VERSION + 1
            })
        );
    }

    #[test]
    fn a_narrower_schema_rejects_features_it_does_not_declare() {
        let schema = FeatureSchema::new(
            FEATURE_SCHEMA_VERSION,
            vec![Feature::HumanEditCount, Feature::AgentRunActive],
        )
        .unwrap();
        let vector = FeatureVector::new(FEATURE_SCHEMA_VERSION).observed(Feature::QuietGapMs, 1.0);
        let input = SegmentInput {
            features: vector,
            ..SegmentInput::new(0, 1000, project())
        };
        assert_eq!(
            input.validate(&schema),
            Err(SegmentError::FeatureNotAllowed("quiet_gap_ms"))
        );
    }

    #[test]
    fn coverage_is_a_fraction_and_a_known_bitset() {
        let sources = SourceCoverage::from_kinds([SourceKind::Editor, SourceKind::AgentNative]);
        assert_eq!(sources.count(), 2);
        assert!(sources.contains(SourceKind::Editor));
        assert!(!sources.contains(SourceKind::Browser));
        assert_eq!(SourceCoverage::from_bits(sources.bits()), Some(sources));
        // A bit that names no source is refused rather than quietly dropped.
        assert_eq!(SourceCoverage::from_bits(1 << 63), None);
        assert_eq!(
            Coverage::from_milliseconds(500, 1000, sources, 1).observed_ppm,
            500_000
        );
        assert_eq!(
            Coverage::from_milliseconds(2000, 1000, sources, 0).observed_ppm,
            1_000_000,
            "clamped"
        );
        assert_eq!(
            Coverage::from_milliseconds(1000, 0, sources, 0).observed_ppm,
            0,
            "no length, no coverage"
        );
        assert_eq!(sources.kinds().len(), 2);
    }

    #[test]
    fn a_schema_digest_freezes_the_vocabulary() {
        let wide = FeatureSchema::current();
        let narrow = FeatureSchema::new(
            FEATURE_SCHEMA_VERSION,
            vec![Feature::HumanEditCount, Feature::AgentRunActive],
        )
        .unwrap();
        assert_eq!(wide.digest(), FeatureSchema::current().digest());
        assert_ne!(wide.digest(), narrow.digest());
        assert_ne!(
            narrow.digest(),
            FeatureSchema::new(
                FEATURE_SCHEMA_VERSION + 1,
                vec![Feature::HumanEditCount, Feature::AgentRunActive]
            )
            .unwrap()
            .digest()
        );
        assert_eq!(
            FeatureSchema::new(
                FEATURE_SCHEMA_VERSION,
                vec![
                    Feature::HumanEditCount,
                    Feature::HumanEditCount,
                    Feature::AgentRunActive
                ]
            )
            .unwrap_err(),
            SegmentError::DuplicateFeature("human_edit_count")
        );
    }
}
