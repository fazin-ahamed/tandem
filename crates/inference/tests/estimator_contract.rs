// SPDX-License-Identifier: AGPL-3.0-only
//! M40, M42: the estimator never trusts a model. A bad output is rejected and the approved fallback
//! answers with an explicit status; a model that is missing or incompatible is never asked; and the hard
//! gates hold whatever a model returned.
//!
//! Every number here is synthetic. These tests prove the mechanism, not that any model is accurate.

mod common;

use common::{
    DEFAULT_START_MS, Harness, Scripted, agent_linked_segment, agent_only_segment, always_use,
    always_use_delegating, always_use_strict, config, describe, gate, golden, human_masses,
    human_segment, project, release_for, scripted_release, segment, thin_segment,
};

use tandem_inference::Digest;
use tandem_inference::baseline::BaselineModel;
use tandem_inference::estimate::{
    EstimateSource, EstimateStatus, MassBreakdown, PPM_UNIT, ReasonCode, StateClass,
    ppm_of_fraction, quantize_masses,
};
use tandem_inference::model::{Estimator, InferenceError, InferenceModel, PolicyMode};
use tandem_inference::release::{ReleaseId, engine_digest};
use tandem_inference::segment::{
    Coverage, Feature, FeatureSchema, HardGates, SegmentInput, SourceCoverage, SourceKind,
};

fn nan_masses() -> MassBreakdown {
    let mut masses = MassBreakdown::ZERO;
    masses.set(StateClass::EligibleHuman, f64::NAN);
    masses.set(StateClass::Unknown, 1.0);
    masses
}

fn infinite_masses() -> MassBreakdown {
    let mut masses = MassBreakdown::ZERO;
    masses.set(StateClass::EligibleHuman, f64::INFINITY);
    masses
}

fn negative_masses() -> MassBreakdown {
    let mut masses = MassBreakdown::ZERO;
    masses.set(StateClass::EligibleHuman, 1.2);
    masses.set(StateClass::Unknown, -0.3);
    masses
}

/// 0.7 + 0.6 of one segment: the arithmetic bug a sloppy normalizer produces.
fn over_one_masses() -> MassBreakdown {
    let mut masses = MassBreakdown::ZERO;
    masses.set(StateClass::EligibleHuman, 0.7);
    masses.set(StateClass::EligibleDelegated, 0.6);
    masses
}

/// The M40 case in one sentence: a `NaN` from the model changes nothing except a reason code.
#[test]
fn a_nan_from_the_model_is_rejected_and_the_fallback_answers() {
    let h = Harness::new();
    let model = Scripted::returning(*h.release(), nan_masses());
    let est = h.estimator(&model);

    let estimate = est.estimate(&human_segment(60_000));
    assert_eq!(
        estimate.produced_by,
        EstimateSource::ApprovedFallback,
        "{}",
        describe(&estimate)
    );
    assert!(estimate.has_reason(ReasonCode::ModelOutputRejected));
    assert!(estimate.has_reason(ReasonCode::BaselineFallback));
    assert_eq!(
        estimate.reasons,
        vec![
            ReasonCode::ModelOutputRejected,
            ReasonCode::BaselineFallback
        ]
    );
    assert_eq!(estimate.status, EstimateStatus::Limited);
    // the fallback's strict decision, not the model's nonsense
    assert_eq!(
        estimate.eligible_human_ppm,
        PPM_UNIT,
        "{}",
        describe(&estimate)
    );
    assert_eq!(estimate.unknown_ppm, 0);
    assert_eq!(estimate.total_ppm(), u64::from(PPM_UNIT));
    assert!(estimate.is_consistent());
    assert_eq!(model.calls(), 1, "the model was never asked for its output");
}

/// Infinite, negative and empty outputs are refused on the same path, with the same reason.
#[test]
fn a_non_finite_negative_or_empty_mass_vector_is_refused() {
    for (name, masses) in [
        ("+inf", infinite_masses()),
        ("negative", negative_masses()),
        ("empty", MassBreakdown::ZERO),
    ] {
        let h = Harness::new();
        let model = Scripted::returning(*h.release(), masses);
        let estimate = h.estimator(&model).estimate(&human_segment(60_000));
        assert_eq!(
            estimate.produced_by,
            EstimateSource::ApprovedFallback,
            "{name} was accepted"
        );
        assert!(
            estimate.has_reason(ReasonCode::ModelOutputRejected),
            "{name}: {}",
            describe(&estimate)
        );
        assert!(estimate.is_consistent(), "{name}: {}", describe(&estimate));
        assert_eq!(model.calls(), 1, "{name} was never asked");
    }
}

/// Mass above one segment is rejected, and the estimate that comes back still closes at one.
#[test]
fn mass_summing_over_one_is_rejected() {
    let h = Harness::new();
    let model = Scripted::returning(*h.release(), over_one_masses());
    let estimate = h.estimator(&model).estimate(&human_segment(60_000));
    assert_eq!(estimate.produced_by, EstimateSource::ApprovedFallback);
    assert!(estimate.has_reason(ReasonCode::ModelOutputRejected));
    assert_eq!(
        estimate.total_ppm(),
        u64::from(PPM_UNIT),
        "an estimate must close at one segment: {}",
        describe(&estimate)
    );
}

/// A model that returns an error is handled by the same path as a bad output, with a distinct reason.
#[test]
fn a_model_error_falls_back_and_says_which_kind_of_failure_it_was() {
    for (name, error, want) in [
        (
            "missing feature",
            InferenceError::MissingFeature("human_edit_count"),
            ReasonCode::ModelIncompatible,
        ),
        (
            "incompatible schema",
            InferenceError::IncompatibleSchema {
                expected: 1,
                found: 2,
            },
            ReasonCode::ModelIncompatible,
        ),
        (
            "release mismatch",
            InferenceError::ReleaseMismatch("model"),
            ReasonCode::ModelIncompatible,
        ),
        (
            "unavailable",
            InferenceError::Unavailable,
            ReasonCode::ModelFailed,
        ),
        (
            "not finite",
            InferenceError::NotFinite,
            ReasonCode::ModelFailed,
        ),
        (
            "negative mass",
            InferenceError::NegativeMass,
            ReasonCode::ModelFailed,
        ),
    ] {
        let h = Harness::new();
        let model = Scripted::failing(*h.release(), error);
        let estimate = h.estimator(&model).estimate(&human_segment(60_000));
        assert_eq!(
            estimate.produced_by,
            EstimateSource::ApprovedFallback,
            "{name}"
        );
        assert!(estimate.has_reason(want), "{name}: {}", describe(&estimate));
        assert!(estimate.has_reason(ReasonCode::BaselineFallback), "{name}");
        assert_eq!(estimate.eligible_human_ppm, PPM_UNIT, "{name}");
    }
}

// --- a model that is missing or incompatible (M42) -----------------------------------------------

/// No model at all is a supported shape, not an error: the fallback answers and names the reason.
#[test]
fn a_release_without_a_model_still_produces_the_strict_estimate() {
    let h = Harness::new();
    let est = h.without_model(config());
    assert!(!est.uses_model());
    assert_eq!(est.model_release(), None);

    let estimate = est.estimate(&human_segment(60_000));
    assert_eq!(estimate.produced_by, EstimateSource::ApprovedFallback);
    assert!(
        estimate.has_reason(ReasonCode::ModelUnavailable),
        "{}",
        describe(&estimate)
    );
    assert!(estimate.has_reason(ReasonCode::BaselineFallback));
    assert_eq!(
        estimate.reasons,
        vec![ReasonCode::ModelUnavailable, ReasonCode::BaselineFallback]
    );
    assert_eq!(estimate.eligible_human_ppm, PPM_UNIT);
    assert_eq!(estimate.status, EstimateStatus::Limited);

    // an agent run with no human input earns nothing under strict, and the estimate says so
    let agent = est.estimate(&agent_only_segment(60_000));
    assert_eq!(agent.eligible_human_ppm, 0, "{}", describe(&agent));
    assert_eq!(agent.eligible_delegated_ppm, 0);
    assert_eq!(
        agent.unknown_ppm, 0,
        "agent-only time is routine, not unknown"
    );
}

/// A model whose release is not the one the estimator pinned is incompatible: it is never asked.
#[test]
fn a_model_from_another_release_is_never_consulted() {
    let h = Harness::new();
    let other = release_for(
        Digest::sha256(b"a-different-model"),
        Digest::sha256(b"scripted-calibration"),
    );
    let model = Scripted::returning(other, human_masses());
    let est = h.estimator(&model);
    assert_eq!(est.model_release(), Some(&other));

    let estimate = est.estimate(&human_segment(60_000));
    assert_eq!(model.calls(), 0, "a model from another release was asked");
    assert!(
        estimate.has_reason(ReasonCode::ModelIncompatible),
        "{}",
        describe(&estimate)
    );
    assert_eq!(estimate.produced_by, EstimateSource::ApprovedFallback);
    assert_eq!(
        estimate.release,
        scripted_release(),
        "the estimate names the pinned release"
    );
}

/// A model built against a different feature schema version cannot describe the same segments.
#[test]
fn a_model_with_the_wrong_feature_schema_is_never_consulted() {
    let h = Harness::new();
    let mut model = Scripted::returning(*h.release(), human_masses());
    model.schema_version = FeatureSchema::current().version + 1;
    let estimate = h.estimator(&model).estimate(&human_segment(60_000));
    assert_eq!(model.calls(), 0, "a model on another schema was asked");
    assert!(
        estimate.has_reason(ReasonCode::ModelIncompatible),
        "{}",
        describe(&estimate)
    );
}

/// A model that needs a feature the release's schema does not ship is refused before it runs.
#[test]
fn a_model_asking_for_a_feature_the_release_does_not_have_is_refused() {
    let narrow = FeatureSchema::new(4, vec![Feature::HumanEditCount, Feature::HumanActiveMs])
        .expect("a two-feature schema");
    let narrow_release = ReleaseId::from_parts(
        engine_digest(),
        narrow.digest(),
        Digest::sha256(b"narrow-model"),
        Digest::sha256(b"narrow-calibration"),
        Digest::sha256(b"strict-v1"),
    );
    let h = Harness::pinned(narrow_release);
    let observed = segment(60_000).with_feature(Feature::HumanEditCount, 4.0);

    let mut model = Scripted::returning(narrow_release, human_masses());
    model.required = vec![Feature::SemanticAvailable];
    let est = Estimator::new(&model, h.fallback(), Some(&narrow_release), config())
        .with_schema(narrow.clone());
    let estimate = est.estimate(&observed);
    assert_eq!(
        model.calls(),
        0,
        "a model needing an unshipped feature was asked"
    );
    assert!(
        estimate.has_reason(ReasonCode::ModelIncompatible),
        "{}",
        describe(&estimate)
    );
    assert_eq!(estimate.produced_by, EstimateSource::ApprovedFallback);

    // a model that asks only for shipped features does run under the same narrow schema
    let mut allowed = Scripted::returning(narrow_release, human_masses());
    allowed.required = vec![Feature::HumanEditCount];
    let est2 = Estimator::new(&allowed, h.fallback(), Some(&narrow_release), always_use())
        .with_schema(narrow);
    let second = est2.estimate(&observed);
    assert_eq!(allowed.calls(), 1, "a satisfiable model was skipped");
    assert_eq!(second.produced_by, EstimateSource::LearnedModel);
    assert_eq!(second.eligible_human_ppm, 900_000, "{}", describe(&second));

    let fallback_model = BaselineModel::strict();
    assert_eq!(InferenceModel::feature_schema_version(&fallback_model), 4);
    assert!(InferenceModel::required_features(&fallback_model).is_empty());
}

/// A segment carrying a feature the release does not ship is refused outright, not approximated.
#[test]
fn a_segment_outside_the_release_schema_is_rejected_not_guessed() {
    let narrow =
        FeatureSchema::new(4, vec![Feature::HumanEditCount]).expect("a one-feature schema");
    let h = Harness::new();
    let est = h.without_model(config()).with_schema(narrow);

    let input = segment(60_000)
        .with_feature(Feature::HumanEditCount, 4.0)
        .with_feature(Feature::HumanActiveMs, 1_000.0);
    let estimate = est.estimate(&input);
    assert_eq!(
        estimate.status,
        EstimateStatus::Unavailable,
        "{}",
        describe(&estimate)
    );
    assert_eq!(estimate.produced_by, EstimateSource::ApprovedFallback);
    assert_eq!(estimate.reasons, vec![ReasonCode::SegmentRejected]);
    assert_eq!(estimate.total_ppm(), 0, "a rejected segment mints no time");
    assert_eq!(
        estimate.duration_ms(),
        60_000,
        "the rejected segment is still identified"
    );

    // the same segment inside the full schema is fine, which is what makes the refusal mean something
    let wide = h.without_model(config());
    assert_eq!(wide.estimate(&input).status, EstimateStatus::Limited);
}

// --- the supported path --------------------------------------------------------------------------

/// When the model is fine and the evidence is thick, its own numbers are what the estimate carries.
#[test]
fn a_supported_model_output_is_the_estimate() {
    let h = Harness::new();
    let mut masses = MassBreakdown::ZERO;
    masses.set(StateClass::EligibleHuman, 0.6);
    masses.set(StateClass::Unknown, 0.4);
    let model = Scripted::returning(*h.release(), masses);
    let est = h.estimator(&model);

    let estimate = est.estimate(&human_segment(100_000));
    assert_eq!(model.calls(), 1);
    assert_eq!(estimate.produced_by, EstimateSource::LearnedModel);
    assert_eq!(estimate.status, EstimateStatus::Supported);
    assert_eq!(estimate.reasons, vec![ReasonCode::ModelSupported]);
    assert_eq!(estimate.eligible_human_ppm, 600_000);
    assert_eq!(estimate.unknown_ppm, 400_000);
    assert_eq!(estimate.total_ppm(), u64::from(PPM_UNIT));
    assert_eq!(estimate.release, scripted_release());
    assert_eq!(estimate.start_ms, DEFAULT_START_MS);
    assert_eq!(estimate.duration_ms(), 100_000);
    let ms = estimate.milliseconds();
    assert_eq!(ms.eligible_human_ms, 60_000);
    assert_eq!(ms.unknown_ms, 40_000);
    assert_eq!(ms.eligible_delegated_ms, 0);
    assert_eq!(est.release(), &scripted_release());
}

/// Quantization is integer ppm with round-half-to-even, and an exclusive vector never exceeds one
/// segment. Rounding down is allowed: the allocator reads the figure as an upper bound, not a claim that
/// the three lanes are the whole segment.
#[test]
fn quantized_masses_are_integers_that_never_exceed_one_segment() {
    let h = Harness::new();
    let mut thirds = MassBreakdown::ZERO;
    thirds.set(StateClass::EligibleHuman, 1.0 / 3.0);
    thirds.set(StateClass::EligibleDelegated, 1.0 / 3.0);
    thirds.set(StateClass::Unknown, 1.0 / 3.0);
    let model = Scripted::returning(*h.release(), thirds);
    let est = Estimator::new(
        &model,
        h.fallback(),
        Some(h.release()),
        always_use_delegating(),
    );

    let estimate = est.estimate(&agent_linked_segment(90_001));
    assert_eq!(estimate.produced_by, EstimateSource::LearnedModel);
    assert_eq!(
        estimate.eligible_human_ppm,
        333_333,
        "{}",
        describe(&estimate)
    );
    assert_eq!(estimate.eligible_delegated_ppm, 333_333);
    assert_eq!(estimate.unknown_ppm, 333_333);
    assert!(
        estimate.total_ppm() <= u64::from(PPM_UNIT),
        "three thirds overshot a segment: {}",
        describe(&estimate)
    );
    assert!(
        estimate.total_ppm() >= u64::from(PPM_UNIT) - 3,
        "lanes lost a class"
    );
    assert!(estimate.is_consistent());

    // the rule itself, at the ppm boundary where half-to-even differs from half-up
    assert_eq!(ppm_of_fraction(0.5e-6), Some(0));
    assert_eq!(ppm_of_fraction(1.5e-6), Some(2));
    assert_eq!(ppm_of_fraction(2.5e-6), Some(2));
    assert_eq!(ppm_of_fraction(f64::NAN), None);
    assert_eq!(
        ppm_of_fraction(1.5),
        None,
        "a fraction of more than one segment is refused"
    );
    // a vector whose rounding overshoots is trimmed from the largest class, deterministically
    let mut heavy = [0.0f64; 6];
    heavy[0] = 1.0 / 3.0;
    heavy[1] = 1.0 / 3.0;
    heavy[2] = 1.0 / 3.0;
    heavy[4] = 1.0 / 3.0;
    let trimmed = quantize_masses(&heavy);
    assert!(trimmed.iter().map(|v| u64::from(*v)).sum::<u64>() <= u64::from(PPM_UNIT));
    assert_eq!(quantize_masses(&heavy), trimmed, "the trim is not stable");
}

/// Reason order is part of the figure, and a reason is never listed twice.
#[test]
fn reasons_are_ordered_and_deduplicated() {
    let h = Harness::new();
    let model = Scripted::returning(*h.release(), MassBreakdown::ZERO);
    let est = h.estimator(&model);

    // the same gate flag is reachable from two paths at once: consult() adds it, finalize() would too
    let input = human_segment(60_000).with_gates(gate(true, true, false));
    let estimate = est.estimate(&input);
    assert_eq!(
        estimate.reasons,
        vec![
            ReasonCode::KnownAbsent,
            ReasonCode::RemoteActivityLinked,
            ReasonCode::ModelOutputRejected,
            ReasonCode::BaselineFallback,
        ]
    );
    let mut seen: Vec<ReasonCode> = Vec::new();
    for reason in &estimate.reasons {
        assert!(!seen.contains(reason), "duplicate reason {reason:?}");
        seen.push(*reason);
    }
    assert_eq!(ReasonCode::KnownAbsent.code(), "KNOWN_ABSENT");
    assert!(!ReasonCode::KnownAbsent.explain().contains('\n'));
}

// --- hard gates outrank the model (M40) -----------------------------------------------------------

/// A known absence credits nothing, and the model is never even asked.
#[test]
fn a_known_absent_segment_credits_nothing_and_skips_the_model() {
    let h = Harness::new();
    let model = Scripted::returning(*h.release(), human_masses());
    let est = h.estimator(&model);

    let input = human_segment(60_000).with_gates(gate(true, false, false));
    let estimate = est.estimate(&input);
    assert_eq!(model.calls(), 0, "a known absence was put to the model");
    assert_eq!(estimate.eligible_human_ppm, 0, "{}", describe(&estimate));
    assert_eq!(estimate.eligible_delegated_ppm, 0);
    assert_eq!(estimate.unknown_ppm, 0, "absence is not ignorance");
    assert!(
        estimate.has_reason(ReasonCode::KnownAbsent),
        "{}",
        describe(&estimate)
    );
    assert_eq!(
        estimate.reasons,
        vec![ReasonCode::KnownAbsent, ReasonCode::BaselineFallback]
    );
    assert_eq!(
        estimate.status,
        EstimateStatus::Conflicting,
        "the records say active while the gate says away: {}",
        describe(&estimate)
    );
    assert!(estimate.is_consistent());
}

/// Focus on another project moves the whole segment to the unrelated class.
#[test]
fn a_segment_with_another_project_active_is_not_credited() {
    let h = Harness::new();
    let model = Scripted::returning(*h.release(), human_masses());
    let est = h.estimator(&model);

    let input = human_segment(60_000).with_gates(gate(false, false, true));
    let estimate = est.estimate(&input);
    assert_eq!(
        model.calls(),
        0,
        "another project's focus was put to the model"
    );
    assert_eq!(estimate.eligible_human_ppm, 0, "{}", describe(&estimate));
    assert_eq!(estimate.unknown_ppm, 0);
    assert_eq!(
        estimate.reasons,
        vec![ReasonCode::OtherProjectActive, ReasonCode::BaselineFallback]
    );
    assert_eq!(estimate.status, EstimateStatus::Conflicting);
}

/// A known absence paired with independently observed remote activity is the one shape where a locked
/// screen may still be reported, and it is never reported as human time.
#[test]
fn a_known_absence_with_linked_remote_activity_credits_no_human_time() {
    let h = Harness::new();
    let mut masses = MassBreakdown::ZERO;
    masses.set(StateClass::EligibleDelegated, 1.0);
    let model = Scripted::returning(*h.release(), masses);
    let est = Estimator::new(
        &model,
        h.fallback(),
        Some(h.release()),
        always_use_delegating(),
    );

    let input = agent_linked_segment(60_000).with_gates(gate(true, true, false));
    let estimate = est.estimate(&input);
    assert!(
        estimate.has_reason(ReasonCode::RemoteActivityLinked),
        "{}",
        describe(&estimate)
    );
    assert_eq!(
        estimate.eligible_human_ppm, 0,
        "a known absence never credits human time"
    );
    assert_eq!(
        model.calls(),
        1,
        "a linked absence is the gate's only model-eligible shape"
    );
    assert_eq!(
        estimate.status,
        EstimateStatus::Limited,
        "the gate contradicts the model"
    );
}

/// Even a model that claims everything cannot credit more time than the records observed.
#[test]
fn a_model_cannot_claim_more_than_the_records_observed() {
    let h = Harness::new();
    let mut certain = MassBreakdown::ZERO;
    certain.set(StateClass::EligibleHuman, 1.0);
    let model = Scripted::returning(*h.release(), certain);
    // abstention is off here so the coverage cap, not the abstention gate, is what limits the figure
    let est = Estimator::new(&model, h.fallback(), Some(h.release()), always_use());

    let low = segment(60_000).with_coverage(Coverage::from_milliseconds(
        6_000,
        60_000,
        SourceCoverage::from_kinds([SourceKind::Editor]),
        1,
    ));
    let estimate = est.estimate(&low);
    assert!(
        estimate.has_reason(ReasonCode::CoverageCap),
        "{}",
        describe(&estimate)
    );
    assert!(
        estimate.eligible_human_ppm <= 100_000,
        "a model claimed more than was observed: {}",
        describe(&estimate)
    );
    assert!(
        estimate.unknown_ppm >= 900_000,
        "unobserved time must stay unknown: {}",
        describe(&estimate)
    );
    assert!(estimate.has_reason(ReasonCode::UnobservedGap));
    assert_eq!(estimate.total_ppm(), u64::from(PPM_UNIT));

    // a segment with no observation at all credits nothing, and the time stays unknown
    let blind = est.estimate(&common::blind_segment(60_000));
    assert_eq!(blind.eligible_human_ppm, 0, "{}", describe(&blind));
    assert_eq!(
        blind.unknown_ppm, PPM_UNIT,
        "unobserved time is unknown, never absent"
    );
    assert!(
        blind.has_reason(ReasonCode::CoverageCap),
        "{}",
        describe(&blind)
    );
}

/// With the shipped thresholds, thin coverage abstains first and the cap cannot be skipped.
#[test]
fn thin_coverage_abstains_before_a_model_can_be_used() {
    let h = Harness::new();
    let model = Scripted::returning(*h.release(), human_masses());
    let est = h.estimator(&model);
    let low = segment(60_000).with_coverage(Coverage::from_milliseconds(
        6_000,
        60_000,
        SourceCoverage::from_kinds([SourceKind::Editor]),
        1,
    ));
    let estimate = est.estimate(&low);
    assert_eq!(estimate.produced_by, EstimateSource::ApprovedFallback);
    assert!(
        estimate.has_reason(ReasonCode::AbstainedLowCoverage),
        "{}",
        describe(&estimate)
    );
    // the fallback sees no human activity at all here, so the tenth that was observed stays unknown
    assert_eq!(estimate.eligible_human_ppm, 0, "{}", describe(&estimate));
    assert_eq!(estimate.unknown_ppm, PPM_UNIT);

    // the same segment with a recorded edit earns only its observed tenth, capped by coverage
    let edited = est.estimate(&low.with_feature(Feature::HumanEditCount, 4.0));
    assert!(
        edited.has_reason(ReasonCode::AbstainedLowCoverage),
        "{}",
        describe(&edited)
    );
    assert_eq!(edited.eligible_human_ppm, 100_000, "{}", describe(&edited));
    assert!(
        edited.has_reason(ReasonCode::CoverageCap),
        "{}",
        describe(&edited)
    );
}

// --- policy lanes ---------------------------------------------------------------------------------

/// Under the shipped strict policy, delegated mass is reported as routine: strict cannot mint it.
#[test]
fn strict_policy_refuses_to_credit_delegated_time() {
    let h = Harness::new();
    let mut masses = MassBreakdown::ZERO;
    masses.set(StateClass::EligibleDelegated, 0.8);
    masses.set(StateClass::Unknown, 0.2);
    let model = Scripted::returning(*h.release(), masses);
    let input = agent_linked_segment(60_000);

    let strict = h
        .estimator_with(&model, always_use_strict())
        .estimate(&input);
    assert_eq!(strict.eligible_delegated_ppm, 0, "{}", describe(&strict));
    assert_eq!(strict.eligible_human_ppm, 0);
    assert_eq!(strict.unknown_ppm, 200_000);
    assert!(strict.has_reason(ReasonCode::StrictPolicyHumanOnly));
    assert!(strict.total_ppm() <= u64::from(PPM_UNIT));

    // the same model under a delegation-inclusive policy does report it, so the lane is real
    let inclusive = h
        .estimator_with(&model, always_use_delegating())
        .estimate(&input);
    assert_eq!(
        inclusive.eligible_delegated_ppm,
        800_000,
        "{}",
        describe(&inclusive)
    );
    assert!(!inclusive.has_reason(ReasonCode::StrictPolicyHumanOnly));
    assert_eq!(inclusive.total_ppm(), u64::from(PPM_UNIT));
    assert_eq!(PolicyMode::default(), PolicyMode::Strict);
    assert_eq!(PolicyMode::Strict.as_str(), "strict");
    assert_eq!(config().policy, PolicyMode::Strict);
}

/// Delegation needs a task link whatever the model says, so an unlinked agent run earns nothing.
#[test]
fn an_unlinked_agent_run_earns_no_delegated_credit() {
    let h = Harness::new();
    let mut masses = MassBreakdown::ZERO;
    masses.set(StateClass::EligibleDelegated, 0.8);
    masses.set(StateClass::Unknown, 0.2);
    let model = Scripted::returning(*h.release(), masses);
    let est = Estimator::new(
        &model,
        h.fallback(),
        Some(h.release()),
        always_use_delegating(),
    );
    assert!(est.config().delegation_requires_task_link);

    let unlinked = est.estimate(&agent_only_segment(60_000));
    assert_eq!(
        unlinked.eligible_delegated_ppm,
        0,
        "{}",
        describe(&unlinked)
    );
    assert!(
        unlinked.has_reason(ReasonCode::NoAdmissibleEvidence),
        "{}",
        describe(&unlinked)
    );

    let linked = est.estimate(&agent_linked_segment(60_000));
    assert_eq!(
        linked.eligible_delegated_ppm,
        800_000,
        "a linked run earned nothing: {}",
        describe(&linked)
    );
    assert!(!linked.has_reason(ReasonCode::NoAdmissibleEvidence));

    // with the requirement switched off, the link stops mattering: the flag is what gates it
    let mut loose_config = always_use_delegating();
    loose_config.delegation_requires_task_link = false;
    let loose = Estimator::new(&model, h.fallback(), Some(h.release()), loose_config);
    let mut observed_but_unlinked = agent_linked_segment(60_000);
    observed_but_unlinked.task_link = None;
    let unlinked_loose = loose.estimate(&observed_but_unlinked);
    assert_eq!(
        unlinked_loose.eligible_delegated_ppm,
        800_000,
        "{}",
        describe(&unlinked_loose)
    );
}

// --- selective abstention (9.2) --------------------------------------------------------------------

/// A segment thinner than the coverage floor is abstained on instead of guessed.
#[test]
fn a_thin_segment_is_abstained_on_rather_than_guessed() {
    let h = Harness::new();
    let model = Scripted::returning(*h.release(), human_masses());
    let est = h.estimator(&model);

    let estimate = est.estimate(&thin_segment(60_000));
    assert!(
        estimate.has_reason(ReasonCode::AbstainedLowCoverage),
        "a thin segment was answered with confidence: {}",
        describe(&estimate)
    );
    assert_eq!(estimate.produced_by, EstimateSource::ApprovedFallback);
    assert_eq!(
        model.calls(),
        1,
        "abstention happens after the model answered"
    );
    assert!(
        estimate.eligible_human_ppm <= 100_000,
        "{}",
        describe(&estimate)
    );
}

/// An unsure model abstains too: high entropy is reported, not averaged into a confident number.
#[test]
fn an_unsure_model_abstains_and_says_so() {
    let h = Harness::new();
    let mut flat = MassBreakdown::ZERO;
    for class in StateClass::ALL {
        flat.set(class, 1.0 / 6.0);
    }
    assert_eq!(
        flat.uncertainty_ppm(),
        PPM_UNIT,
        "a flat vector is maximally unsure"
    );
    let model = Scripted::returning(*h.release(), flat);
    let est = h.estimator(&model);

    let estimate = est.estimate(&human_segment(60_000));
    assert!(
        estimate.has_reason(ReasonCode::AbstainedUncertain),
        "a flat model was used: {}",
        describe(&estimate)
    );
    assert_eq!(estimate.produced_by, EstimateSource::ApprovedFallback);
    assert_eq!(
        estimate.eligible_human_ppm, PPM_UNIT,
        "the fallback decided"
    );
}

/// A segment below the minimum length is abstained on, and the reason names coverage as the cause.
#[test]
fn a_very_short_segment_is_abstained_on() {
    let h = Harness::new();
    let model = Scripted::returning(*h.release(), human_masses());
    let estimate = h.estimator(&model).estimate(&human_segment(1_000));
    assert!(
        estimate.has_reason(ReasonCode::AbstainedLowCoverage),
        "a one-second segment was used: {}",
        describe(&estimate)
    );
    assert_eq!(estimate.produced_by, EstimateSource::ApprovedFallback);
}

// --- every estimate is well-formed ---------------------------------------------------------------

/// Whatever the model returns and whatever the segment looks like, the estimate closes at one segment.
#[test]
fn an_estimate_is_always_consistent_and_never_mints_time() {
    let inputs = [
        human_segment(60_000),
        agent_only_segment(60_000),
        agent_linked_segment(60_000),
        thin_segment(60_000),
        common::blind_segment(60_000),
        segment(1_000),
        human_segment(60_000).with_gates(gate(true, false, false)),
        human_segment(60_000).with_gates(gate(true, true, false)),
        human_segment(60_000).with_gates(gate(false, false, true)),
        segment(86_400_000),
        segment(60_000).with_end(DEFAULT_START_MS),
        SegmentInput::new(0, 1_000, project()),
    ];
    let outputs = [
        human_masses(),
        MassBreakdown::ZERO,
        over_one_masses(),
        nan_masses(),
        {
            let mut m = MassBreakdown::ZERO;
            m.set(StateClass::Absence, 1.0);
            m
        },
    ];
    let configs = [config(), always_use(), always_use_delegating()];
    let mut refused = 0;
    let mut supported = 0;
    for masses in outputs {
        for cfg in &configs {
            let h = Harness::new();
            let model = Scripted::returning(*h.release(), masses);
            let est = h.estimator_with(&model, cfg.clone());
            for input in &inputs {
                let estimate = est.estimate(input);
                assert!(
                    estimate.total_ppm() <= u64::from(PPM_UNIT),
                    "the lanes held {}: {}",
                    estimate.total_ppm(),
                    describe(&estimate)
                );
                assert_eq!(estimate.project, input.project);
                assert_eq!(estimate.start_ms, input.start_ms);
                assert_eq!(estimate.end_ms, input.end_ms);
                assert_eq!(estimate.coverage, input.coverage);
                assert_eq!(estimate.release, *h.release());
                assert!(!estimate.reasons.is_empty(), "an estimate with no reason");
                if estimate.status == EstimateStatus::Unavailable {
                    refused += 1;
                    assert!(estimate.has_reason(ReasonCode::SegmentRejected));
                    assert_eq!(estimate.total_ppm(), 0);
                } else {
                    assert!(estimate.is_consistent(), "{}", describe(&estimate));
                }
                if estimate.status == EstimateStatus::Supported {
                    supported += 1;
                    assert_eq!(estimate.produced_by, EstimateSource::LearnedModel);
                }
            }
        }
    }
    assert!(
        refused > 0,
        "a zero-length segment was accepted as an estimate"
    );
    assert!(supported > 0, "no path ever reached a supported figure");
}

/// A batch is the same figures as the individual calls, in input order.
#[test]
fn batching_matches_the_single_call() {
    let h = Harness::new();
    let model = Scripted::returning(*h.release(), human_masses());
    let est = h.estimator(&model);
    let inputs = vec![
        human_segment(60_000),
        agent_only_segment(45_000),
        human_segment(15_000),
    ];
    let batched = est.estimate_all(&inputs);
    assert_eq!(batched.len(), inputs.len());
    let calls_before = model.calls();
    for (got, input) in batched.iter().zip(&inputs) {
        let single = est.estimate(input);
        assert_eq!(golden(&single), golden(got), "batch and single disagree");
        assert_eq!(single.reasons, got.reasons);
        assert_eq!(single.status, got.status);
        assert_eq!(single.produced_by, got.produced_by);
    }
    assert!(model.calls() > calls_before, "the batch consulted no model");
}

/// Nothing about an estimate depends on when it was computed, or how often it was computed before.
#[test]
fn the_same_inputs_always_produce_the_same_estimate() {
    let input = human_segment(60_000);
    let mut digests = Vec::new();
    for _ in 0..3 {
        let h = Harness::new();
        let model = Scripted::returning(*h.release(), human_masses());
        let estimate = h.estimator(&model).estimate(&input);
        digests.push(golden(&estimate));
    }
    assert_eq!(digests[0], digests[1], "an estimate was not stable");
    assert_eq!(digests[1], digests[2], "an estimate was not stable");
}

/// The estimator's release, the fallback's own release and a manifest's id are distinct, and an estimate
/// names the one the estimator was pinned to.
#[test]
fn the_pinned_release_is_the_one_an_estimate_names() {
    let fallback_model = BaselineModel::strict();
    let h = Harness::pinned(scripted_release());
    assert_ne!(fallback_model.release(), &scripted_release());
    let model = Scripted::returning(scripted_release(), human_masses());
    let estimate = h.estimator(&model).estimate(&human_segment(60_000));
    assert_eq!(estimate.release, scripted_release());
    assert!(estimate.release.is_complete());
    assert_eq!(estimate.release.missing_part(), None);
    assert_eq!(
        estimate.release.fingerprint().to_hex(),
        scripted_release().fingerprint().to_hex()
    );
    // the fallback's own id has no calibration part, so it is not a complete release
    assert!(!fallback_model.release().is_complete());
    assert_eq!(fallback_model.release().missing_part(), Some("calibration"));
}

/// A gate flag with no other evidence still decides: the gate path needs neither a model nor features.
#[test]
fn gates_decide_for_an_evidence_free_segment() {
    let h = Harness::new();
    let model = Scripted::returning(*h.release(), human_masses());
    let est = h.estimator(&model);
    let bare = segment(60_000).with_gates(HardGates {
        known_absent: true,
        ..HardGates::none()
    });
    let estimate = est.estimate(&bare);
    assert_eq!(model.calls(), 0);
    assert_eq!(estimate.eligible_human_ppm, 0);
    assert_eq!(
        estimate.status,
        EstimateStatus::Limited,
        "nothing in the records contradicted the gate: {}",
        describe(&estimate)
    );
    assert!(estimate.has_reason(ReasonCode::KnownAbsent));
    assert_eq!(estimate.unknown_ppm, 0, "an absence is booked as absence");
}

/// A lock says the person left, not that their agent stopped. Strict still credits nothing (D01, D02).
#[test]
fn a_known_absence_keeps_delegated_work_and_drops_human_time() {
    let h = Harness::new();
    let mut masses = MassBreakdown::ZERO;
    masses.set(StateClass::EligibleHuman, 0.1);
    masses.set(StateClass::EligibleDelegated, 0.8);
    masses.set(StateClass::Unknown, 0.1);
    let model = Scripted::returning(*h.release(), masses);
    let mut input = agent_linked_segment(60_000);
    input.gates.known_absent = true;

    let delegated = h
        .estimator_with(&model, always_use_delegating())
        .estimate(&input);
    assert_eq!(delegated.eligible_human_ppm, 0, "{}", describe(&delegated));
    assert_eq!(delegated.eligible_delegated_ppm, 800_000);
    assert!(delegated.has_reason(ReasonCode::KnownAbsent));

    let strict = h
        .estimator_with(&model, always_use_strict())
        .estimate(&input);
    assert_eq!(strict.eligible_human_ppm + strict.eligible_delegated_ppm, 0);
}

/// Delegated credit needs observed execution, direction before it and an assessment after it (D04, D05).
#[test]
fn delegated_work_waits_for_evaluation_and_never_exceeds_execution() {
    let h = Harness::new();
    let mut masses = MassBreakdown::ZERO;
    masses.set(StateClass::EligibleDelegated, 0.8);
    masses.set(StateClass::Unknown, 0.2);
    let model = Scripted::returning(*h.release(), masses);
    let estimator = h.estimator_with(&model, always_use_delegating());

    let unreviewed = agent_linked_segment(60_000).with_feature(Feature::TaskEvaluated, 0.0);
    let pending = estimator.estimate(&unreviewed);
    assert_eq!(pending.eligible_delegated_ppm, 0);
    assert!(
        pending.has_reason(ReasonCode::EvaluationPending),
        "{}",
        describe(&pending)
    );

    let undirected = agent_linked_segment(60_000).with_feature(Feature::TaskHumanActionCount, 0.0);
    assert_eq!(estimator.estimate(&undirected).eligible_delegated_ppm, 0);

    let quarter = agent_linked_segment(60_000).with_execution_ms(15_000);
    assert_eq!(estimator.estimate(&quarter).eligible_delegated_ppm, 250_000);

    let silent = agent_linked_segment(60_000).with_execution_ms(0);
    assert_eq!(estimator.estimate(&silent).eligible_delegated_ppm, 0);
}

/// A quiet stretch within the person's reach was not observed, yet a model may estimate it. Without that permission
/// the same stretch claims nothing.
#[test]
fn an_unobserved_stretch_is_estimated_only_where_inference_is_admissible() {
    let h = Harness::new();
    let model = Scripted::returning(*h.release(), human_masses());
    let est = h.estimator(&model);
    let quiet = human_segment(120_000).with_coverage(Coverage::none());

    let refused = est.estimate(&quiet);
    assert_eq!(refused.eligible_human_ppm, 0, "{}", describe(&refused));

    let allowed = est.estimate(&quiet.clone().with_admissible_ms(120_000));
    assert_eq!(
        allowed.produced_by,
        EstimateSource::LearnedModel,
        "{}",
        describe(&allowed)
    );
    assert!(allowed.eligible_human_ppm > 0, "{}", describe(&allowed));
    assert_eq!(allowed.coverage.observed_ppm, 0);
}
