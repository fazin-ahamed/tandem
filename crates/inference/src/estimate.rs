// SPDX-License-Identifier: AGPL-3.0-only
//! What one segment is worth, in integer parts per million (PRD v4 7.2, 7.3, 9.4, 11.2).
//!
//! Models answer in floating point; the ledger never sees floating point. Everything here is the
//! boundary: exclusive masses get validated, then quantized with one documented rule (round half to
//! even), and the estimate carries a status and reason codes rather than a verdict. A weight is an
//! estimate of eligible duration, never a claim about which seconds qualified.

use crate::release::ReleaseId;
use crate::segment::{Coverage, SegmentInput};
use serde::{Deserialize, Serialize};
use std::fmt;
use uuid::Uuid;

/// One million parts per million is a whole segment.
pub const PPM_UNIT: u32 = 1_000_000;
/// The quantizer is part of a frozen release (6.5): changing it changes every ledger.
pub const QUANTIZER_VERSION: &str = "ppm-half-to-even-v1";
/// Bump when a reason code is added, renamed or re-meant. Codes travel in evidence records.
pub const REASON_CODES_VERSION: u32 = 2;

/// The mutually exclusive state classes of the contract in 7.2. Exactly one of these describes a
/// moment, and only the first two can ever be credited.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StateClass {
    /// Human engagement the approved policy counts.
    EligibleHuman,
    /// Delegation the approved policy counts, when it counts any.
    EligibleDelegated,
    /// Observed work the policy does not count.
    Routine,
    /// Observed work on something else.
    Unrelated,
    /// The records cannot say.
    Unknown,
    /// The person was known to be away.
    Absence,
}

impl StateClass {
    pub const ALL: [StateClass; 6] = [
        StateClass::EligibleHuman,
        StateClass::EligibleDelegated,
        StateClass::Routine,
        StateClass::Unrelated,
        StateClass::Unknown,
        StateClass::Absence,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            StateClass::EligibleHuman => "eligible_human",
            StateClass::EligibleDelegated => "eligible_delegated",
            StateClass::Routine => "routine",
            StateClass::Unrelated => "unrelated",
            StateClass::Unknown => "unknown",
            StateClass::Absence => "absence",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        StateClass::ALL.into_iter().find(|c| c.as_str() == name)
    }

    pub fn index(self) -> usize {
        StateClass::ALL
            .into_iter()
            .position(|c| c == self)
            .expect("closed vocabulary")
    }
}

/// Exclusive masses over the state classes, before quantization. A model returns these, never ppm.
#[derive(Clone, Copy, PartialEq)]
pub struct MassBreakdown {
    values: [f64; StateClass::ALL.len()],
}

impl MassBreakdown {
    pub const ZERO: MassBreakdown = MassBreakdown { values: [0.0; 6] };

    pub fn new(values: [f64; 6]) -> Self {
        MassBreakdown { values }
    }

    /// From unnormalized scores, in `StateClass::ALL` order.
    pub fn from_scores(scores: &[f64]) -> Option<Self> {
        Self::from_declared(&StateClass::ALL, scores)
    }

    /// Softmax over a subset of the classes, in the order the caller declares them. This is the one
    /// documented rule a model uses: subtract the maximum so a large score cannot overflow, exponentiate
    /// and accumulate in the declared order so the sum is reproducible, divide at the end. A class the
    /// caller leaves out takes zero mass, which is what lets a two class model still total one segment.
    pub fn from_declared(classes: &[StateClass], scores: &[f64]) -> Option<Self> {
        if classes.is_empty()
            || classes.len() != scores.len()
            || classes.len() > StateClass::ALL.len()
        {
            return None;
        }
        if classes
            .iter()
            .enumerate()
            .any(|(i, class)| classes[i + 1..].contains(class))
        {
            return None;
        }
        if !scores.iter().all(|s| s.is_finite()) {
            return None;
        }
        let top = scores.iter().fold(f64::NEG_INFINITY, |a, &b| a.max(b));
        let mut exponentials = [0.0f64; 6];
        let mut total = 0.0f64;
        for (i, score) in scores.iter().enumerate() {
            let e = (score - top).exp();
            exponentials[i] = e;
            total += e;
        }
        if !total.is_finite() || total <= 0.0 {
            return None;
        }
        let mut values = [0.0f64; 6];
        for (class, e) in classes.iter().zip(exponentials) {
            values[class.index()] = e / total;
        }
        Some(MassBreakdown { values })
    }

    pub fn get(&self, class: StateClass) -> f64 {
        self.values[class.index()]
    }

    pub fn set(&mut self, class: StateClass, value: f64) {
        self.values[class.index()] = value;
    }

    pub fn classes(&self) -> &[f64; 6] {
        &self.values
    }

    pub fn total(&self) -> f64 {
        self.values.iter().fold(0.0f64, |a, b| a + b)
    }

    pub fn all_finite(&self) -> bool {
        self.values.iter().all(|v| v.is_finite())
    }

    pub fn any_negative(&self) -> bool {
        self.values.iter().any(|v| *v < 0.0)
    }

    /// Normalized Shannon entropy in ppm: 0 for a certain mass, 1_000_000 for a flat one. It is the
    /// uncertainty selective prediction reads (9.2), and it is not a confidence interval.
    pub fn uncertainty_ppm(&self) -> u32 {
        let total = self.total();
        if !total.is_finite() || total <= 0.0 {
            return PPM_UNIT;
        }
        let mut entropy = 0.0f64;
        for value in self.values {
            let share = value / total;
            if share > 0.0 {
                entropy -= share * share.ln();
            }
        }
        let ceiling = (StateClass::ALL.len() as f64).ln();
        let normalized = (entropy / ceiling).clamp(0.0, 1.0);
        quantize_ppm(normalized)
    }

    /// The two lanes a caller might credit, added.
    pub fn credited(&self) -> f64 {
        self.get(StateClass::EligibleHuman) + self.get(StateClass::EligibleDelegated)
    }

    pub fn quantized(&self) -> [u32; 6] {
        quantize_masses(&self.values)
            .try_into()
            .expect("one ppm figure per state class")
    }
}

impl fmt::Debug for MassBreakdown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut first = true;
        f.write_str("MassBreakdown(")?;
        for class in StateClass::ALL {
            if !first {
                f.write_str(" ")?;
            }
            first = false;
            write!(f, "{}={:.6}", class.as_str(), self.get(class))?;
        }
        f.write_str(")")
    }
}

/// Round half to even, the rule the release freezes. `None` for a value that is not a fraction.
pub fn ppm_of_fraction(fraction: f64) -> Option<u32> {
    if !fraction.is_finite() {
        return None;
    }
    let scaled = fraction * f64::from(PPM_UNIT);
    let floored = scaled.floor();
    let rest = scaled - floored;
    let rounded = if rest > 0.5 {
        floored + 1.0
    } else if rest < 0.5 {
        floored
    } else if floored % 2.0 == 0.0 {
        floored
    } else {
        floored + 1.0
    };
    if rounded < 0.0 || rounded > f64::from(PPM_UNIT) {
        return None;
    }
    Some(rounded as u32)
}

/// `ppm_of_fraction` with the out-of-range answer forced to zero, for a caller that already checked.
pub fn quantize_ppm(fraction: f64) -> u32 {
    ppm_of_fraction(fraction).unwrap_or(0)
}

/// Quantize exclusive masses together. If rounding makes the total exceed one segment, the excess
/// comes off the largest values first, ties broken by class order, so the result never depends on
/// HashMap luck or iteration history (7.3).
pub fn quantize_masses(values: &[f64]) -> Vec<u32> {
    let mut out: Vec<u32> = values.iter().map(|v| quantize_ppm(*v)).collect();
    let mut total: u64 = out.iter().map(|v| u64::from(*v)).sum();
    let unit = u64::from(PPM_UNIT);
    if total <= unit {
        return out;
    }
    let mut excess = total - unit;
    let mut order: Vec<usize> = (0..out.len()).collect();
    order.sort_by(|a, b| out[*b].cmp(&out[*a]).then(a.cmp(b)));
    for index in order {
        if excess == 0 {
            break;
        }
        let take = excess.min(u64::from(out[index]));
        out[index] -= take as u32;
        excess -= take;
    }
    total = out.iter().map(|v| u64::from(*v)).sum();
    debug_assert!(total <= unit);
    out
}

/// `len_ms * ppm / 1_000_000`, floored, in i128 so a day times a million cannot overflow (7.3).
/// This is the per-segment weight; the ledger's prefix integral is the server's, not ours.
pub fn scale_milliseconds(len_ms: i64, ppm: u32) -> i64 {
    let product = i128::from(len_ms) * i128::from(ppm);
    let divided = product / i128::from(PPM_UNIT);
    i64::try_from(divided).unwrap_or(if len_ms < 0 { i64::MIN } else { i64::MAX })
}

/// How much of the segment each lane covers, in milliseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LaneMilliseconds {
    pub eligible_human_ms: i64,
    pub eligible_delegated_ms: i64,
    pub unknown_ms: i64,
}

/// Whether the records support the figure. This is coverage, never a judgment about a person (9.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EstimateStatus {
    /// The release's model decided, with enough evidence to say so.
    Supported,
    /// A figure exists but rests on a fallback, thin evidence or a capped weight.
    Limited,
    /// The records contradict each other, so the gate decided and nothing was invented.
    Conflicting,
    /// Nothing could be computed. The lanes are zero because there is no estimate, not because
    /// the answer is zero.
    Unavailable,
}

impl EstimateStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            EstimateStatus::Supported => "supported",
            EstimateStatus::Limited => "limited",
            EstimateStatus::Conflicting => "conflicting",
            EstimateStatus::Unavailable => "unavailable",
        }
    }
}

/// Which path produced the figure. A program may show model figures; a fallback is labeled as one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EstimateSource {
    LearnedModel,
    ApprovedFallback,
}

macro_rules! reasons {
    ($($variant:ident = ($code:literal, $text:literal)),+ $(,)?) => {
        /// Why a segment looks like this. Codes are versioned by `REASON_CODES_VERSION` and the mapping
        /// stays readable; the text never quotes content.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "SCREAMING_SNAKE_CASE")]
        pub enum ReasonCode { $(#[serde(rename = $code)] $variant),+ }

        impl ReasonCode {
            pub fn code(self) -> &'static str {
                match self { $(ReasonCode::$variant => $code),+ }
            }

            /// One plain sentence for an evidence view.
            pub fn explain(self) -> &'static str {
                match self { $(ReasonCode::$variant => $text),+ }
            }
        }
    };
}

reasons!(
    ModelSupported = ("MODEL_SUPPORTED", "The frozen model decided this segment."),
    BaselineFallback = (
        "BASELINE_FALLBACK",
        "The published baseline decided this segment instead of the model."
    ),
    ModelUnavailable = (
        "MODEL_UNAVAILABLE",
        "No model is loaded for this release, so the baseline decided."
    ),
    ModelIncompatible = (
        "MODEL_INCOMPATIBLE",
        "The model does not match the frozen feature schema, so the baseline decided."
    ),
    ModelFailed = (
        "MODEL_FAILED",
        "The model returned an error, so the baseline decided."
    ),
    ModelOutputRejected = (
        "MODEL_OUTPUT_REJECTED",
        "The model returned masses that failed validation, so they were discarded."
    ),
    AbstainedLowCoverage = (
        "ABSTAINED_LOW_COVERAGE",
        "Too little of the segment was observed, so the model abstained to the baseline."
    ),
    AbstainedUncertain = (
        "ABSTAINED_UNCERTAIN",
        "The model was unsure, so it abstained to the baseline."
    ),
    KnownAbsent = (
        "KNOWN_ABSENT",
        "The screen was locked, asleep or paused, so no human time is credited."
    ),
    RemoteActivityLinked = (
        "REMOTE_ACTIVITY_LINKED",
        "Independently observed remote activity speaks for a locked device."
    ),
    OtherProjectActive = (
        "OTHER_PROJECT_ACTIVE",
        "You were working on another project, so this one gets no time."
    ),
    UnobservedGap = (
        "UNOBSERVED_GAP",
        "Part of the segment was never observed, so it stays unknown."
    ),
    EvaluationPending = (
        "EVALUATION_PENDING",
        "Nobody has checked this agent work yet, so it is not credited for now."
    ),
    CoverageCap = (
        "COVERAGE_CAP",
        "Credit was capped at the fraction of the segment that was observed."
    ),
    ConflictingEvidence = (
        "CONFLICTING_EVIDENCE",
        "The gate says one thing and the activity says another."
    ),
    StrictPolicyHumanOnly = (
        "STRICT_POLICY_HUMAN_ONLY",
        "This policy credits human time only, so delegated mass is not reported."
    ),
    DirectActivity = ("DIRECT_ACTIVITY", "Observed activity supports engagement."),
    AgentRunOnly = (
        "AGENT_RUN_ONLY",
        "Only agent execution was observed, which this policy does not credit."
    ),
    NoAdmissibleEvidence = (
        "NO_ADMISSIBLE_EVIDENCE",
        "Nothing in the records supports a claim either way."
    ),
    SegmentRejected = (
        "SEGMENT_REJECTED",
        "The segment was not well formed, so nothing was computed."
    ),
);

/// One segment's figure, as the server hands it to a ledger.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SegmentEstimate {
    pub start_ms: i64,
    pub end_ms: i64,
    pub project: Uuid,
    pub eligible_human_ppm: u32,
    pub eligible_delegated_ppm: u32,
    pub unknown_ppm: u32,
    pub coverage: Coverage,
    pub status: EstimateStatus,
    pub produced_by: EstimateSource,
    /// Reason codes in the order they applied. Never empty for a non-supported figure.
    pub reasons: Vec<ReasonCode>,
    /// The release that decided. Two releases must never mix inside one ledger (6.5).
    pub release: ReleaseId,
}

impl SegmentEstimate {
    /// An estimate with nothing to report, for a segment that could not be computed.
    pub fn unavailable(input: &SegmentInput, release: ReleaseId) -> Self {
        SegmentEstimate {
            start_ms: input.start_ms,
            end_ms: input.end_ms,
            project: input.project,
            eligible_human_ppm: 0,
            eligible_delegated_ppm: 0,
            unknown_ppm: 0,
            coverage: input.coverage,
            status: EstimateStatus::Unavailable,
            produced_by: EstimateSource::ApprovedFallback,
            reasons: vec![ReasonCode::SegmentRejected],
            release,
        }
    }

    pub fn duration_ms(&self) -> i64 {
        self.end_ms.saturating_sub(self.start_ms).max(0)
    }

    pub fn total_ppm(&self) -> u64 {
        u64::from(self.eligible_human_ppm)
            + u64::from(self.eligible_delegated_ppm)
            + u64::from(self.unknown_ppm)
    }

    /// The invariant the allocator depends on: exclusive lanes never exceed one segment.
    pub fn is_consistent(&self) -> bool {
        self.total_ppm() <= u64::from(PPM_UNIT)
            && self.eligible_human_ppm <= PPM_UNIT
            && self.eligible_delegated_ppm <= PPM_UNIT
            && self.unknown_ppm <= PPM_UNIT
            && self.end_ms > self.start_ms
    }

    /// Milliseconds per lane, floored once from the segment length.
    pub fn milliseconds(&self) -> LaneMilliseconds {
        let len = self.duration_ms();
        LaneMilliseconds {
            eligible_human_ms: scale_milliseconds(len, self.eligible_human_ppm),
            eligible_delegated_ms: scale_milliseconds(len, self.eligible_delegated_ppm),
            unknown_ms: scale_milliseconds(len, self.unknown_ppm),
        }
    }

    pub fn has_reason(&self, reason: ReasonCode) -> bool {
        self.reasons.contains(&reason)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::segment::FeatureSchema;

    #[test]
    fn half_to_even_rounding_is_symmetric_and_stable() {
        // 0.5 ppm and 1.5 ppm both round to the even neighbour.
        assert_eq!(ppm_of_fraction(0.5e-6), Some(0));
        assert_eq!(ppm_of_fraction(1.5e-6), Some(2));
        assert_eq!(ppm_of_fraction(2.5e-6), Some(2));
        assert_eq!(ppm_of_fraction(3.5e-6), Some(4));
        assert_eq!(quantize_ppm(0.123456), 123_456);
        assert_eq!(quantize_ppm(0.9999995), 1_000_000);
        assert_eq!(ppm_of_fraction(1.0), Some(1_000_000));
        assert_eq!(ppm_of_fraction(-0.1), None);
        assert_eq!(ppm_of_fraction(1.1), None);
        assert_eq!(ppm_of_fraction(f64::NAN), None);
        assert_eq!(ppm_of_fraction(f64::INFINITY), None);
    }

    #[test]
    fn quantized_exclusive_masses_never_exceed_one_segment() {
        // Three thirds round to 333_333 each, which fits. Four quarters fit exactly.
        let even = quantize_masses(&[0.25, 0.25, 0.25, 0.25, 0.0, 0.0]);
        assert_eq!(even.iter().sum::<u32>(), 1_000_000);
        // 1/3 cannot be exact in ppm; the total must still hold.
        let thirds = quantize_masses(&[1.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0, 0.0, 0.0, 0.0]);
        assert!(thirds.iter().sum::<u32>() <= 1_000_000);
        // A mass of one plus rounding noise loses its excess from the largest class.
        let over = quantize_masses(&[0.9, 0.2, 0.0, 0.0, 0.0, 0.0]);
        assert_eq!(over, vec![800_000, 200_000, 0, 0, 0, 0]);
        // A negative class never borrows from another.
        let negative = quantize_masses(&[-0.5, 0.5, 0.5, 0.5, 0.0, 0.0]);
        assert_eq!(negative.iter().sum::<u32>(), 1_000_000);
        assert_eq!(negative[0], 0);
    }

    #[test]
    fn softmax_is_ordered_and_rejects_non_finite_scores() {
        let masses = MassBreakdown::from_scores(&[0.0, 0.0, 0.0, 0.0, 0.0, 0.0]).unwrap();
        assert_eq!(masses.total().round(), 1.0);
        assert_eq!(quantize_ppm(masses.get(StateClass::EligibleHuman)), 166_667);
        assert!(masses.uncertainty_ppm() > 999_000);

        let sure = MassBreakdown::from_scores(&[500.0, 0.0, 0.0, 0.0, 0.0, 0.0]).unwrap();
        assert_eq!(quantize_ppm(sure.get(StateClass::EligibleHuman)), 1_000_000);
        assert!(sure.uncertainty_ppm() < 1000);
        assert_eq!(
            MassBreakdown::from_scores(&[f64::NAN, 0.0, 0.0, 0.0, 0.0, 0.0]),
            None
        );
        assert_eq!(MassBreakdown::from_scores(&[0.0, 0.0]), None);
    }

    #[test]
    fn milliseconds_use_checked_arithmetic() {
        assert_eq!(scale_milliseconds(1000, 500_000), 500);
        assert_eq!(scale_milliseconds(999, 333_333), 332);
        assert_eq!(scale_milliseconds(86_400_000, 1_000_000), 86_400_000);
        assert_eq!(scale_milliseconds(0, 1_000_000), 0);
        assert_eq!(scale_milliseconds(-1000, 500_000), -500);
    }

    #[test]
    fn reasons_have_unique_codes_and_readable_text() {
        let all = [
            ReasonCode::ModelSupported,
            ReasonCode::BaselineFallback,
            ReasonCode::ModelUnavailable,
            ReasonCode::ModelIncompatible,
            ReasonCode::ModelFailed,
            ReasonCode::ModelOutputRejected,
            ReasonCode::AbstainedLowCoverage,
            ReasonCode::AbstainedUncertain,
            ReasonCode::KnownAbsent,
            ReasonCode::RemoteActivityLinked,
            ReasonCode::OtherProjectActive,
            ReasonCode::UnobservedGap,
            ReasonCode::CoverageCap,
            ReasonCode::ConflictingEvidence,
            ReasonCode::StrictPolicyHumanOnly,
            ReasonCode::DirectActivity,
            ReasonCode::AgentRunOnly,
            ReasonCode::NoAdmissibleEvidence,
            ReasonCode::SegmentRejected,
        ];
        let mut codes: Vec<&str> = all.iter().map(|r| r.code()).collect();
        assert!(
            codes
                .iter()
                .all(|c| c.to_uppercase() == *c && !c.is_empty()),
            "codes read as screaming snake case"
        );
        codes.sort_unstable();
        let unique = codes.len();
        codes.dedup();
        assert_eq!(codes.len(), unique, "every code is unique");
        for reason in all {
            assert!(!reason.explain().is_empty());
            assert!(
                reason.explain().chars().next().unwrap().is_uppercase(),
                "{} explains in a sentence",
                reason.code()
            );
        }
        assert_eq!(
            serde_json::to_string(&ReasonCode::KnownAbsent).unwrap(),
            "\"KNOWN_ABSENT\""
        );
    }

    #[test]
    fn an_estimate_reports_its_lanes_in_milliseconds() {
        let input = SegmentInput::new(0, 2000, Uuid::from_u128(3)).with_coverage(
            Coverage::from_milliseconds(1500, 2000, SourceCoverageLike::two(), 1),
        );
        let mut estimate = SegmentEstimate::unavailable(&input, release());
        estimate.status = EstimateStatus::Limited;
        estimate.eligible_human_ppm = 500_000;
        estimate.eligible_delegated_ppm = 250_000;
        estimate.unknown_ppm = 250_000;
        assert!(estimate.is_consistent());
        assert_eq!(estimate.total_ppm(), 1_000_000);
        assert_eq!(
            estimate.milliseconds(),
            LaneMilliseconds {
                eligible_human_ms: 1000,
                eligible_delegated_ms: 500,
                unknown_ms: 500,
            }
        );
        assert!(FeatureSchema::current().allows(crate::segment::Feature::HumanEditCount));
    }

    fn release() -> ReleaseId {
        ReleaseId::from_parts(
            crate::digest::Digest::sha256(b"engine"),
            crate::digest::Digest::sha256(b"feature"),
            crate::digest::Digest::sha256(b"model"),
            crate::digest::Digest::sha256(b"calibration"),
            crate::digest::Digest::sha256(b"policy"),
        )
    }

    struct SourceCoverageLike;
    impl SourceCoverageLike {
        fn two() -> crate::segment::SourceCoverage {
            crate::segment::SourceCoverage::from_kinds([
                crate::segment::SourceKind::Editor,
                crate::segment::SourceKind::AgentNative,
            ])
        }
    }
}
