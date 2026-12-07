// SPDX-License-Identifier: AGPL-3.0-only
//! The approved fallback (PRD v4 7.4, 9.2, 11.2).
//!
//! When a model is absent, incompatible, unsure or wrong, a figure still has to come from somewhere. This
//! is that somewhere: the strict decision reproduced from gate flags and observed activity, with no learned
//! component, no thresholds tuned to a person, and no path that can invent time. It is a policy restatement,
//! so it exists even when no release is loaded.

use crate::digest::{Digest, DigestBuilder};
use crate::estimate::{MassBreakdown, StateClass};
use crate::model::{InferenceError, InferenceModel};
use crate::release::ReleaseId;
use crate::segment::{Feature, FeatureSchema, SegmentInput};

/// Which strict rules the fallback encodes. Changing the table below means changing this string.
pub const RULES_VERSION: &str = "baseline-strict-v1";

/// The gate-and-evidence decision table, reproduced from `strict-v1` semantics:
///
/// | Evidence in the segment | Mass |
/// | --- | --- |
/// | Known absence, no linked remote activity | Absence |
/// | Direct work on another project | Unrelated |
/// | Nothing observed at all | Unknown |
/// | Any direct human activity (edit, prompt, terminal, test, preview, active milliseconds) | EligibleHuman |
/// | Agent execution only | Routine, which strict does not credit |
/// | Anything else | Unknown |
///
/// Exactly one class holds the segment, so the masses always total one. Caps for coverage, policy lanes and
/// hard gates are applied by [`crate::model::Estimator`], which is what makes them impossible to bypass.
#[derive(Clone, Debug)]
pub struct BaselineModel {
    release: ReleaseId,
    schema: FeatureSchema,
}

impl BaselineModel {
    /// The fallback for a release whose policy digest is already published. Pass the real one; the
    /// fallback's numbers do not depend on it, but every estimate records it.
    pub fn new(policy_digest: Digest, schema: FeatureSchema) -> Self {
        let rules = rules_digest();
        BaselineModel {
            release: ReleaseId::from_parts(
                rules,
                schema.digest(),
                rules,
                Digest::ZERO,
                policy_digest,
            ),
            schema,
        }
    }

    /// The shipped fallback, whose policy part is the digest of these rules rather than a policy file.
    pub fn strict() -> Self {
        Self::new(rules_digest(), FeatureSchema::current())
    }

    pub fn schema(&self) -> &FeatureSchema {
        &self.schema
    }

    pub fn masses(&self, input: &SegmentInput) -> MassBreakdown {
        let mut masses = MassBreakdown::ZERO;
        if input.gates.known_absent && !input.gates.remote_activity_linked {
            masses.set(StateClass::Absence, 1.0);
            return masses;
        }
        if input.gates.other_project_active {
            masses.set(StateClass::Unrelated, 1.0);
            return masses;
        }
        if input.coverage.observed_ppm == 0 {
            masses.set(StateClass::Unknown, 1.0);
            return masses;
        }
        if direct_human_activity(input) {
            masses.set(StateClass::EligibleHuman, 1.0);
            return masses;
        }
        if input.features.value(Feature::AgentRunActive) == Some(1.0) {
            masses.set(StateClass::Routine, 1.0);
            return masses;
        }
        masses.set(StateClass::Unknown, 1.0);
        masses
    }
}

impl InferenceModel for BaselineModel {
    fn release(&self) -> &ReleaseId {
        &self.release
    }

    fn feature_schema_version(&self) -> u32 {
        self.schema.version
    }

    fn required_features(&self) -> &[Feature] {
        &[]
    }

    fn predict(&self, input: &SegmentInput) -> Result<MassBreakdown, InferenceError> {
        Ok(self.masses(input))
    }
}

/// Any direct observation of the person in the segment. A recorded missing flag never counts.
pub fn direct_human_activity(input: &SegmentInput) -> bool {
    let features = &input.features;
    [
        Feature::HumanEditCount,
        Feature::HumanPromptCount,
        Feature::HumanTerminalCount,
        Feature::HumanTestCount,
        Feature::HumanPreviewCount,
        Feature::HumanActiveMs,
    ]
    .into_iter()
    .any(|feature| features.value(feature).is_some_and(|v| v > 0.0))
}

/// The digest of these rules, so a release that changes the table cannot reuse an old id.
pub fn rules_digest() -> Digest {
    let mut builder = DigestBuilder::new();
    builder.text("baseline", RULES_VERSION);
    for (name, decision) in [
        ("known_absent", "absence"),
        ("other_project_active", "unrelated"),
        ("no_observation", "unknown"),
        ("direct_activity", "eligible_human"),
        ("agent_run_only", "routine"),
        ("otherwise", "unknown"),
    ] {
        builder.text(name, decision);
    }
    builder.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::segment::{Coverage, HardGates, SourceCoverage, SourceKind};
    use uuid::Uuid;

    fn project() -> Uuid {
        Uuid::from_u128(11)
    }

    fn seen() -> Coverage {
        Coverage::full(SourceCoverage::from_kinds([SourceKind::Editor]))
    }

    fn segment() -> SegmentInput {
        SegmentInput::new(0, 60_000, project()).with_coverage(seen())
    }

    #[test]
    fn the_table_answers_every_input() {
        let baseline = BaselineModel::strict();
        let cases: Vec<(SegmentInput, StateClass)> = vec![
            (
                segment().with_feature(Feature::HumanEditCount, 2.0),
                StateClass::EligibleHuman,
            ),
            (
                segment().with_feature(Feature::HumanActiveMs, 1000.0),
                StateClass::EligibleHuman,
            ),
            (
                segment().with_feature(Feature::AgentRunActive, 1.0),
                StateClass::Routine,
            ),
            (segment(), StateClass::Unknown),
            (
                segment().with_gates(HardGates {
                    known_absent: true,
                    ..HardGates::default()
                }),
                StateClass::Absence,
            ),
            (
                segment().with_gates(HardGates {
                    other_project_active: true,
                    ..HardGates::default()
                }),
                StateClass::Unrelated,
            ),
            (SegmentInput::new(0, 60_000, project()), StateClass::Unknown),
        ];
        for (input, expected) in cases {
            let masses = baseline.masses(&input);
            assert_eq!(
                masses.quantized()[expected.index()],
                1_000_000,
                "expected {} for {:?}",
                expected.as_str(),
                input.features.entries()
            );
            assert_eq!(masses.total(), 1.0, "one class holds the whole segment");
        }
    }

    #[test]
    fn absence_beats_activity_and_a_link_is_the_only_way_past_it() {
        let baseline = BaselineModel::strict();
        let locked = segment()
            .with_feature(Feature::HumanEditCount, 5.0)
            .with_gates(HardGates {
                known_absent: true,
                ..HardGates::default()
            });
        assert_eq!(baseline.masses(&locked).get(StateClass::Absence), 1.0);
        let remote = segment().with_gates(HardGates {
            known_absent: true,
            remote_activity_linked: true,
            ..HardGates::default()
        });
        assert_eq!(baseline.masses(&remote).get(StateClass::Unknown), 1.0);
        let remote_with_activity = remote.with_feature(Feature::HumanActiveMs, 5000.0);
        assert_eq!(
            baseline
                .masses(&remote_with_activity)
                .get(StateClass::EligibleHuman),
            1.0,
            "linked remote activity is the one thing that can speak for a locked device"
        );
    }

    #[test]
    fn a_missing_flag_is_not_read_as_activity() {
        use crate::segment::MissingReason;
        let baseline = BaselineModel::strict();
        let input = segment().with_missing(Feature::HumanEditCount, MissingReason::NotInstrumented);
        assert_eq!(baseline.masses(&input).get(StateClass::Unknown), 1.0);
    }

    #[test]
    fn the_fallback_release_is_frozen_and_complete_apart_from_calibration() {
        let baseline = BaselineModel::strict();
        let release = baseline.release();
        assert_eq!(release.engine_digest, *rules_digest().as_bytes());
        assert_eq!(release.model_digest, *rules_digest().as_bytes());
        assert_eq!(
            release.feature_digest,
            *FeatureSchema::current().digest().as_bytes(),
            "the fallback names the schema it reads"
        );
        assert!(
            Digest::from_bytes(release.calibration_digest).is_zero(),
            "the fallback calibrates nothing, and says so"
        );
        assert_eq!(baseline.feature_schema_version(), RULES_VERSION_SCHEMA);
        assert!(baseline.required_features().is_empty());
    }

    const RULES_VERSION_SCHEMA: u32 = crate::segment::FEATURE_SCHEMA_VERSION;
}
