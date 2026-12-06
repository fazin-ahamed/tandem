// SPDX-License-Identifier: AGPL-3.0-only
//! Feature record schema v2 (PRD §5.3): a closed-vocabulary description of one prompt or one diff,
//! written on the device by a named extractor. Raw text never enters it. Every label is a fixed
//! enum, every number is a bounded integer or a quantized confidence, unknown fields are rejected
//! on decode, and [`FeatureRecord::validate`] rejects the rest: oversized arrays, arbitrary
//! strings, invalid enum values, contradictory flags and non-integer numbers.
//!
//! The event envelope stays at version 1. A record travels as the payload of a `feature.record`
//! event, so it inherits the envelope's idempotency, digest and project checks.

use crate::payload::Bucket;
use crate::text::{Opaque, Slug};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use uuid::Uuid;

/// Version of this record contract. Bump it when a field changes meaning, not when one is added.
pub const RECORD_SCHEMA_VERSION: u32 = 2;
/// Version of the `features` block.
pub const FEATURE_SCHEMA_VERSION: u32 = 1;

/// Array bounds. A record is a fixed-size object on the wire, so every list has a cap.
pub const MAX_SOURCE_EVENTS: usize = 16;
pub const MAX_INTENTS: usize = 4;
pub const MAX_PROVENANCE: usize = 6;
pub const MAX_EVALUATIONS: usize = 4;
pub const MAX_STRUCTURAL: usize = 10;
pub const MAX_INVESTIGATIONS: usize = 4;
pub const MAX_RELEVANCE: usize = 6;
pub const MAX_CONTINUITY: usize = 4;
pub const MAX_MISSING: usize = 12;
pub const MAX_CAPABILITIES: usize = 16;
pub const MAX_CONSTRAINTS: u8 = 64;

/// The longest timestamp a record may claim: 1 January 2100, same ceiling as the envelope.
const MAX_TIME_MS: i64 = 4_102_444_800_000;

/// Constraint counts to a bucket, so a number cannot be graded on the wire.
pub fn bucket_of_count(count: u32) -> Bucket {
    match count {
        0 => Bucket::Xs,
        1..=2 => Bucket::S,
        3..=5 => Bucket::M,
        6..=10 => Bucket::L,
        _ => Bucket::Xl,
    }
}

/// Which local extractor wrote the record. Fixed pattern: `local-intent-v1`. A lowercase name of
/// `[a-z0-9._-]` ending in a `-v<digits>` version marker, so a free-form string is not a valid id.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct ExtractorId(String);

impl ExtractorId {
    pub fn new(value: impl Into<String>) -> Option<Self> {
        let value = value.into();
        let (name, version) = value.rsplit_once('-')?;
        let digits = version.strip_prefix('v')?;
        let named = name.len() >= 2
            && name.len() <= 26
            && name.starts_with(|c: char| c.is_ascii_lowercase())
            && name.chars().all(|c| {
                c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-')
            });
        let versioned = !digits.is_empty()
            && digits.len() <= 3
            && !digits.starts_with('0')
            && digits.chars().all(|c| c.is_ascii_digit());
        (named && versioned).then(|| ExtractorId(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for ExtractorId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Self::new(value).ok_or_else(|| serde::de::Error::custom("extractor id pattern not allowed"))
    }
}

impl fmt::Display for ExtractorId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Content digest of the extractor build that wrote the record, always `sha256:<64 lowercase hex>`.
/// It is part of every frozen release, so a record can be traced to one exact extractor.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct ExtractorDigest(String);

impl ExtractorDigest {
    pub fn new(value: impl Into<String>) -> Option<Self> {
        let value = value.into();
        let hex = value.strip_prefix("sha256:")?;
        (hex.len() == 64
            && hex
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()))
        .then(|| ExtractorDigest(value))
    }

    pub fn of(bytes: &[u8]) -> Self {
        Self::from(Sha256::digest(bytes).as_slice())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&[u8]> for ExtractorDigest {
    fn from(bytes: &[u8]) -> Self {
        let mut hex = String::with_capacity(64);
        for byte in bytes {
            use std::fmt::Write as _;
            let _ = write!(hex, "{byte:02x}");
        }
        // 32 bytes always produce a valid digest string.
        ExtractorDigest::new(format!("sha256:{hex}")).expect("32 hex bytes are a digest")
    }
}

impl<'de> Deserialize<'de> for ExtractorDigest {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Self::new(value)
            .ok_or_else(|| serde::de::Error::custom("extractor digest pattern not allowed"))
    }
}

impl fmt::Display for ExtractorDigest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// How far the observations support a label, quantized to eighths of a thousand. It is never a
/// claim that the label is true, and it is never a trust score about a person.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Confidence(u16);

impl Confidence {
    pub const STEP: u16 = 125;
    pub const MAX: u16 = 1_000;
    pub const NONE: Self = Confidence(0);
    pub const LOW: Self = Confidence(250);
    pub const MEDIUM: Self = Confidence(500);
    pub const HIGH: Self = Confidence(750);
    pub const FULL: Self = Confidence(1_000);

    /// Only a quantized level can exist, so a caller cannot put an unbounded number on the wire.
    pub const fn new(ppm: u16) -> Option<Self> {
        if ppm <= Self::MAX && ppm % Self::STEP == 0 {
            Some(Confidence(ppm))
        } else {
            None
        }
    }

    /// Nearest allowed level to `numerator / denominator`. Integer arithmetic only, so the same
    /// input gives the same level on every machine.
    pub fn quantize(numerator: u32, denominator: u32) -> Self {
        if denominator == 0 {
            return Self::NONE;
        }
        let ppm =
            (u64::from(numerator) * 1_000 + u64::from(Self::STEP / 2)) / u64::from(denominator);
        let ppm = ppm.min(u64::from(Self::MAX)) as u32;
        let steps = ((ppm + u32::from(Self::STEP / 2)) / u32::from(Self::STEP)).min(8);
        Self::new((steps * u32::from(Self::STEP)) as u16).expect("a step multiple is always valid")
    }

    pub const fn ppm(self) -> u16 {
        self.0
    }

    pub const fn is_none(self) -> bool {
        self.0 == 0
    }
}

impl Default for Confidence {
    fn default() -> Self {
        Self::NONE
    }
}

impl Serialize for Confidence {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u16(self.0)
    }
}

impl<'de> Deserialize<'de> for Confidence {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // Reading as u16 first means a float, a string or an out-of-range number is rejected here
        // rather than rounded into a value.
        let value = u16::deserialize(deserializer)?;
        Self::new(value)
            .ok_or_else(|| serde::de::Error::custom("confidence is not a quantized level"))
    }
}

/// The floor of every count bucket, so a record that measured nothing says zero and not "unknown".
impl Default for Bucket {
    fn default() -> Self {
        Bucket::Xs
    }
}

/// A label that can appear in a set. No default: an absent set is empty, which is its own answer.
macro_rules! labels {
    ($(#[$doc:meta])* $name:ident { $($(#[$rest:meta])* $variant:ident),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($(#[$rest])* $variant),+ }
    };
}

/// A label that stands alone in a field, so it needs an "I do not know" value to default to. List
/// that value first.
macro_rules! states {
    ($(#[$doc:meta])* $name:ident {
        $(#[$head:meta])* $default:ident, $($(#[$rest:meta])* $variant:ident),+ $(,)?
    }) => {
        $(#[$doc])*
        #[derive(
            Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
        )]
        #[serde(rename_all = "snake_case")]
        pub enum $name {
            $(#[$head])*
            #[default]
            $default,
            $($(#[$rest])* $variant),+
        }
    };
}

labels!(Intent {
    Plan,
    Implement,
    Debug,
    Explain,
    Compare,
    Test,
    Revise,
    Learn,
    Other
});
states!(Specificity {
    /// Not derivable, or the comparison was unavailable.
    Unknown,
    /// The prompt pointed at a component or check Tandem already has an opaque id for.
    Referenced,
    /// No known component was named. This says nothing about quality.
    Generic,
    /// The same request text was seen before in this project.
    Repeated
});
states!(SimilarityBucket {
    /// Not compared. Never read as "different work".
    Unknown,
    Distinct,
    Similar,
    /// Same text again. A provenance observation, not a verdict about the person.
    Repeat
});
labels!(Provenance {
    /// Composition time was measured on the device.
    MeasuredComposition,
    /// The harness said it wrote the text itself.
    SourceReportedGenerated,
    /// Keystroke or edit activity in the input box corroborated human composition.
    LocalInputCorroboration,
    /// The text arrived in one step from outside the input box.
    PasteObserved,
    /// Near-identical text was sent before.
    RepetitionObserved,
    Unknown
});
labels!(EvaluationKind {
    InspectedChange,
    ReferencedComponent,
    RanTest,
    UsedPreview,
    Accepted,
    Rejected,
    Revised
});
labels!(StructuralChange {
    SourceAdded,
    SourceModified,
    SourceRemoved,
    TestChanged,
    DocsChanged,
    ConfigChanged,
    DependencyChanged,
    AssetChanged,
    DesignChanged,
    /// A path whose category none of the rules above reach. A gap in the rules, not a claim.
    Other
});
labels!(RevertIndicator {
    /// Lines went in and the same amount came out, so the net change is zero.
    NetZeroChange,
    /// A file's content was changed and changed back within the same diff.
    ContentRestored,
    /// A whole file was dropped.
    FileRemoved
});
labels!(InvestigationSignal {
    AlternativeChange,
    ApproachChange,
    CheckTransition,
    ExperimentVariation
});
labels!(RelevanceSignal {
    TaskLinkedRead,
    TaskLinkedEdit,
    TaskLinkedOperation,
    OperationProgress,
    OperationWait,
    VerifiedArtifact
});
labels!(ContinuitySignal {
    ResourceOverlap,
    ObjectiveEdge,
    RevisionRelation
});
labels!(SourceGroup {
    HarnessLocal,
    EditorExtension,
    LocalDaemon,
    Hook,
    ProviderShared,
    OsSensor,
    Other
});
labels!(TaskLinkBasis {
    Native,
    ExplicitMapping,
    Inferred,
    Witness,
    Unknown
});
states!(EvidenceOrigin {
    Unknown,
    LocalAdapter,
    NativeHook,
    ProviderLog,
    DeviceObserver,
    UserReport
});
states!(EvidenceMode {
    Unknown,
    Observed,
    Inferred
});
states!(ClockQuality {
    /// Not reported by the adapter.
    Unknown,
    /// Reconciled against a server clock.
    Synchronized,
    /// Device wall clock, uncorrected.
    Local,
    /// Only a monotonic offset is known.
    Monotonic
});
labels!(MissingField {
    CompositionMs,
    Intent,
    ConstraintCount,
    Specificity,
    Similarity,
    Provenance,
    Evaluation,
    StructuralChange,
    Investigation,
    ExecutionRelevance,
    Continuity,
    ClockQuality
});

/// Why an objective id is attached to this record. `basis` keeps a native link apart from a guess.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskLink {
    pub id: Opaque,
    pub basis: TaskLinkBasis,
}

/// Where the record came from and how good its clock was. Correlated features share a source
/// group, so two reports of one event are recognisable and do not add credibility.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    #[serde(default)]
    pub origin: EvidenceOrigin,
    #[serde(default)]
    pub mode: EvidenceMode,
    #[serde(default)]
    pub clock: ClockQuality,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capabilities: Vec<Slug>,
}

/// The derived labels. Each family has its own confidence, so a strong structural signal cannot
/// prop up a guessed intent.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Features {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub intent: Vec<Intent>,
    #[serde(default)]
    pub intent_confidence: Confidence,
    #[serde(default)]
    pub constraint_count: u8,
    #[serde(default)]
    pub constraint_bucket: Bucket,
    #[serde(default)]
    pub references_feedback: bool,
    #[serde(default)]
    pub has_hypothesis: bool,
    #[serde(default)]
    pub has_reasoning: bool,
    #[serde(default)]
    pub specificity: Specificity,
    #[serde(default)]
    pub similarity_bucket: SimilarityBucket,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub provenance: Vec<Provenance>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evaluation: Vec<EvaluationKind>,
    #[serde(default)]
    pub evaluation_confidence: Confidence,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub structural: Vec<StructuralChange>,
    #[serde(default)]
    pub structural_confidence: Confidence,
    /// Whether a dependency manifest moved. A flag, never a file name.
    #[serde(default)]
    pub dependency_changed: bool,
    /// Added and removed line counts, as buckets only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added_bucket: Option<Bucket>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed_bucket: Option<Bucket>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revert: Option<RevertIndicator>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub investigation: Vec<InvestigationSignal>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub execution_relevance: Vec<RelevanceSignal>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub continuity: Vec<ContinuitySignal>,
    #[serde(default)]
    pub evidence: Evidence,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeatureRecord {
    pub schema_version: u32,
    pub feature_schema_version: u32,
    pub extractor_id: ExtractorId,
    pub extractor_digest: ExtractorDigest,
    /// The event this record describes. It must match the envelope's own id.
    pub event_id: Uuid,
    pub project_id: Uuid,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_event_ids: Vec<Opaque>,
    pub source_group: SourceGroup,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_link: Option<TaskLink>,
    pub features: Features,
    /// Closed names for what the extractor could not derive. Absence is recorded, never guessed at.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<MissingField>,
    pub observed_at_ms: i64,
}

/// Why a record was refused. Every case is a schema violation, not an opinion about the work.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RecordError {
    #[error("record schema version {0} is not supported")]
    Schema(u32),
    #[error("features schema version {0} is not supported")]
    FeatureSchema(u32),
    #[error("observed time out of range")]
    Time,
    #[error("{field} holds more than {max} items")]
    TooManyItems { field: &'static str, max: usize },
    #[error("{field} repeats a label")]
    RepeatedLabel { field: &'static str },
    #[error("{field} is both missing and claimed")]
    Contradiction { field: &'static str },
    #[error("{field} carries labels with no confidence")]
    ConfidenceRequired { field: &'static str },
    #[error("constraint count {0} is above the cap")]
    ConstraintCount(u8),
    #[error("constraint bucket does not match the constraint count")]
    ConstraintBucket,
}

impl FeatureRecord {
    /// Put every label set in enum order. A producer may list labels in any order; once normalized,
    /// equal records are equal bytes, which is what makes a replayed event digest stable.
    pub fn normalize(&mut self) {
        fn order<T: Ord>(values: &mut Vec<T>) {
            values.sort_unstable();
        }
        order(&mut self.source_event_ids);
        order(&mut self.missing);
        let f = &mut self.features;
        order(&mut f.intent);
        order(&mut f.provenance);
        order(&mut f.evaluation);
        order(&mut f.structural);
        order(&mut f.investigation);
        order(&mut f.execution_relevance);
        order(&mut f.continuity);
        order(&mut f.evidence.capabilities);
    }

    /// Rejects anything the schema does not allow: wrong versions, oversized or repeated labels,
    /// a label claimed in the same breath as its missing flag, a bucket that disagrees with its
    /// count, and positive labels with no confidence behind them.
    ///
    /// Unknown fields, arbitrary strings, invalid enum values and non-integer numbers are refused
    /// earlier, during decoding: every struct is `deny_unknown_fields`, every list element is a
    /// closed enum or a bounded new string type, and every number is a fixed-width integer.
    pub fn validate(&self) -> Result<(), RecordError> {
        if self.schema_version != RECORD_SCHEMA_VERSION {
            return Err(RecordError::Schema(self.schema_version));
        }
        if self.feature_schema_version != FEATURE_SCHEMA_VERSION {
            return Err(RecordError::FeatureSchema(self.feature_schema_version));
        }
        if !(0..=MAX_TIME_MS).contains(&self.observed_at_ms) {
            return Err(RecordError::Time);
        }
        let f = &self.features;
        label_set(
            &self.source_event_ids,
            "source_event_ids",
            MAX_SOURCE_EVENTS,
        )?;
        label_set(&f.intent, "intent", MAX_INTENTS)?;
        label_set(&f.provenance, "provenance", MAX_PROVENANCE)?;
        label_set(&f.evaluation, "evaluation", MAX_EVALUATIONS)?;
        label_set(&f.structural, "structural", MAX_STRUCTURAL)?;
        label_set(&f.investigation, "investigation", MAX_INVESTIGATIONS)?;
        label_set(&f.execution_relevance, "execution_relevance", MAX_RELEVANCE)?;
        label_set(&f.continuity, "continuity", MAX_CONTINUITY)?;
        label_set(&self.missing, "missing", MAX_MISSING)?;
        label_set(&f.evidence.capabilities, "capabilities", MAX_CAPABILITIES)?;

        if f.constraint_count > MAX_CONSTRAINTS {
            return Err(RecordError::ConstraintCount(f.constraint_count));
        }
        if f.constraint_bucket != bucket_of_count(u32::from(f.constraint_count)) {
            return Err(RecordError::ConstraintBucket);
        }
        for (labels, confidence, field) in [
            (f.intent.len(), f.intent_confidence, "intent"),
            (f.evaluation.len(), f.evaluation_confidence, "evaluation"),
            (f.structural.len(), f.structural_confidence, "structural"),
        ] {
            if labels > 0 && confidence.is_none() {
                return Err(RecordError::ConfidenceRequired { field });
            }
        }

        let missing = |field: MissingField| self.missing.contains(&field);
        if missing(MissingField::Intent) && !f.intent.is_empty() {
            return Err(RecordError::Contradiction { field: "intent" });
        }
        if missing(MissingField::Provenance) && !f.provenance.is_empty() {
            return Err(RecordError::Contradiction {
                field: "provenance",
            });
        }
        if missing(MissingField::CompositionMs)
            && f.provenance.contains(&Provenance::MeasuredComposition)
        {
            return Err(RecordError::Contradiction {
                field: "composition_ms",
            });
        }
        if missing(MissingField::Evaluation) && !f.evaluation.is_empty() {
            return Err(RecordError::Contradiction {
                field: "evaluation",
            });
        }
        if missing(MissingField::Similarity) && f.similarity_bucket != SimilarityBucket::Unknown {
            return Err(RecordError::Contradiction {
                field: "similarity",
            });
        }
        if missing(MissingField::Continuity) && !f.continuity.is_empty() {
            return Err(RecordError::Contradiction {
                field: "continuity",
            });
        }
        if missing(MissingField::Investigation) && !f.investigation.is_empty() {
            return Err(RecordError::Contradiction {
                field: "investigation",
            });
        }
        if missing(MissingField::ExecutionRelevance) && !f.execution_relevance.is_empty() {
            return Err(RecordError::Contradiction {
                field: "execution_relevance",
            });
        }
        if missing(MissingField::StructuralChange)
            && (!f.structural.is_empty()
                || f.dependency_changed
                || f.revert.is_some()
                || f.added_bucket.is_some()
                || f.removed_bucket.is_some())
        {
            return Err(RecordError::Contradiction {
                field: "structural",
            });
        }
        if missing(MissingField::ConstraintCount) && f.constraint_count > 0 {
            return Err(RecordError::Contradiction {
                field: "constraint_count",
            });
        }
        if missing(MissingField::ClockQuality) && f.evidence.clock != ClockQuality::Unknown {
            return Err(RecordError::Contradiction {
                field: "clock_quality",
            });
        }
        Ok(())
    }

    /// Stable identity of the record's contents. Replaying one event gives the same digest.
    pub fn digest(&self) -> [u8; 32] {
        Sha256::digest(self.canonical().as_bytes()).into()
    }

    pub fn canonical(&self) -> String {
        serde_json::to_value(self)
            .expect("a record always serializes")
            .to_string()
    }
}

/// A label set is bounded and holds each label once. Two reports of one label would otherwise read
/// as two pieces of evidence.
fn label_set<T: Ord>(values: &[T], field: &'static str, max: usize) -> Result<(), RecordError> {
    if values.len() > max {
        return Err(RecordError::TooManyItems { field, max });
    }
    let mut seen: Vec<&T> = values.iter().collect();
    seen.sort_unstable();
    if seen.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(RecordError::RepeatedLabel { field });
    }
    Ok(())
}
