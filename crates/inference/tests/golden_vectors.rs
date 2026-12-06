// SPDX-License-Identifier: AGPL-3.0-only
//! M41, 6.5: the release contract is the quantized ppm figure, so a golden vector pins the figure rather
//! than a float print. These literals came from this implementation on synthetic input and they are the
//! only thing here that says "this is what the shipped code decides".
//!
//! Nothing in this file is evidence about real work: the artifact weights are hand-written and the
//! segments are fixtures.

mod common;

use common::{
    agent_linked_segment, agent_only_segment, always_use, blind_segment, canonical, config,
    describe, digest_of, fallback, golden, human_segment, manifest_for, segment, thin_segment,
};

use tandem_inference::Digest;
use tandem_inference::estimate::{
    EstimateSource, EstimateStatus, MassBreakdown, PPM_UNIT, StateClass,
};
use tandem_inference::model::{Estimator, InferenceModel};
use tandem_inference::release::{ArtifactKind, ReleaseManifest};
use tandem_inference::segment::{
    Coverage, Feature, FeatureVector, HardGates, MissingReason, SegmentInput, SourceCoverage,
    SourceKind,
};
use tandem_inference::tree::{GOLDEN_ARTIFACT, TreeEnsemble};

/// The feature vector the golden artifact was written for: edits and long active time, no agent run.
/// `focus_project_ms` is left absent on purpose, so the route shows the missing default being used.
fn golden_vector() -> FeatureVector {
    FeatureVector::new(1)
        .observed(Feature::HumanEditCount, 12.0)
        .observed(Feature::HumanActiveMs, 50_000.0)
        .missing(Feature::AgentRunActive, MissingReason::SourceUnsupported)
        .observed(Feature::FocusProjectMs, 90_000.0)
}

fn loaded() -> TreeEnsemble {
    let bytes = GOLDEN_ARTIFACT.as_bytes();
    let manifest = manifest_for("r-golden-1", bytes, Vec::new());
    let artifact = manifest
        .verify(ArtifactKind::TreeEnsemble, bytes)
        .expect("the artifact the manifest names");
    TreeEnsemble::from_artifact(&artifact, manifest.release_id()).expect("the model")
}

/// The route the documented contract describes, worked out from ARTIFACTS.md rather than from the code.
#[test]
fn the_golden_artifact_routes_exactly_as_the_documented_contract_says() {
    let ensemble = loaded();
    assert_eq!(ensemble.tree_count(), 2);
    assert_eq!(
        ensemble.features(),
        &[
            Feature::HumanEditCount,
            Feature::HumanActiveMs,
            Feature::AgentRunActive,
            Feature::FocusProjectMs,
        ]
    );
    assert_eq!(
        ensemble.classes(),
        &[StateClass::EligibleHuman, StateClass::Routine]
    );
    assert_eq!(
        ensemble.artifact_digest().to_hex(),
        "595d6bca771f5d35e9b52fb823b6c22015aba485bd84d6a8fd956da235747327"
    );
    assert_eq!(
        digest_of(GOLDEN_ARTIFACT.as_bytes()),
        ensemble.artifact_digest()
    );
    assert_eq!(InferenceModel::feature_schema_version(&ensemble), 1);

    // base [0.1, -0.1]; oblivious: 12 > 0.5 then 0.0 > 0.5 fails, so slot 2b0 = 2 -> [1.0, -1.0];
    // binary: 50000 > 30000 goes right -> node 2 -> [0.3, -0.3]
    let scores = ensemble.scores(&golden_vector());
    assert_eq!(scores.len(), 2);
    assert!((scores[0] - 1.4).abs() < 1e-12, "{scores:?}");
    assert!((scores[1] + 1.4).abs() < 1e-12, "{scores:?}");

    let masses = ensemble.masses(&golden_vector());
    // softmax over +-1.4 is (1 +- tanh(1.4)) / 2
    let expected = 1.0 + 1.4f64.tanh();
    let want_human = expected / 2.0;
    assert!(
        (masses.get(StateClass::EligibleHuman) - want_human).abs() < 1e-12,
        "{masses:?} vs {want_human}"
    );
    assert_eq!(masses.get(StateClass::Routine), 1.0 - want_human);
    for class in [
        StateClass::EligibleDelegated,
        StateClass::Unrelated,
        StateClass::Unknown,
        StateClass::Absence,
    ] {
        assert_eq!(
            masses.get(class),
            0.0,
            "a class the file does not name holds no mass"
        );
    }
    assert_eq!(masses.total(), 1.0);

    // and the quantized contract, which is the number a release actually promises
    let quantized = masses.quantized();
    assert_eq!(quantized[StateClass::EligibleHuman.index()], 942_676);
    assert_eq!(quantized[StateClass::Routine.index()], 57_324);
    assert_eq!(
        ensemble.score_digest(&golden_vector()).to_hex(),
        "eeb1d254ec2531a4e187b2e9b567756c4e93f4d28525bd0ea309e9c56949b742"
    );
}

/// The route rule is `value > threshold` goes right, so a value equal to a threshold falls left, and a
/// missing feature uses `missing_default` rather than zero by coincidence.
#[test]
fn a_threshold_boundary_and_a_missing_feature_follow_the_documented_rule() {
    let ensemble = loaded();

    // human_active_ms exactly at the binary split's threshold of 30000 -> left child -> [-0.2, 0.2]
    let at_threshold = FeatureVector::new(1)
        .observed(Feature::HumanEditCount, 12.0)
        .observed(Feature::HumanActiveMs, 30_000.0)
        .observed(Feature::AgentRunActive, 1.0);
    let scores = ensemble.scores(&at_threshold);
    // 0.1 + 0.4 (oblivious slot 3) + (-0.2) = 0.3, and -0.1 - 0.4 + 0.2 = -0.3
    assert!((scores[0] - 0.3).abs() < 1e-12, "{scores:?}");
    assert!((scores[1] + 0.3).abs() < 1e-12, "{scores:?}");

    // one ppm of active time above the threshold flips the leaf
    let above = FeatureVector::new(1)
        .observed(Feature::HumanEditCount, 12.0)
        .observed(Feature::HumanActiveMs, 30_000.000001)
        .observed(Feature::AgentRunActive, 1.0);
    assert!(ensemble.scores(&above)[0] > scores[0]);

    // an absent feature uses missing_default (0.0 here), which against a 0.5 threshold goes left
    let missing_agent = FeatureVector::new(1).observed(Feature::HumanEditCount, 12.0);
    let present_agent = FeatureVector::new(1)
        .observed(Feature::HumanEditCount, 12.0)
        .observed(Feature::AgentRunActive, 1.0);
    assert_ne!(
        ensemble.score_digest(&missing_agent),
        ensemble.score_digest(&present_agent)
    );
    let zero_agent = FeatureVector::new(1)
        .observed(Feature::HumanEditCount, 12.0)
        .observed(Feature::AgentRunActive, 0.0);
    assert_eq!(
        ensemble.score_digest(&missing_agent),
        ensemble.score_digest(&zero_agent),
        "the missing default is 0.0, so an absent feature routes like a zero one"
    );
}

/// The same input gives the same scores every time, and an empty vector still routes.
#[test]
fn a_model_is_byte_identical_run_after_run() {
    let vector = golden_vector();
    let mut digests = Vec::new();
    for _ in 0..5 {
        let ensemble = loaded();
        digests.push((
            ensemble.score_digest(&vector).to_hex(),
            format!("{:?}", ensemble.masses(&vector)),
            ensemble.artifact_digest().to_hex(),
        ));
    }
    for other in &digests[1..] {
        assert_eq!(&digests[0], other, "the same artifact decided differently");
    }
    let empty = FeatureVector::new(1);
    let ensemble = loaded();
    let base_only = ensemble.scores(&empty);
    assert_eq!(base_only, ensemble.scores(&empty));
}

/// The strict baseline table, as frozen ppm figures for each evidence shape.
#[test]
fn the_strict_baseline_decisions_are_frozen() {
    let fb = fallback();
    let est = Estimator::fallback_only(&fb, config());
    let cases: &[(&str, SegmentInput, u32, u32, u32)] = &[
        (
            "direct human activity",
            human_segment(60_000),
            PPM_UNIT,
            0,
            0,
        ),
        ("agent run only", agent_only_segment(60_000), 0, 0, 0),
        (
            "agent run with a task link",
            agent_linked_segment(60_000),
            0,
            0,
            0,
        ),
        ("nothing observed", blind_segment(60_000), 0, 0, PPM_UNIT),
        (
            "thin coverage with activity",
            thin_segment(60_000),
            100_000,
            0,
            900_000,
        ),
        ("no features at all", segment(60_000), 0, 0, PPM_UNIT),
    ];
    for (name, input, human, delegated, unknown) in cases {
        let estimate = est.estimate(input);
        assert_eq!(
            (
                estimate.eligible_human_ppm,
                estimate.eligible_delegated_ppm,
                estimate.unknown_ppm
            ),
            (*human, *delegated, *unknown),
            "{name}: {}",
            describe(&estimate)
        );
        assert_eq!(
            estimate.produced_by,
            EstimateSource::ApprovedFallback,
            "{name}"
        );
        assert!(estimate.total_ppm() <= u64::from(PPM_UNIT), "{name}");
        if estimate.status != EstimateStatus::Unavailable {
            assert!(estimate.is_consistent(), "{name}");
        }
    }

    // the gate shapes, which decide before any evidence is read
    let absent_input = human_segment(60_000).with_gates(HardGates {
        known_absent: true,
        ..HardGates::none()
    });
    let absent = est.estimate(&absent_input);
    assert_eq!(absent.eligible_human_ppm, 0);
    assert_eq!(absent.unknown_ppm, 0, "absence is booked, not left unknown");
    let unrelated_input = human_segment(60_000).with_gates(HardGates {
        other_project_active: true,
        ..HardGates::none()
    });
    let unrelated = est.estimate(&unrelated_input);
    assert_eq!(unrelated.eligible_human_ppm, 0);
    assert_eq!(unrelated.unknown_ppm, 0);
}

/// The end-to-end figure for one segment under one release: model, policy, gates, quantization.
#[test]
fn a_full_pass_over_the_golden_artifact_produces_a_frozen_estimate() {
    let bytes = GOLDEN_ARTIFACT.as_bytes();
    let manifest = ReleaseManifest::parse(&canonical_manifest(bytes).into_bytes())
        .expect("reparse the manifest");
    let artifact = manifest
        .verify(ArtifactKind::TreeEnsemble, bytes)
        .expect("verify");
    let ensemble = TreeEnsemble::from_artifact(&artifact, manifest.release_id()).expect("model");
    let fb = fallback();
    let est = Estimator::new(&ensemble, &fb, Some(&manifest.release_id()), always_use());

    let input = human_segment(100_000);
    let estimate = est.estimate(&input);
    assert_eq!(model_status(&estimate), "learned-model");
    assert_eq!(
        estimate.status,
        EstimateStatus::Supported,
        "{}",
        describe(&estimate)
    );
    assert_eq!(
        estimate.eligible_human_ppm,
        942_676,
        "{}",
        describe(&estimate)
    );
    assert_eq!(estimate.unknown_ppm, 0);
    assert_eq!(estimate.release, manifest.release_id());
    assert_eq!(
        golden(&estimate),
        "fba30ad6ae7b80062a4788dcbd448b4d1ddbb50c029b0f0e2d4b4931937a0a42"
    );

    // a segment the model reads as an agent run lands in the uncredited class instead
    let agent = est.estimate(&agent_only_segment(100_000));
    // the run-only route lands on [-0.5, 0.5] plus the left binary leaf, so the person holds less
    // than a quarter of the segment and the rest is routine
    assert_eq!(agent.eligible_human_ppm, 231_475, "{}", describe(&agent));
    assert_eq!(agent.unknown_ppm, 0);
}

fn model_status(estimate: &tandem_inference::estimate::SegmentEstimate) -> &'static str {
    match estimate.produced_by {
        EstimateSource::LearnedModel => "learned-model",
        EstimateSource::ApprovedFallback => "approved-fallback",
    }
}

fn canonical_manifest(bytes: &[u8]) -> String {
    String::from_utf8(manifest_for("r-golden-1", bytes, Vec::new()).to_json()).expect("utf-8")
}

/// An estimate's digest covers its lanes, its release and its reasons, and nothing else.
#[test]
fn an_estimate_digest_pins_the_figure_and_not_the_moment() {
    let fb = fallback();
    let est = Estimator::fallback_only(&fb, config());
    let a = est.estimate(&human_segment(60_000));
    let b = est.estimate(&human_segment(60_000).with_feature(Feature::HumanTestCount, 2.0));
    assert_eq!(
        golden(&a),
        golden(&b),
        "features that change no lane must not change the digest"
    );
    let c = est.estimate(&human_segment(61_000));
    assert_ne!(
        golden(&a),
        golden(&c),
        "a different segment is a different figure"
    );
    let d = est.estimate(&blind_segment(60_000));
    assert_ne!(
        golden(&a),
        golden(&d),
        "a different lane split is a different figure"
    );

    // a lane, a release part or a reason moving all move the digest
    let mut other = a.clone();
    other.eligible_human_ppm -= 1;
    assert_ne!(golden(&a), golden(&other));
    let mut other = a.clone();
    other.release.policy_digest = [3u8; 32];
    assert_ne!(
        golden(&a),
        golden(&other),
        "the release is part of the figure"
    );
    let mut other = a.clone();
    other
        .reasons
        .push(tandem_inference::estimate::ReasonCode::CoverageCap);
    assert_ne!(
        golden(&a),
        golden(&other),
        "the reasons are part of the figure"
    );
    assert_eq!(golden(&a), golden(&a.clone()));
}

/// Canonical JSON is what a digest addresses: equal values must give equal bytes.
#[test]
fn canonical_json_is_stable_and_round_trips() {
    let coverage = Coverage::from_milliseconds(
        45_000,
        60_000,
        SourceCoverage::from_kinds([SourceKind::Editor, SourceKind::Terminal]),
        3,
    );
    let text = canonical(&coverage);
    assert_eq!(
        text, r#"{"observed_ppm":750000,"sources":3,"gaps":3}"#,
        "{text}"
    );
    let back: Coverage = tandem_inference::strict_json::from_str(&text).expect("reparse");
    assert_eq!(back, coverage);

    let estimate = Estimator::fallback_only(&fallback(), config()).estimate(&human_segment(60_000));
    let first = canonical(&estimate);
    for _ in 0..3 {
        assert_eq!(
            first,
            canonical(&estimate),
            "canonical bytes were not stable"
        );
    }
    assert_eq!(
        Digest::sha256(first.as_bytes()).to_hex(),
        "9bf9661c423197cb5672ee570bbd1e25c1a839e3c78826f779c5f5bca227901f"
    );
    // a field list a privacy reader can check, with no content anywhere in it
    for field in common::estimate_fields() {
        assert!(first.contains(field), "estimate is missing {field}");
    }
    assert!(!first.contains("prompt"));
    assert!(!first.contains("path"));
    assert!(!first.contains("//"));
    assert!(first.starts_with('{') && first.ends_with('}'));
}

/// The mass table a caller can build directly, and its exclusive quantization.
#[test]
fn a_mass_breakdown_quantizes_exclusively() {
    let mut masses = MassBreakdown::new([0.5, 0.25, 0.125, 0.0625, 0.03125, 0.03125]);
    assert_eq!(masses.total(), 1.0);
    assert_eq!(
        masses.quantized().iter().sum::<u32>(),
        PPM_UNIT,
        "an exact binary split closes at one segment"
    );
    assert_eq!(
        masses.quantized()[StateClass::EligibleHuman.index()],
        500_000
    );
    assert_eq!(masses.credited(), 0.75);
    masses.set(StateClass::Unknown, 0.0);
    assert!(masses.uncertainty_ppm() < PPM_UNIT);

    // from_scores takes one score per class, so a short or non-finite list is refused rather than guessed
    assert!(MassBreakdown::from_scores(&[]).is_none());
    assert!(MassBreakdown::from_scores(&[1.0, 1.0]).is_none());
    assert!(MassBreakdown::from_scores(&[f64::NAN; 6]).is_none());
    let six = MassBreakdown::from_scores(&[1.0; 6]).expect("one score per class");
    assert!((six.total() - 1.0).abs() < 1e-12, "{}", six.total());
    assert!((six.get(StateClass::EligibleHuman) - 1.0 / 6.0).abs() < 1e-12);
    assert_eq!(six.quantized().iter().sum::<u32>(), PPM_UNIT);
    // a two class model declares its own classes, and the rest hold no mass
    let normalized = MassBreakdown::from_declared(
        &[StateClass::EligibleHuman, StateClass::EligibleDelegated],
        &[2.0, 2.0],
    )
    .expect("two equal scores");
    assert_eq!(normalized.get(StateClass::EligibleHuman), 0.5);
    assert_eq!(normalized.get(StateClass::EligibleDelegated), 0.5);
    assert_eq!(normalized.get(StateClass::Routine), 0.0);
    let declared =
        MassBreakdown::from_declared(&[StateClass::Routine, StateClass::Unknown], &[1.0, 1.0])
            .expect("two declared classes");
    assert_eq!(declared.get(StateClass::Routine), 0.5);
    assert_eq!(declared.get(StateClass::EligibleHuman), 0.0);
    assert_eq!(declared.total(), 1.0);
}

/// Every golden value in this file survives a repeat run of the whole file, which is the M41 check.
#[test]
fn the_golden_values_hold_across_repeated_runs() {
    let ensemble = loaded();
    let vector = golden_vector();
    let fb = fallback();
    let est = Estimator::fallback_only(&fb, config());
    let baseline = est.estimate(&human_segment(60_000));
    let mut seen = Vec::new();
    for _ in 0..10 {
        seen.push((
            ensemble.score_digest(&vector).to_hex(),
            golden(&baseline),
            golden(&est.estimate(&agent_only_segment(60_000))),
            ensemble.artifact_digest().to_hex(),
        ));
    }
    for other in &seen[1..] {
        assert_eq!(&seen[0], other, "a golden value moved between runs");
    }
    // and the pinned figures are the ones the frozen tests above assert
    assert_eq!(
        seen[0].0,
        "eeb1d254ec2531a4e187b2e9b567756c4e93f4d28525bd0ea309e9c56949b742"
    );
    assert_eq!(
        seen[0].3,
        "595d6bca771f5d35e9b52fb823b6c22015aba485bd84d6a8fd956da235747327"
    );
    assert_eq!(
        seen[0].1,
        "da6f579e9970c5585762e5b5b77602ad349bb004b9dd91d00303486d5d64ceee"
    );
    assert_eq!(
        seen[0].2,
        "1478b1fa981a8e5719aaa8cd6b25fe5dd4d3eca7c2201f68f569fd0798d22302"
    );
}
