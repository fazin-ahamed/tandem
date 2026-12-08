// SPDX-License-Identifier: AGPL-3.0-only
//! Fixtures shared by the integration tests. Everything here is synthetic: no real builder's data, and no
//! result in these files is evidence that a model is accurate on real work.

#![allow(dead_code)]

use std::cell::Cell;

use tandem_events::{Label, Slug};
use tandem_inference::baseline::BaselineModel;
use tandem_inference::calibrate::SelectivePrediction;
use tandem_inference::digest::Digest;
use tandem_inference::estimate::{MassBreakdown, SegmentEstimate, StateClass};
use tandem_inference::model::{
    Estimator, EstimatorConfig, InferenceError, InferenceModel, PolicyMode, estimate_digest,
};
use tandem_inference::release::{
    ArtifactFormat, ArtifactKind, ArtifactRef, ManifestState, ReleaseId, ReleaseManifest,
    engine_digest,
};
use tandem_inference::segment::{
    Coverage, Feature, FeatureSchema, HardGates, SegmentInput, SourceCoverage, SourceKind,
};
use tandem_inference::strict_json;
use uuid::Uuid;

pub const DEFAULT_START_MS: i64 = 1_764_000_000_000;

/// Digest of arbitrary bytes, for naming an artifact in a manifest.
pub fn digest_of(bytes: &[u8]) -> Digest {
    Digest::sha256(bytes)
}

/// One project id, fixed so an estimate's bytes are comparable between runs.
pub fn project() -> Uuid {
    Uuid::parse_str("6f1a2c34-0000-4000-8000-abcdef000001").expect("fixed project id")
}

/// A different project, for the case where a segment has no project at all.
pub fn other_project() -> Uuid {
    Uuid::parse_str("6f1a2c34-0000-4000-8000-abcdef000002").expect("fixed project id")
}

/// A segment of `duration_ms` with every source reporting and nothing missing.
pub fn segment(duration_ms: i64) -> SegmentInput {
    SegmentInput::new(DEFAULT_START_MS, DEFAULT_START_MS + duration_ms, project())
        .with_full_coverage(&SourceKind::ALL)
}

/// A segment where the person edited, prompted and tested: strict credits the whole of it.
pub fn human_segment(duration_ms: i64) -> SegmentInput {
    segment(duration_ms)
        .with_feature(Feature::HumanEditCount, 12.0)
        .with_feature(Feature::HumanPromptCount, 3.0)
        .with_feature(Feature::HumanTerminalCount, 5.0)
        .with_feature(Feature::HumanActiveMs, (duration_ms / 2) as f64)
        .with_feature(Feature::FocusProjectMs, (duration_ms * 9 / 10) as f64)
}

/// A segment with an agent run and no direct human input: strict reports nothing credited here.
pub fn agent_only_segment(duration_ms: i64) -> SegmentInput {
    segment(duration_ms)
        .with_feature(Feature::AgentRunActive, 1.0)
        .with_feature(Feature::AgentRunOpCount, 40.0)
        .with_feature(Feature::AgentFileChangeMs, (duration_ms * 3 / 4) as f64)
}

/// The same agent run, linked to a task, which is the only shape that may earn delegated credit.
pub fn agent_linked_segment(duration_ms: i64) -> SegmentInput {
    agent_only_segment(duration_ms)
        .with_feature(Feature::TaskLinked, 1.0)
        .with_feature(Feature::TaskHumanActionCount, 2.0)
        .with_feature(Feature::TaskEvaluated, 1.0)
        .with_task_link("task-0001")
        .with_execution_ms(duration_ms)
}

/// A segment where only one source reported, and it saw a tenth of the interval.
pub fn thin_segment(duration_ms: i64) -> SegmentInput {
    SegmentInput::new(DEFAULT_START_MS, DEFAULT_START_MS + duration_ms, project())
        .with_coverage(Coverage::from_milliseconds(
            duration_ms / 10,
            duration_ms,
            SourceCoverage::from_kinds([SourceKind::Editor]),
            4,
        ))
        .with_feature(Feature::HumanEditCount, 1.0)
}

/// A segment with no observation at all, so nothing may be claimed for it.
pub fn blind_segment(duration_ms: i64) -> SegmentInput {
    SegmentInput::new(DEFAULT_START_MS, DEFAULT_START_MS + duration_ms, project())
        .with_feature(Feature::HumanEditCount, 12.0)
}

/// The shipped strict fallback.
pub fn fallback() -> BaselineModel {
    BaselineModel::strict()
}

/// A release id whose model part names `model_digest` and whose calibration part names `calibration_digest`.
pub fn release_for(model_digest: Digest, calibration_digest: Digest) -> ReleaseId {
    ReleaseId::from_parts(
        engine_digest(),
        FeatureSchema::current().digest(),
        model_digest,
        calibration_digest,
        Digest::sha256(b"strict-v1"),
    )
}

/// The release a scripted model belongs to, with model and calibration parts both distinct.
pub fn scripted_release() -> ReleaseId {
    release_for(
        Digest::sha256(b"scripted-model"),
        Digest::sha256(b"scripted-calibration"),
    )
}

/// The mass vector a scripted model returns for "this was a person working".
pub fn human_masses() -> MassBreakdown {
    let mut masses = MassBreakdown::ZERO;
    masses.set(StateClass::EligibleHuman, 0.9);
    masses.set(StateClass::Unknown, 0.1);
    masses
}

/// A model whose whole behaviour is one closure, so a test can hand the estimator exactly the output it
/// means to check. `calls` counts how often the estimator actually asked, which is how the gate tests
/// prove a model was never consulted.
pub struct Scripted {
    pub release: ReleaseId,
    pub schema_version: u32,
    pub required: Vec<Feature>,
    predict: Box<dyn Fn(&SegmentInput) -> Result<MassBreakdown, InferenceError>>,
    calls: Cell<usize>,
}

impl Scripted {
    pub fn new(
        release: ReleaseId,
        predict: impl Fn(&SegmentInput) -> Result<MassBreakdown, InferenceError> + 'static,
    ) -> Self {
        Scripted {
            release,
            schema_version: FeatureSchema::current().version,
            required: Vec::new(),
            predict: Box::new(predict),
            calls: Cell::new(0),
        }
    }

    /// A model that always answers with `masses`.
    pub fn returning(release: ReleaseId, masses: MassBreakdown) -> Self {
        Scripted::new(release, move |_| Ok(masses))
    }

    /// A model that always fails with `error`.
    pub fn failing(release: ReleaseId, error: InferenceError) -> Self {
        Scripted::new(release, move |_| Err(error.clone()))
    }

    pub fn calls(&self) -> usize {
        self.calls.get()
    }
}

impl InferenceModel for Scripted {
    fn release(&self) -> &ReleaseId {
        &self.release
    }

    fn feature_schema_version(&self) -> u32 {
        self.schema_version
    }

    fn required_features(&self) -> &[Feature] {
        &self.required
    }

    fn predict(&self, input: &SegmentInput) -> Result<MassBreakdown, InferenceError> {
        self.calls.set(self.calls.get() + 1);
        (self.predict)(input)
    }
}

/// The fallback plus the release it is pinned to, held together so an `Estimator` can borrow both.
pub struct Harness {
    fallback: BaselineModel,
    release: ReleaseId,
}

impl Harness {
    /// Pinned to `release`, which is normally not the fallback's own id.
    pub fn pinned(release: ReleaseId) -> Self {
        Harness {
            fallback: fallback(),
            release,
        }
    }

    /// Pinned to the scripted-model release, which is what the estimator tests use.
    pub fn new() -> Self {
        Self::pinned(scripted_release())
    }

    pub fn release(&self) -> &ReleaseId {
        &self.release
    }

    pub fn fallback(&self) -> &BaselineModel {
        &self.fallback
    }

    pub fn estimator<'h>(&'h self, model: &'h dyn InferenceModel) -> Estimator<'h> {
        Estimator::new(model, &self.fallback, Some(&self.release), config())
    }

    pub fn estimator_with<'h>(
        &'h self,
        model: &'h dyn InferenceModel,
        config: EstimatorConfig,
    ) -> Estimator<'h> {
        Estimator::new(model, &self.fallback, Some(&self.release), config)
    }

    pub fn without_model(&self, config: EstimatorConfig) -> Estimator<'_> {
        Estimator::fallback_only(&self.fallback, config)
    }
}

/// Every field an estimate is allowed to carry, so a privacy test can list what a caller may store.
pub fn estimate_fields() -> &'static [&'static str] {
    &[
        "start_ms",
        "end_ms",
        "project",
        "eligible_human_ppm",
        "eligible_delegated_ppm",
        "unknown_ppm",
        "coverage",
        "status",
        "produced_by",
        "reasons",
        "release",
    ]
}

/// A human-readable dump of an estimate, for a failing assert.
pub fn describe(estimate: &SegmentEstimate) -> String {
    format!(
        "status={} produced_by={} human={}ppm delegated={}ppm unknown={}ppm reasons={:?}",
        estimate.status.as_str(),
        estimate.produced_by as u8,
        estimate.eligible_human_ppm,
        estimate.eligible_delegated_ppm,
        estimate.unknown_ppm,
        estimate.reasons
    )
}

/// The default policy: strict, task-link required, shipped abstention thresholds.
pub fn config() -> EstimatorConfig {
    EstimatorConfig::default()
}

/// A config that never abstains, so a test can look at quantization rather than abstention.
pub fn always_use() -> EstimatorConfig {
    EstimatorConfig {
        selective: SelectivePrediction::new(0, 1_000_000, 0),
        ..EstimatorConfig::default()
    }
}

/// Never abstain, and allow delegated credit, so a policy-lane test sees what the lane does alone.
pub fn always_use_delegating() -> EstimatorConfig {
    EstimatorConfig {
        policy: PolicyMode::DelegationInclusive,
        ..always_use()
    }
}

/// Never abstain under the shipped strict policy.
pub fn always_use_strict() -> EstimatorConfig {
    EstimatorConfig {
        policy: PolicyMode::Strict,
        ..always_use()
    }
}

/// A gate set with only one flag raised.
pub fn gate(known_absent: bool, remote: bool, other_project: bool) -> HardGates {
    HardGates {
        known_absent,
        remote_activity_linked: remote,
        other_project_active: other_project,
        unobserved_gap: false,
    }
}

/// The digest of an estimate, which is what a golden vector pins.
pub fn golden(estimate: &SegmentEstimate) -> String {
    estimate_digest(estimate).to_hex()
}

/// Canonical JSON bytes of any serializable value, for a byte-stability check.
pub fn canonical<T: serde::Serialize>(value: &T) -> String {
    String::from_utf8(strict_json::canonical(value)).expect("canonical json is utf-8")
}

/// One artifact reference for a manifest, named by the digest of its bytes.
pub fn artifact_ref(kind: ArtifactKind, name: &str, bytes: &[u8]) -> ArtifactRef {
    ArtifactRef {
        name: slug(name),
        kind,
        digest: *digest_of(bytes).as_bytes(),
        size_bytes: bytes.len() as u64,
        format: ArtifactFormat::JsonV1,
    }
}

/// A bounded identifier, the same type a manifest carries.
pub fn slug(text: &str) -> Slug {
    Slug::new(text).unwrap_or_else(|| panic!("{text:?} is not a slug"))
}

pub fn label(text: &str) -> Label {
    Label::new(text).unwrap_or_else(|| panic!("{text:?} is not a label"))
}

/// A complete manifest for `model_bytes`, with `extra` artifacts appended verbatim.
pub fn manifest_for(
    release_name: &str,
    model_bytes: &[u8],
    extra: Vec<ArtifactRef>,
) -> ReleaseManifest {
    let mut artifacts = vec![artifact_ref(
        ArtifactKind::TreeEnsemble,
        "human-engagement",
        model_bytes,
    )];
    artifacts.extend(extra);
    let model_digest = digest_of(model_bytes);
    ReleaseManifest {
        schema_version: tandem_inference::release::MANIFEST_SCHEMA_VERSION,
        release: slug(release_name),
        state: ManifestState::Approved,
        policy_id: slug("strict-v1"),
        engine_digest: *engine_digest().as_bytes(),
        feature_digest: *FeatureSchema::current().digest().as_bytes(),
        model_digest: *model_digest.as_bytes(),
        calibration_digest: *Digest::sha256(b"calibration-none").as_bytes(),
        policy_digest: *Digest::sha256(b"strict-v1").as_bytes(),
        feature_schema_version: FeatureSchema::current().version,
        exporter: label("python-exporter-1"),
        trained_on: slug("synthetic-dataset-1"),
        created_at_ms: DEFAULT_START_MS,
        artifacts,
    }
}
