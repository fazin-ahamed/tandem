// SPDX-License-Identifier: AGPL-3.0-only
//! Feature extraction and the evidence graph (PRD §4.1, §4.2, §5.2, §5.3, §6.1).
//!
//! The crate is pure: no database, no network, no model runtime, no clock of its own. Checked events
//! go in, closed records come out. Every path is deterministic, so replaying the same events builds
//! the same graph with the same ids.
//!
//! Text is transient by construction. [`extract`] reads prompt and diff text only to choose members
//! of a closed vocabulary; what a record returns is ids, times, buckets and enum labels, never words
//! from the input. The tests assert that directly instead of trusting the intent.
//!
//! ```text
//! events ──► observe   normalized observations, one canonical order
//!              ├──────► segment   non-overlapping work segments, multiscale windows
//!              └──────► graph    objectives built from hard and soft evidence
//! text ──────► extract  feature records: prompt intent, diff structure
//! ```

pub mod extract;
pub mod graph;
pub mod observe;
pub mod record;
pub mod segment;

pub use extract::{
    ComponentRef, DiffContext, DraftSource, FeatureDraft, PromptContext, diff_features,
    diff_rules_digest, extract_diff_features, extract_prompt_features, prompt_features,
    prompt_rules_digest,
};
pub use graph::{
    DEFAULT_HORIZON_MS, DEFAULT_MAX_DEGREE, Edge, EdgeBasis, EdgeModel, Graph, GraphOptions, Node,
    NodeKind, NodeRef, Objective, ObjectiveGap, ObjectiveId, Veto, build_graph, build_graph_online,
};
pub use observe::{Boundary, ObsKind, Observation, Trace, human_initiated, source_group_of};
pub use record::RecordContext;
pub use record::{
    DIFF_EXTRACTOR_ID, FEATURE_SCHEMA_VERSION, PROMPT_EXTRACTOR_ID, RECORD_SCHEMA_VERSION,
    diff_extractor_id, prompt_extractor_id,
};
pub use segment::{
    DEFAULT_MAX_STRIDE_MS, DEFAULT_SCALES_MS, Gap, Segment, SegmentOptions, SourceCoverage,
    WindowFeatures, segment_finalized, segment_online,
};

// The record contract lives with the event envelope, because a record travels as an event payload.
pub use tandem_events::feature::{
    ClockQuality, Confidence, ContinuitySignal, EvaluationKind, Evidence, EvidenceMode,
    EvidenceOrigin, ExtractorDigest, ExtractorId, FeatureRecord, Features, Intent,
    InvestigationSignal, MAX_CAPABILITIES, MAX_CONSTRAINTS, MAX_CONTINUITY, MAX_EVALUATIONS,
    MAX_INTENTS, MAX_INVESTIGATIONS, MAX_MISSING, MAX_PROVENANCE, MAX_RELEVANCE, MAX_SOURCE_EVENTS,
    MAX_STRUCTURAL, MissingField, Provenance, RecordError, RelevanceSignal, RevertIndicator,
    SimilarityBucket, SourceGroup, Specificity, StructuralChange, TaskLink, TaskLinkBasis,
    bucket_of_count,
};
pub use tandem_events::payload::Bucket;
pub use tandem_events::{Envelope, Event, Opaque, Payload, Rejected, Slug};
pub use uuid::Uuid;
