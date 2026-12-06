// SPDX-License-Identifier: AGPL-3.0-only
//! The record contract, re-exported. The types live in `tandem_events::feature`, because a record
//! travels as an event payload and one definition has to serve both sides. This module adds the
//! identity a caller supplies (none of which comes from the analyzed text) and names the contract.

use tandem_events::feature::ClockQuality;
use tandem_events::{Opaque, Slug};
use uuid::Uuid;

/// The record itself, and the version constants that identify its schema.
pub use tandem_events::feature::FeatureRecord;
pub use tandem_events::feature::{
    ContinuitySignal, Evidence, ExtractorDigest, ExtractorId, Features, Intent,
    InvestigationSignal, MAX_CAPABILITIES, MAX_CONSTRAINTS, MAX_CONTINUITY, MAX_EVALUATIONS,
    MAX_INTENTS, MAX_INVESTIGATIONS, MAX_MISSING, MAX_PROVENANCE, MAX_RELEVANCE, MAX_SOURCE_EVENTS,
    MAX_STRUCTURAL, MissingField, Provenance, RecordError, RelevanceSignal, RevertIndicator,
    SimilarityBucket, SourceGroup, Specificity, StructuralChange, TaskLink, TaskLinkBasis,
    bucket_of_count,
};
pub use tandem_events::payload::Bucket;

/// Which prompt rules produced a record. The version suffix is part of the id pattern.
pub const PROMPT_EXTRACTOR_ID: &str = "local-intent-v1";
/// Which diff rules produced a record.
pub const DIFF_EXTRACTOR_ID: &str = "local-diff-v1";

/// The feature contract version these extractors write, separate from the event envelope version.
pub const RECORD_SCHEMA_VERSION: u32 = tandem_events::feature::RECORD_SCHEMA_VERSION;
/// Version of the `features` block.
pub const FEATURE_SCHEMA_VERSION: u32 = tandem_events::feature::FEATURE_SCHEMA_VERSION;

pub fn prompt_extractor_id() -> ExtractorId {
    ExtractorId::new(PROMPT_EXTRACTOR_ID).expect("the built-in id fits the pattern")
}

pub fn diff_extractor_id() -> ExtractorId {
    ExtractorId::new(DIFF_EXTRACTOR_ID).expect("the built-in id fits the pattern")
}

/// Everything a record needs that is not derived from text: which event it describes, which project
/// owns it, where the event came from, and how good that clock was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordContext {
    pub event_id: Uuid,
    pub project_id: Uuid,
    /// Other events this record draws on, as opaque ids.
    pub source_event_ids: Vec<Opaque>,
    pub source_group: SourceGroup,
    /// The objective this record was linked to, and whether the link is native or inferred.
    pub task_link: Option<TaskLink>,
    pub observed_at_ms: i64,
    pub origin: tandem_events::feature::EvidenceOrigin,
    pub clock: ClockQuality,
    pub capabilities: Vec<Slug>,
}

impl Default for RecordContext {
    fn default() -> Self {
        RecordContext {
            event_id: Uuid::nil(),
            project_id: Uuid::nil(),
            source_event_ids: Vec::new(),
            source_group: SourceGroup::Other,
            task_link: None,
            observed_at_ms: 0,
            origin: tandem_events::feature::EvidenceOrigin::Unknown,
            clock: ClockQuality::Unknown,
            capabilities: Vec::new(),
        }
    }
}

impl RecordContext {
    /// The smallest honest context: one event, one project, one device time.
    pub fn new(event_id: Uuid, project_id: Uuid, observed_at_ms: i64) -> Self {
        RecordContext {
            event_id,
            project_id,
            observed_at_ms,
            ..Default::default()
        }
    }
}
