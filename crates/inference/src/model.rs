// SPDX-License-Identifier: AGPL-3.0-only
//! The model interface and the wrapper that validates it (PRD v4 11.2, 9.2, 9.4, 7.2, 7.4).
//!
//! Spec 11.2 sketches a `predict` that returns quantized estimates. Here the trait returns exclusive
//! *masses* instead, and [`Estimator`] owns validation, hard gates, policy lanes, selective abstention and
//! quantization. One place decides, so a model cannot reach the ledger by skipping a check, and a model
//! that returns a `NaN` or 1.4 of a segment changes nothing except a reason code.

use crate::baseline::BaselineModel;
use crate::calibrate::{AbstainReason, Select, SelectivePrediction};
use crate::digest::Digest;
use crate::estimate::{
    EstimateSource, EstimateStatus, MassBreakdown, PPM_UNIT, ReasonCode, SegmentEstimate,
    StateClass, quantize_masses,
};
use crate::release::ReleaseId;
use crate::segment::{Feature, FeatureSchema, SegmentInput};

/// A model over one segment at a time. The server owns batches, graphs and the release pointer; this crate
/// owns the decision for one segment under one frozen release.
pub trait InferenceModel {
    /// The release the model belongs to. The estimator refuses a model it was not pinned to.
    fn release(&self) -> &ReleaseId;

    /// Which feature schema the model was built against.
    fn feature_schema_version(&self) -> u32;

    /// Features the model must have a number for. A recorded missing flag does not satisfy one.
    fn required_features(&self) -> &[Feature];

    /// Exclusive masses over the state classes, before any quantization.
    fn predict(&self, input: &SegmentInput) -> Result<MassBreakdown, InferenceError>;
}

/// Why a model could not answer. Names and numbers only: a reason must be safe to store in an event.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum InferenceError {
    #[error("the model needs {0} and this segment does not carry it")]
    MissingFeature(&'static str),
    #[error("the segment uses feature schema {found}, the model was built for {expected}")]
    IncompatibleSchema { expected: u32, found: u32 },
    #[error("the model output is not finite")]
    NotFinite,
    #[error("the model returned a negative mass")]
    NegativeMass,
    #[error("the model's exclusive masses total {ppm} ppm, above one segment")]
    MassSumExceeded { ppm: u64 },
    #[error("the model returned no mass at all")]
    EmptyOutput,
    #[error("the model is not available for this segment")]
    Unavailable,
    #[error("the model does not belong to the pinned release: {0}")]
    ReleaseMismatch(&'static str),
}

/// Which lanes a policy lets a figure use. Policy decides, the model only estimates (7.1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PolicyMode {
    /// `strict-v1`: eligible human time only. Delegated mass is reported as routine.
    #[default]
    Strict,
    /// A delegation-inclusive policy, such as the `learned-delegated-v1` shadow figure.
    DelegationInclusive,
}

impl PolicyMode {
    pub fn as_str(self) -> &'static str {
        match self {
            PolicyMode::Strict => "strict",
            PolicyMode::DelegationInclusive => "delegation-inclusive",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EstimatorConfig {
    pub policy: PolicyMode,
    /// When to abstain to the fallback for thin evidence or an unsure model (9.2).
    pub selective: SelectivePrediction,
    /// Delegation needs a task link, whatever the model says (7.5).
    pub delegation_requires_task_link: bool,
    /// Delegation needs a person to have acted on that task before the work.
    pub delegation_requires_direction: bool,
    /// Delegation stays pending until a person assessed the task after the work.
    pub delegation_requires_evaluation: bool,
}

impl Default for EstimatorConfig {
    fn default() -> Self {
        EstimatorConfig {
            policy: PolicyMode::Strict,
            selective: SelectivePrediction::default(),
            delegation_requires_task_link: true,
            delegation_requires_direction: true,
            delegation_requires_evaluation: true,
        }
    }
}

/// The validating wrapper. Build one per release and use it for a whole reconciliation pass, so every
/// figure in a ledger comes from one captured release (11.2).
pub struct Estimator<'m> {
    model: Option<&'m dyn InferenceModel>,
    fallback: &'m BaselineModel,
    schema: FeatureSchema,
    config: EstimatorConfig,
    release: ReleaseId,
}

impl<'m> Estimator<'m> {
    /// An estimator with the fallback only, which is what a release without a model still needs (M42).
    pub fn fallback_only(fallback: &'m BaselineModel, config: EstimatorConfig) -> Self {
        Estimator {
            model: None,
            fallback,
            schema: fallback.schema().clone(),
            config,
            release: *fallback.release(),
        }
    }

    /// An estimator that asks `model` and falls back to `fallback`. Pass the manifest's release as
    /// `expected`: a model that disagrees is treated as incompatible, not trusted.
    pub fn new(
        model: &'m dyn InferenceModel,
        fallback: &'m BaselineModel,
        expected: Option<&ReleaseId>,
        config: EstimatorConfig,
    ) -> Self {
        let release = expected.copied().unwrap_or_else(|| *model.release());
        Estimator {
            model: Some(model),
            fallback,
            schema: fallback.schema().clone(),
            config,
            release,
        }
    }

    /// Read a narrower feature schema than the crate's full vocabulary.
    pub fn with_schema(mut self, schema: FeatureSchema) -> Self {
        self.schema = schema;
        self
    }

    pub fn config(&self) -> &EstimatorConfig {
        &self.config
    }

    /// The release every figure from this estimator belongs to.
    pub fn release(&self) -> &ReleaseId {
        &self.release
    }

    pub fn model_release(&self) -> Option<&ReleaseId> {
        self.model.map(|m| m.release())
    }

    pub fn uses_model(&self) -> bool {
        self.model.is_some()
    }

    /// One segment in, one estimate out. This never fails: a bad model or a bad input ends in the
    /// fallback with a status that says so.
    pub fn estimate(&self, input: &SegmentInput) -> SegmentEstimate {
        if input.validate(&self.schema).is_err() {
            return SegmentEstimate::unavailable(input, self.release);
        }
        let reasons = match self.decide_without_model(input) {
            Some(gate) => Ok(vec![gate, ReasonCode::BaselineFallback]),
            None => Err(()),
        };
        let (masses, reasons, produced_by) = match reasons {
            Ok(reasons) => (
                self.fallback.masses(input),
                reasons,
                EstimateSource::ApprovedFallback,
            ),
            Err(()) => match self.model {
                None => {
                    let reasons = vec![ReasonCode::ModelUnavailable, ReasonCode::BaselineFallback];
                    (
                        self.fallback.masses(input),
                        reasons,
                        EstimateSource::ApprovedFallback,
                    )
                }
                Some(model) => self.consult(model, input),
            },
        };
        self.finalize(input, masses, reasons, produced_by)
    }

    /// A batch, in input order.
    pub fn estimate_all(&self, inputs: &[SegmentInput]) -> Vec<SegmentEstimate> {
        inputs.iter().map(|input| self.estimate(input)).collect()
    }

    /// Gates that settle a segment before any model runs. A model never gets a chance to disagree, and
    /// `finalize` enforces the same gates again.
    fn decide_without_model(&self, input: &SegmentInput) -> Option<ReasonCode> {
        if input.gates.other_project_active {
            return Some(ReasonCode::OtherProjectActive);
        }
        // An absent person ends the question for human time. It does not end it for an agent that was observed
        // working on a linked task under a policy that counts delegation.
        let delegable = self.config.policy == PolicyMode::DelegationInclusive
            && input.execution_ppm > 0
            && input.task_link.is_some();
        if input.gates.known_absent && !input.gates.remote_activity_linked && !delegable {
            return Some(ReasonCode::KnownAbsent);
        }
        None
    }

    fn consult(
        &self,
        model: &'m dyn InferenceModel,
        input: &SegmentInput,
    ) -> (MassBreakdown, Vec<ReasonCode>, EstimateSource) {
        let to_fallback = |mut reasons: Vec<ReasonCode>| {
            reasons.push(ReasonCode::BaselineFallback);
            (
                self.fallback.masses(input),
                reasons,
                EstimateSource::ApprovedFallback,
            )
        };
        let mut reasons = Vec::new();
        if input.gates.known_absent {
            reasons.push(ReasonCode::KnownAbsent);
        }
        if input.gates.remote_activity_linked {
            reasons.push(ReasonCode::RemoteActivityLinked);
        }
        // A model that is not the one this release froze cannot decide anything (M42).
        if model.release() != &self.release {
            reasons.push(ReasonCode::ModelIncompatible);
            return to_fallback(reasons);
        }
        if model.feature_schema_version() != input.features.schema_version
            || model.feature_schema_version() != self.schema.version
        {
            reasons.push(ReasonCode::ModelIncompatible);
            return to_fallback(reasons);
        }
        if model
            .required_features()
            .iter()
            .any(|feature| !self.schema.allows(*feature))
        {
            reasons.push(ReasonCode::ModelIncompatible);
            return to_fallback(reasons);
        }
        let masses = match model.predict(input) {
            Ok(masses) => masses,
            Err(InferenceError::MissingFeature(_))
            | Err(InferenceError::IncompatibleSchema { .. })
            | Err(InferenceError::ReleaseMismatch(_)) => {
                reasons.push(ReasonCode::ModelIncompatible);
                return to_fallback(reasons);
            }
            Err(_) => {
                reasons.push(ReasonCode::ModelFailed);
                return to_fallback(reasons);
            }
        };
        if let Err(error) = validate_masses(&masses) {
            reasons.push(match error {
                InferenceError::NotFinite
                | InferenceError::NegativeMass
                | InferenceError::MassSumExceeded { .. }
                | InferenceError::EmptyOutput => ReasonCode::ModelOutputRejected,
                _ => ReasonCode::ModelFailed,
            });
            return to_fallback(reasons);
        }
        // Selective prediction: poor coverage or an unsure model abstains instead of guessing (9.2).
        match self.config.selective.decide(
            input.supported_ppm(),
            masses.uncertainty_ppm(),
            input.supported_ms(),
        ) {
            Select::Abstain(AbstainReason::LowCoverage) => {
                reasons.push(ReasonCode::AbstainedLowCoverage);
                to_fallback(reasons)
            }
            Select::Abstain(AbstainReason::HighUncertainty) => {
                reasons.push(ReasonCode::AbstainedUncertain);
                to_fallback(reasons)
            }
            Select::Abstain(AbstainReason::TooShort) => {
                reasons.push(ReasonCode::AbstainedLowCoverage);
                to_fallback(reasons)
            }
            Select::Use => {
                reasons.insert(0, ReasonCode::ModelSupported);
                (masses, reasons, EstimateSource::LearnedModel)
            }
        }
    }

    /// Policy lanes, hard gates, the coverage cap and quantization. Every model output passes here.
    fn finalize(
        &self,
        input: &SegmentInput,
        masses: MassBreakdown,
        reasons: Vec<ReasonCode>,
        produced_by: EstimateSource,
    ) -> SegmentEstimate {
        let supported = f64::from(input.supported_ppm()) / f64::from(PPM_UNIT);
        let unobserved = 1.0 - supported;
        let mut masses = masses;
        let mut reasons = reasons;

        if self.config.policy == PolicyMode::Strict
            && masses.get(StateClass::EligibleDelegated) > 0.0
        {
            // A strict figure reports no delegation: the mass moves to a class strict does not credit.
            let moved = masses.get(StateClass::EligibleDelegated);
            masses.set(StateClass::EligibleDelegated, 0.0);
            masses.set(StateClass::Routine, masses.get(StateClass::Routine) + moved);
            reasons.push(ReasonCode::StrictPolicyHumanOnly);
        }
        let delegated = masses.get(StateClass::EligibleDelegated);
        if delegated > 0.0 {
            let observed_feature = |feature| input.features.value(feature).unwrap_or(0.0) >= 1.0;
            let inadmissible = (self.config.delegation_requires_task_link
                && input.task_link.is_none())
                || input.execution_ppm == 0
                || (self.config.delegation_requires_direction
                    && !observed_feature(Feature::TaskHumanActionCount));
            let pending = self.config.delegation_requires_evaluation
                && !observed_feature(Feature::TaskEvaluated);
            if inadmissible || pending {
                let (class, reason) = if inadmissible {
                    (StateClass::Routine, ReasonCode::NoAdmissibleEvidence)
                } else {
                    (StateClass::Unknown, ReasonCode::EvaluationPending)
                };
                masses.set(class, masses.get(class) + delegated);
                masses.set(StateClass::EligibleDelegated, 0.0);
                reasons.push(reason);
            } else {
                let executing = f64::from(input.execution_ppm) / f64::from(PPM_UNIT);
                if delegated > executing + f64::EPSILON {
                    masses.set(StateClass::EligibleDelegated, executing);
                    masses.set(
                        StateClass::Unknown,
                        masses.get(StateClass::Unknown) + delegated - executing,
                    );
                    reasons.push(ReasonCode::CoverageCap);
                }
            }
        }

        // Hard gates, again, so no path can skip them (7.4). A known absence with no linked remote activity
        // takes every human claim. Delegated mass that survived the checks above is about the agent, not the
        // person, so it stays.
        if input.gates.known_absent && !input.gates.remote_activity_linked {
            let delegated = masses.get(StateClass::EligibleDelegated);
            masses = MassBreakdown::ZERO;
            masses.set(StateClass::EligibleDelegated, delegated);
            masses.set(StateClass::Absence, 1.0 - delegated);
            if !reasons.contains(&ReasonCode::KnownAbsent) {
                reasons.insert(0, ReasonCode::KnownAbsent);
            }
        }
        if input.gates.other_project_active {
            masses = MassBreakdown::ZERO;
            masses.set(StateClass::Unrelated, 1.0);
            if !reasons.contains(&ReasonCode::OtherProjectActive) {
                reasons.insert(0, ReasonCode::OtherProjectActive);
            }
        }

        // Credit cannot exceed what was observed or may be inferred, and the rest is unknown rather than absent.
        let credited =
            masses.get(StateClass::EligibleHuman) + masses.get(StateClass::EligibleDelegated);
        if credited > supported + f64::EPSILON {
            if supported <= 0.0 {
                masses.set(StateClass::EligibleHuman, 0.0);
                masses.set(StateClass::EligibleDelegated, 0.0);
            } else {
                let scale = supported / credited;
                let human = masses.get(StateClass::EligibleHuman) * scale;
                let delegated = masses.get(StateClass::EligibleDelegated) * scale;
                masses.set(StateClass::EligibleHuman, human);
                masses.set(StateClass::EligibleDelegated, delegated);
            }
            reasons.push(ReasonCode::CoverageCap);
        }
        let unobserved = unobserved.min(
            1.0 - masses.get(StateClass::EligibleHuman) - masses.get(StateClass::EligibleDelegated),
        );
        if masses.get(StateClass::Unknown) < unobserved {
            masses.set(StateClass::Unknown, unobserved);
            if unobserved > 0.0 {
                reasons.push(ReasonCode::UnobservedGap);
            }
        }

        let quantized: [u32; 6] = quantize_masses(masses.classes())
            .try_into()
            .expect("one mass per state class");
        let status = status_of(input, &reasons, produced_by);
        SegmentEstimate {
            start_ms: input.start_ms,
            end_ms: input.end_ms,
            project: input.project,
            eligible_human_ppm: quantized[StateClass::EligibleHuman.index()],
            eligible_delegated_ppm: quantized[StateClass::EligibleDelegated.index()],
            unknown_ppm: quantized[StateClass::Unknown.index()],
            coverage: input.coverage,
            status,
            produced_by,
            reasons: unique_in_order(reasons),
            release: self.release,
        }
    }
}

fn status_of(
    input: &SegmentInput,
    reasons: &[ReasonCode],
    produced_by: EstimateSource,
) -> EstimateStatus {
    if reasons.contains(&ReasonCode::SegmentRejected) {
        return EstimateStatus::Unavailable;
    }
    // The gate says away and the records say active: the gate wins, and the figure says so (M33 shape).
    if (input.gates.known_absent || input.gates.other_project_active)
        && crate::baseline::direct_human_activity(input)
    {
        return EstimateStatus::Conflicting;
    }
    if produced_by == EstimateSource::LearnedModel
        && !reasons.iter().any(|r| {
            matches!(
                r,
                ReasonCode::KnownAbsent
                    | ReasonCode::RemoteActivityLinked
                    | ReasonCode::OtherProjectActive
                    | ReasonCode::CoverageCap
                    | ReasonCode::UnobservedGap
            )
        })
    {
        return EstimateStatus::Supported;
    }
    EstimateStatus::Limited
}

/// What the wrapper accepts from any model: finite, non-negative, exclusive, and saying something.
pub fn validate_masses(masses: &MassBreakdown) -> Result<(), InferenceError> {
    if !masses.all_finite() {
        return Err(InferenceError::NotFinite);
    }
    if masses.any_negative() {
        return Err(InferenceError::NegativeMass);
    }
    let total = masses.total();
    // One segment, with room for the rounding of six floats.
    if total > 1.0 + 1e-9 {
        return Err(InferenceError::MassSumExceeded {
            ppm: (total * f64::from(PPM_UNIT)).round() as u64,
        });
    }
    if total <= 0.0 {
        return Err(InferenceError::EmptyOutput);
    }
    Ok(())
}

/// Reason order is part of the figure, so it follows first application rather than a set.
fn unique_in_order(reasons: Vec<ReasonCode>) -> Vec<ReasonCode> {
    let mut seen: Vec<ReasonCode> = Vec::with_capacity(reasons.len());
    for reason in reasons {
        if !seen.contains(&reason) {
            seen.push(reason);
        }
    }
    seen
}

/// A cheap fingerprint of one figure, for a reconciliation log. It never contains content.
pub fn estimate_digest(estimate: &SegmentEstimate) -> Digest {
    let mut builder = crate::digest::DigestBuilder::new();
    builder.text("estimate", "v1");
    builder.number("start", i128::from(estimate.start_ms));
    builder.number("end", i128::from(estimate.end_ms));
    builder.raw(estimate.project.as_bytes());
    for ppm in [
        estimate.eligible_human_ppm,
        estimate.eligible_delegated_ppm,
        estimate.unknown_ppm,
    ] {
        builder.number("ppm", i128::from(ppm));
    }
    builder.number("coverage", i128::from(estimate.coverage.observed_ppm));
    builder.text("status", estimate.status.as_str());
    for reason in &estimate.reasons {
        builder.text("reason", reason.code());
    }
    builder.digest("release", &estimate.release.fingerprint());
    builder.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_masses_answers_the_ways_a_model_can_be_wrong() {
        assert!(validate_masses(&MassBreakdown::new([0.5, 0.2, 0.0, 0.0, 0.3, 0.0])).is_ok());
        assert_eq!(
            validate_masses(&MassBreakdown::new([f64::NAN, 0.0, 0.0, 0.0, 0.0, 0.0])),
            Err(InferenceError::NotFinite)
        );
        assert_eq!(
            validate_masses(&MassBreakdown::new([-0.1, 0.5, 0.0, 0.0, 0.0, 0.0])),
            Err(InferenceError::NegativeMass)
        );
        assert_eq!(
            validate_masses(&MassBreakdown::new([0.8, 0.7, 0.0, 0.0, 0.0, 0.0])),
            Err(InferenceError::MassSumExceeded { ppm: 1_500_000 })
        );
        assert_eq!(
            validate_masses(&MassBreakdown::new([0.0; 6])),
            Err(InferenceError::EmptyOutput)
        );
        assert_eq!(
            validate_masses(&MassBreakdown::new([
                0.0,
                0.0,
                0.0,
                0.0,
                f64::INFINITY,
                0.0
            ])),
            Err(InferenceError::NotFinite)
        );
        // A sum a hair over one from float addition is still one segment.
        // Six sixths, added in order, is still one segment.
        assert!(validate_masses(&MassBreakdown::new([1.0 / 6.0; 6])).is_ok());
        assert!(
            validate_masses(&MassBreakdown::new([
                0.5, 0.25, 0.125, 0.0625, 0.03125, 0.03124
            ]))
            .is_ok()
        );
    }

    #[test]
    fn policy_names_and_defaults_are_stable() {
        assert_eq!(PolicyMode::Strict.as_str(), "strict");
        assert_eq!(
            PolicyMode::DelegationInclusive.as_str(),
            "delegation-inclusive"
        );
        assert_eq!(EstimatorConfig::default().policy, PolicyMode::Strict);
        assert!(EstimatorConfig::default().delegation_requires_task_link);
    }

    #[test]
    fn reasons_keep_order_and_drop_duplicates() {
        let reasons = unique_in_order(vec![
            ReasonCode::KnownAbsent,
            ReasonCode::BaselineFallback,
            ReasonCode::KnownAbsent,
            ReasonCode::CoverageCap,
        ]);
        assert_eq!(
            reasons,
            vec![
                ReasonCode::KnownAbsent,
                ReasonCode::BaselineFallback,
                ReasonCode::CoverageCap
            ]
        );
    }

    #[test]
    fn an_estimate_digest_follows_the_figure_and_release() {
        let estimate = SegmentEstimate {
            start_ms: 0,
            end_ms: 60_000,
            project: uuid::Uuid::from_u128(4),
            eligible_human_ppm: 900_000,
            eligible_delegated_ppm: 0,
            unknown_ppm: 100_000,
            coverage: crate::segment::Coverage::full(crate::segment::SourceCoverage::from_kinds([
                crate::segment::SourceKind::Editor,
            ])),
            status: EstimateStatus::Supported,
            produced_by: EstimateSource::LearnedModel,
            reasons: vec![ReasonCode::ModelSupported],
            release: ReleaseId::from_parts(
                Digest::sha256(b"engine"),
                Digest::sha256(b"feature"),
                Digest::sha256(b"model"),
                Digest::sha256(b"calibration"),
                Digest::sha256(b"policy"),
            ),
        };
        let first = estimate_digest(&estimate);
        let mut other = estimate.clone();
        other.eligible_human_ppm = 899_999;
        assert_ne!(first, estimate_digest(&other));
        assert_eq!(first, estimate_digest(&estimate));
    }
}
