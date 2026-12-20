// SPDX-License-Identifier: AGPL-3.0-only
//! A deterministic evaluator for gradient-boosted trees, loaded from a documented JSON artifact
//! (PRD v4 6.2, 6.5, 11.2).
//!
//! The point is not to train anything here. A model trained offline with CatBoost, XGBoost, LightGBM or
//! plain scikit-learn is exported into the format described in `ARTIFACTS.md`, and this module evaluates it
//! with no floating point choice left open: the route rule, the accumulation order, the softmax and the
//! class order are all fixed by this file. The same artifact bytes and the same feature values give the
//! same `MassBreakdown`, and the same quantized ppm, every run (M41).
//!
//! Pickle is not a format this crate can be talked into reading: [`crate::release`] refuses anything that is
//! not the JSON the manifest declared.

use serde::Deserialize;

use crate::digest::{Digest, DigestBuilder};
use crate::estimate::{MassBreakdown, StateClass};
use crate::model::{InferenceError, InferenceModel};
use crate::release::{ArtifactKind, ReleaseId, VerifiedArtifact, engine_digest};
use crate::segment::{Feature, FeatureVector, SegmentInput};

/// The `schema` value a valid artifact must carry.
pub const TREE_SCHEMA: &str = "tandem.tree-ensemble.v1";

pub const MAX_TREES: usize = 1024;
pub const MAX_NODES_TOTAL: usize = 262_144;
pub const MAX_OBLIVIOUS_DEPTH: usize = 12;
pub const MAX_FEATURES: usize = 64;
pub const MAX_CLASSES: usize = StateClass::ALL.len();

#[derive(Debug, thiserror::Error)]
pub enum TreeError {
    #[error("the artifact is not strict JSON: {0}")]
    Json(#[from] crate::strict_json::JsonError),
    #[error("the artifact is not a \"{TREE_SCHEMA}\" document")]
    WrongSchema,
    #[error("the tree artifact is invalid: {0}")]
    Invalid(&'static str),
    #[error("the tree artifact names the unknown feature \"{0}\"")]
    UnknownFeature(String),
    #[error("the tree artifact names the unknown state class \"{0}\"")]
    UnknownClass(String),
    #[error("the tree artifact is too large: {0}")]
    TooLarge(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeKind {
    Oblivious,
    Binary,
}

impl TreeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            TreeKind::Oblivious => "oblivious",
            TreeKind::Binary => "binary",
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEnsemble {
    schema: String,
    feature_schema_version: u32,
    features: Vec<String>,
    classes: Vec<String>,
    missing_default: Vec<f64>,
    base: Vec<f64>,
    trees: Vec<RawTree>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTree {
    kind: String,
    #[serde(default)]
    splits: Vec<RawSplit>,
    #[serde(default)]
    leaves: Vec<Vec<f64>>,
    #[serde(default)]
    nodes: Vec<RawNode>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSplit {
    feature: u32,
    threshold: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawNode {
    #[serde(default)]
    feature: Option<u32>,
    #[serde(default)]
    threshold: Option<f64>,
    #[serde(default)]
    left: Option<u32>,
    #[serde(default)]
    right: Option<u32>,
    #[serde(default)]
    leaf: Option<Vec<f64>>,
}

/// One node of a plain binary tree. A leaf carries its own class values.
#[derive(Clone, Debug)]
enum Slot {
    Split {
        feature: usize,
        threshold: f64,
        left: usize,
        right: usize,
    },
    Leaf(Vec<f64>),
}

/// A single tree in the ensemble.
#[derive(Clone, Debug)]
enum Tree {
    /// Every leaf sits at the same depth, so the route is a bit index and no child pointers are stored.
    Oblivious {
        splits: Vec<(usize, f64)>,
        leaves: Vec<Vec<f64>>,
    },
    /// A general tree, stored as an index array so evaluation is a loop that never recurses.
    Binary { slots: Vec<Slot> },
}

/// A frozen boosted-tree model: the additive part of spec 11.2.
#[derive(Clone, Debug)]
pub struct TreeEnsemble {
    trees: Vec<Tree>,
    base: Vec<f64>,
    classes: Vec<StateClass>,
    features: Vec<Feature>,
    missing_default: Vec<f64>,
    feature_schema_version: u32,
    release: ReleaseId,
    artifact_digest: Digest,
}

impl TreeEnsemble {
    /// Parse and validate artifact bytes. Nothing downstream trusts what this function did not check.
    pub fn from_json(bytes: &[u8]) -> Result<Self, TreeError> {
        let raw: RawEnsemble = crate::strict_json::from_slice(bytes)?;
        let mut ensemble = Self::build(&raw)?;
        ensemble.artifact_digest = Digest::sha256(bytes);
        ensemble.release = ReleaseId::from_parts(
            engine_digest(),
            Digest::ZERO,
            ensemble.artifact_digest,
            Digest::ZERO,
            Digest::ZERO,
        );
        Ok(ensemble)
    }

    /// Load through a manifest-verified artifact, the only path a server should use. The release's model
    /// part must be the digest the manifest promised, so a swapped file cannot claim a real release.
    pub fn from_artifact(
        artifact: &VerifiedArtifact,
        release: ReleaseId,
    ) -> Result<Self, TreeError> {
        if artifact.kind() != ArtifactKind::TreeEnsemble {
            return Err(TreeError::Invalid("the artifact is not the tree ensemble"));
        }
        let mut ensemble = Self::from_json(artifact.as_bytes())?;
        if release.model_digest != *ensemble.artifact_digest.as_bytes() {
            return Err(TreeError::Invalid(
                "the release names a different model artifact",
            ));
        }
        ensemble.release = release;
        Ok(ensemble)
    }

    /// Adopt a full release id for a model loaded outside a manifest, such as a shadow experiment.
    pub fn with_release(mut self, release: ReleaseId) -> Result<Self, TreeError> {
        if release.model_digest != *self.artifact_digest.as_bytes() {
            return Err(TreeError::Invalid(
                "the release names a different model artifact",
            ));
        }
        self.release = release;
        Ok(self)
    }

    fn build(raw: &RawEnsemble) -> Result<Self, TreeError> {
        if raw.schema != TREE_SCHEMA {
            return Err(TreeError::WrongSchema);
        }
        if raw.classes.is_empty() || raw.classes.len() > MAX_CLASSES {
            return Err(TreeError::TooLarge("class count"));
        }
        if raw.features.is_empty() || raw.features.len() > MAX_FEATURES {
            return Err(TreeError::TooLarge("feature count"));
        }
        if raw.trees.is_empty() || raw.trees.len() > MAX_TREES {
            return Err(TreeError::TooLarge("tree count"));
        }
        if raw.base.len() != raw.classes.len() {
            return Err(TreeError::Invalid("base needs one score per class"));
        }
        if raw.missing_default.len() != raw.features.len() {
            return Err(TreeError::Invalid(
                "missing_default needs one value per feature",
            ));
        }
        if !raw.base.iter().all(|v| v.is_finite()) {
            return Err(TreeError::Invalid("a base score is not finite"));
        }
        if !raw.missing_default.iter().all(|v| v.is_finite()) {
            return Err(TreeError::Invalid("a missing default is not finite"));
        }

        let mut classes = Vec::with_capacity(raw.classes.len());
        for name in &raw.classes {
            classes.push(
                StateClass::from_name(name).ok_or_else(|| TreeError::UnknownClass(name.clone()))?,
            );
        }
        if classes
            .iter()
            .enumerate()
            .any(|(i, c)| classes[i + 1..].contains(c))
        {
            return Err(TreeError::Invalid("a state class appears twice"));
        }

        let mut features = Vec::with_capacity(raw.features.len());
        for name in &raw.features {
            features.push(
                Feature::from_name(name).ok_or_else(|| TreeError::UnknownFeature(name.clone()))?,
            );
        }
        if features
            .iter()
            .enumerate()
            .any(|(i, f)| features[i + 1..].contains(f))
        {
            return Err(TreeError::Invalid("a feature appears twice"));
        }

        let mut trees = Vec::with_capacity(raw.trees.len());
        let mut nodes_total = 0usize;
        for tree in &raw.trees {
            let built = build_tree(tree, raw.classes.len(), features.len())?;
            nodes_total += match &built {
                Tree::Oblivious { splits, leaves } => splits.len() + leaves.len(),
                Tree::Binary { slots } => slots.len(),
            };
            if nodes_total > MAX_NODES_TOTAL {
                return Err(TreeError::TooLarge("total node count"));
            }
            trees.push(built);
        }

        Ok(TreeEnsemble {
            trees,
            base: raw.base.clone(),
            classes,
            features,
            missing_default: raw.missing_default.clone(),
            feature_schema_version: raw.feature_schema_version,
            release: ReleaseId::from_parts(
                engine_digest(),
                Digest::ZERO,
                Digest::ZERO,
                Digest::ZERO,
                Digest::ZERO,
            ),
            artifact_digest: Digest::ZERO,
        })
    }

    /// The sha256 of the artifact bytes this ensemble was built from.
    pub fn artifact_digest(&self) -> Digest {
        self.artifact_digest
    }

    pub fn tree_count(&self) -> usize {
        self.trees.len()
    }

    pub fn classes(&self) -> &[StateClass] {
        &self.classes
    }

    pub fn features(&self) -> &[Feature] {
        &self.features
    }

    pub fn kind(&self) -> TreeKind {
        match self.trees.first() {
            Some(Tree::Binary { .. }) => TreeKind::Binary,
            _ => TreeKind::Oblivious,
        }
    }

    /// Raw class scores, in the artifact's declared class order: base plus every tree's leaf, in file
    /// order. A golden vector records these, since they are sums rather than a float ratio.
    pub fn scores(&self, features: &FeatureVector) -> Vec<f64> {
        let mut scores = self.base.clone();
        // Resolve each sparse feature once, even when hundreds of splits reuse it.
        let mut values = [0.0; MAX_FEATURES];
        for (i, &feature) in self.features.iter().enumerate() {
            values[i] = features.value(feature).unwrap_or(self.missing_default[i]);
        }
        for tree in &self.trees {
            let leaf = route(tree, &values);
            for (score, value) in scores.iter_mut().zip(leaf) {
                *score += *value;
            }
        }
        scores
    }

    /// Exclusive masses: the documented softmax over the declared classes, accumulated in the order the
    /// artifact names them. A class the artifact never mentions holds no mass.
    pub fn masses(&self, features: &FeatureVector) -> MassBreakdown {
        MassBreakdown::from_declared(&self.classes, &self.scores(features))
            .expect("finite scores from a validated artifact")
    }

    /// Digest of the rounded scores for one input, so a golden check does not depend on float printing.
    pub fn score_digest(&self, features: &FeatureVector) -> Digest {
        let mut builder = DigestBuilder::new();
        builder.text("tree-scores", TREE_SCHEMA);
        for score in self.scores(features) {
            builder.text("score", &format_fixed(score));
        }
        builder.finish()
    }
}

impl InferenceModel for TreeEnsemble {
    fn release(&self) -> &ReleaseId {
        &self.release
    }

    fn feature_schema_version(&self) -> u32 {
        self.feature_schema_version
    }

    /// No feature is required outright: an unobserved one takes the route the exporter recorded as the
    /// majority branch. A model that cannot tolerate that belongs in the artifact, not here.
    fn required_features(&self) -> &[Feature] {
        &[]
    }

    fn predict(&self, input: &SegmentInput) -> Result<MassBreakdown, InferenceError> {
        if input.features.schema_version != self.feature_schema_version {
            return Err(InferenceError::IncompatibleSchema {
                expected: self.feature_schema_version,
                found: input.features.schema_version,
            });
        }
        Ok(self.masses(&input.features))
    }
}

/// Fixed nine-decimal rendering, so a digest does not depend on a float formatting choice.
fn format_fixed(value: f64) -> String {
    let scaled = (value * 1e9).round();
    let sign = if scaled < 0.0 { "-" } else { "" };
    let magnitude = scaled.abs() as i128;
    format!(
        "{sign}{}.{:09}",
        magnitude / 1_000_000_000,
        magnitude % 1_000_000_000
    )
}

fn build_tree(raw: &RawTree, classes: usize, features: usize) -> Result<Tree, TreeError> {
    match raw.kind.as_str() {
        "oblivious" => {
            let depth = raw.splits.len();
            if depth > MAX_OBLIVIOUS_DEPTH {
                return Err(TreeError::TooLarge("oblivious depth"));
            }
            if raw.leaves.len() != 1usize << depth {
                return Err(TreeError::Invalid(
                    "an oblivious tree needs exactly 2^depth leaves",
                ));
            }
            let mut splits = Vec::with_capacity(depth);
            for split in &raw.splits {
                if split.feature as usize >= features {
                    return Err(TreeError::Invalid(
                        "a split points outside the feature list",
                    ));
                }
                if !split.threshold.is_finite() {
                    return Err(TreeError::Invalid("a split threshold is not finite"));
                }
                splits.push((split.feature as usize, split.threshold));
            }
            check_leaves(&raw.leaves, classes)?;
            Ok(Tree::Oblivious {
                splits,
                leaves: raw.leaves.clone(),
            })
        }
        "binary" => {
            if raw.nodes.is_empty() {
                return Err(TreeError::Invalid("a binary tree needs nodes"));
            }
            if !raw.splits.is_empty() || !raw.leaves.is_empty() {
                return Err(TreeError::Invalid(
                    "a binary tree carries its leaves on its nodes",
                ));
            }
            let count = raw.nodes.len();
            let mut slots = Vec::with_capacity(count);
            let mut referenced = vec![false; count];
            for (index, node) in raw.nodes.iter().enumerate() {
                match (node.feature, node.leaf.as_ref()) {
                    (Some(feature), None) => {
                        let threshold = node
                            .threshold
                            .ok_or(TreeError::Invalid("an internal node needs a threshold"))?;
                        if !threshold.is_finite() {
                            return Err(TreeError::Invalid("a split threshold is not finite"));
                        }
                        if feature as usize >= features {
                            return Err(TreeError::Invalid(
                                "a split points outside the feature list",
                            ));
                        }
                        let left = child(node.left, index, count)?;
                        let right = child(node.right, index, count)?;
                        for child in [left, right] {
                            if referenced[child] {
                                return Err(TreeError::Invalid("a node has two parents"));
                            }
                            referenced[child] = true;
                        }
                        slots.push(Slot::Split {
                            feature: feature as usize,
                            threshold,
                            left,
                            right,
                        });
                    }
                    (None, Some(leaf)) => {
                        if node.threshold.is_some() || node.left.is_some() || node.right.is_some() {
                            return Err(TreeError::Invalid("a leaf has no children or threshold"));
                        }
                        if leaf.len() != classes {
                            return Err(TreeError::Invalid("a leaf needs one value per class"));
                        }
                        if !leaf.iter().all(|v| v.is_finite()) {
                            return Err(TreeError::Invalid("a leaf value is not finite"));
                        }
                        slots.push(Slot::Leaf(leaf.clone()));
                    }
                    (Some(_), Some(_)) => {
                        return Err(TreeError::Invalid("a node is both a split and a leaf"));
                    }
                    (None, None) => {
                        return Err(TreeError::Invalid("a node is neither a split nor a leaf"));
                    }
                }
            }
            if referenced[0] {
                return Err(TreeError::Invalid("node 0 must be the root"));
            }
            // Every node must hang below the root, or the file carries weight that can never route.
            if referenced.iter().skip(1).any(|seen| !*seen) {
                return Err(TreeError::Invalid("a node is unreachable from the root"));
            }
            Ok(Tree::Binary { slots })
        }
        "" => Err(TreeError::Invalid("a tree has no kind")),
        _ => Err(TreeError::Invalid("unknown tree kind")),
    }
}

/// Children must appear later in the array than their parent, which rules out cycles by construction.
fn child(value: Option<u32>, index: usize, count: usize) -> Result<usize, TreeError> {
    let child = value.ok_or(TreeError::Invalid("an internal node needs both children"))? as usize;
    if child <= index || child >= count {
        return Err(TreeError::Invalid(
            "a child must be a node that comes after its parent",
        ));
    }
    Ok(child)
}

fn check_leaves(leaves: &[Vec<f64>], classes: usize) -> Result<(), TreeError> {
    for leaf in leaves {
        if leaf.len() != classes {
            return Err(TreeError::Invalid("a leaf needs one value per class"));
        }
        if !leaf.iter().all(|v| v.is_finite()) {
            return Err(TreeError::Invalid("a leaf value is not finite"));
        }
    }
    Ok(())
}

/// The route: `value > threshold` goes right, and a feature the segment did not observe takes the default
/// the exporter recorded for it.
fn route<'a>(tree: &'a Tree, values: &[f64; MAX_FEATURES]) -> &'a [f64] {
    match tree {
        Tree::Oblivious { splits, leaves } => {
            let mut slot = 0usize;
            for (feature, threshold) in splits {
                // Depth 0 is the root, so each level appends its bit on the right.
                slot = (slot << 1) | (values[*feature] > *threshold) as usize;
            }
            &leaves[slot]
        }
        Tree::Binary { slots } => {
            let mut index = 0usize;
            loop {
                match &slots[index] {
                    Slot::Leaf(leaf) => return leaf,
                    Slot::Split {
                        feature,
                        threshold,
                        left,
                        right,
                    } => {
                        index = if values[*feature] > *threshold {
                            *right
                        } else {
                            *left
                        };
                    }
                }
            }
        }
    }
}

/// The golden artifact: two trees, four features, two classes, checked by hand.
pub const GOLDEN_ARTIFACT: &str = include_str!("../testdata/tree-ensemble-v1.json");

#[cfg(test)]
mod tests {
    use super::*;
    use crate::segment::FeatureVector;
    use crate::segment::SegmentInput;
    use uuid::Uuid;

    fn features(pairs: &[(Feature, f64)]) -> FeatureVector {
        let mut vector = FeatureVector::new(1);
        for (feature, value) in pairs {
            vector = vector.observed(*feature, *value);
        }
        vector
    }

    fn golden() -> TreeEnsemble {
        TreeEnsemble::from_json(GOLDEN_ARTIFACT.as_bytes()).expect("the golden artifact loads")
    }

    #[test]
    fn the_golden_artifact_routes_exactly_as_the_file_says() {
        let ensemble = golden();
        assert_eq!(ensemble.tree_count(), 2);
        assert_eq!(
            ensemble.classes(),
            [StateClass::EligibleHuman, StateClass::Routine]
        );
        assert_eq!(ensemble.features().len(), 4);

        // base [0.1, -0.1]; tree 1 is oblivious on (human_edit_count, agent_run_active).
        let direct = features(&[
            (Feature::HumanEditCount, 3.0),
            (Feature::HumanActiveMs, 45_000.0),
            (Feature::AgentRunActive, 0.0),
        ]);
        let scores = ensemble.scores(&direct);
        // 0.1 + 1.0 (edits without an agent run) + 0.3 (a long active window)
        assert!((scores[0] - 1.4).abs() < 1e-12, "{scores:?}");
        assert!((scores[1] + 1.4).abs() < 1e-12, "{scores:?}");

        let agent_only = features(&[
            (Feature::HumanEditCount, 0.0),
            (Feature::HumanActiveMs, 1_000.0),
            (Feature::AgentRunActive, 1.0),
        ]);
        let scores = ensemble.scores(&agent_only);
        // 0.1 - 0.5 (the agent branch) - 0.2 (a short window)
        assert!((scores[0] + 0.6).abs() < 1e-12, "{scores:?}");

        let quiet = features(&[]);
        let scores = ensemble.scores(&quiet);
        assert!(
            (scores[0] + 0.1).abs() < 1e-12,
            "every route falls left: {scores:?}"
        );
        assert!((scores[1] - 0.1).abs() < 1e-12, "{scores:?}");
    }

    #[test]
    fn masses_cover_only_the_declared_classes_and_total_one() {
        let ensemble = golden();
        let direct = features(&[
            (Feature::HumanEditCount, 3.0),
            (Feature::HumanActiveMs, 45_000.0),
        ]);
        let masses = ensemble.masses(&direct);
        assert_eq!(
            masses.quantized().iter().sum::<u32>(),
            crate::estimate::PPM_UNIT
        );
        assert_eq!(masses.get(StateClass::Unknown), 0.0);
        assert_eq!(masses.get(StateClass::Absence), 0.0);
        assert_eq!(masses.get(StateClass::EligibleDelegated), 0.0);
        // p = 1 / (1 + e^-2.8): the declared class holds most of the segment.
        let human = masses.get(StateClass::EligibleHuman);
        assert!(human > 0.94 && human < 0.95, "{human}");
        let routine = masses.get(StateClass::Routine);
        assert!((human + routine - 1.0).abs() < 1e-12, "{human} + {routine}");
    }

    #[test]
    fn identical_bytes_and_inputs_reproduce_the_same_vectors_run_after_run() {
        // M41: the release contract is these numbers, so they are frozen here, not described.
        let inputs: Vec<FeatureVector> = vec![
            vec![
                (Feature::HumanEditCount, 3.0),
                (Feature::HumanActiveMs, 45_000.0),
                (Feature::AgentRunActive, 0.0),
            ],
            vec![
                (Feature::HumanEditCount, 0.0),
                (Feature::HumanActiveMs, 1_000.0),
                (Feature::AgentRunActive, 1.0),
            ],
            vec![
                (Feature::HumanEditCount, 2.0),
                (Feature::HumanActiveMs, 45_000.0),
                (Feature::AgentRunActive, 1.0),
            ],
            vec![
                (Feature::HumanEditCount, 0.5),
                (Feature::HumanActiveMs, 30_000.0),
            ],
            vec![],
        ]
        .into_iter()
        .map(|pairs| features(&pairs))
        .collect();

        let once: Vec<(Digest, [u32; 6], Vec<String>)> = inputs
            .iter()
            .map(|vector| {
                let ensemble = golden();
                let masses = ensemble.masses(vector);
                (
                    ensemble.artifact_digest(),
                    masses.quantized(),
                    ensemble
                        .scores(vector)
                        .iter()
                        .map(|s| format_fixed(*s))
                        .collect(),
                )
            })
            .collect();
        let twice: Vec<(Digest, [u32; 6], Vec<String>)> = inputs
            .iter()
            .map(|vector| {
                let ensemble = golden();
                let masses = ensemble.masses(vector);
                (
                    ensemble.artifact_digest(),
                    masses.quantized(),
                    ensemble
                        .scores(vector)
                        .iter()
                        .map(|s| format_fixed(*s))
                        .collect(),
                )
            })
            .collect();
        assert_eq!(once, twice, "same bytes, same scores, same ppm");

        assert_eq!(
            once[0].0.to_hex(),
            "911479d1364ed74c0985e620865939836b628791c201c5c835252f03cf5bd144",
            "the artifact digest is the file, so editing the file must fail here"
        );
        let score_vectors: Vec<Vec<String>> = once.iter().map(|entry| entry.2.clone()).collect();
        assert_eq!(
            score_vectors,
            vec![
                vec!["1.400000000", "-1.400000000"],
                vec!["-0.600000000", "0.600000000"],
                vec!["0.800000000", "-0.800000000"],
                vec!["-0.100000000", "0.100000000"],
                vec!["-0.100000000", "0.100000000"],
            ],
            "the nine decimal scores are part of the contract"
        );
        let digests: Vec<String> = {
            let ensemble = golden();
            inputs
                .iter()
                .map(|vector| ensemble.score_digest(vector).to_hex())
                .collect()
        };
        assert_eq!(
            digests,
            vec![
                "eeb1d254ec2531a4e187b2e9b567756c4e93f4d28525bd0ea309e9c56949b742",
                "e2fb8352d4b3f7f29d02097659c98981da195a275d01ecb23738f71321bd5415",
                "4976c4e945d9c64cfe9bc75064a4c15c98fa2d415451f6faebe91cdf531c3bec",
                "29ebd7bba9c26601b26bbdfddd02ce8ffbb0a1461d604506caec2c9df3dd211e",
                "29ebd7bba9c26601b26bbdfddd02ce8ffbb0a1461d604506caec2c9df3dd211e",
            ],
            "score digests are frozen: {digests:?}"
        );
        let ppm: Vec<[u32; 6]> = once.iter().map(|entry| entry.1).collect();
        assert_eq!(
            ppm,
            vec![
                [942_676, 0, 57_324, 0, 0, 0],
                [231_475, 0, 768_525, 0, 0, 0],
                [832_018, 0, 167_982, 0, 0, 0],
                [450_166, 0, 549_834, 0, 0, 0],
                [450_166, 0, 549_834, 0, 0, 0],
            ],
            "quantized ppm is the release contract"
        );
    }

    #[test]
    fn a_missing_feature_takes_the_route_the_exporter_recorded() {
        let ensemble = golden();
        let explicit = features(&[
            (Feature::HumanEditCount, 1.0),
            (Feature::AgentRunActive, 0.0),
        ]);
        let implied = features(&[(Feature::HumanEditCount, 1.0)]);
        assert_eq!(
            ensemble.scores(&explicit),
            ensemble.scores(&implied),
            "a missing default of zero is the same route as an observed zero"
        );
        let retuned = GOLDEN_ARTIFACT
            .replace(
                "\"missing_default\": [0.0, 0.0, 0.0, 0.0]",
                "\"missing_default\": [0.0, 40000.0, 0.0, 0.0]",
            )
            .replace("[0.4, -0.4]", "[0.4, -0.4]");
        let retuned = TreeEnsemble::from_json(retuned.as_bytes()).expect("a retuned artifact");
        assert!(
            retuned.scores(&implied)[0] > ensemble.scores(&implied)[0],
            "assuming a long active window must change the answer"
        );
    }

    #[test]
    fn a_file_that_could_not_evaluate_does_not_load() {
        let cases: Vec<(&str, String)> = vec![
            (
                "schema",
                GOLDEN_ARTIFACT.replace(TREE_SCHEMA, "tandem.tree-ensemble.v2"),
            ),
            (
                "base length",
                GOLDEN_ARTIFACT.replace("\"base\": [0.1, -0.1]", "\"base\": [0.1]"),
            ),
            (
                "missing defaults",
                GOLDEN_ARTIFACT.replace(
                    "\"missing_default\": [0.0, 0.0, 0.0, 0.0]",
                    "\"missing_default\": [0.0, 0.0]",
                ),
            ),
            (
                "unknown class",
                GOLDEN_ARTIFACT.replace("\"eligible_human\"", "\"engaged\""),
            ),
            (
                "unknown feature",
                GOLDEN_ARTIFACT.replace("\"human_edit_count\"", "\"keyboard_clicks\""),
            ),
            (
                "duplicate class",
                GOLDEN_ARTIFACT.replace("\"routine\"", "\"eligible_human\""),
            ),
            (
                "oblivious leaf count",
                GOLDEN_ARTIFACT.replace("        [0.4, -0.4]\n", ""),
            ),
            (
                "child before parent",
                GOLDEN_ARTIFACT.replace("\"left\": 1, \"right\": 2", "\"left\": 0, \"right\": 2"),
            ),
            (
                "node with two parents",
                GOLDEN_ARTIFACT.replace("\"left\": 1, \"right\": 2", "\"left\": 2, \"right\": 2"),
            ),
            (
                "unreachable node",
                GOLDEN_ARTIFACT.replace(
                    "{ \"leaf\": [0.3, -0.3] }",
                    "{ \"leaf\": [0.3, -0.3] }, { \"leaf\": [0.0, 0.0] }",
                ),
            ),
            (
                "split outside the feature list",
                GOLDEN_ARTIFACT.replace(
                    "{ \"feature\": 1, \"threshold\": 30000.0",
                    "{ \"feature\": 9, \"threshold\": 30000.0",
                ),
            ),
            (
                "leaf arity",
                GOLDEN_ARTIFACT.replace("[1.0, -1.0]", "[1.0, -1.0, 0.0]"),
            ),
            (
                "leaf is not finite",
                GOLDEN_ARTIFACT.replace("[0.3, -0.3]", "[1e999, -0.3]"),
            ),
            (
                "threshold is not finite",
                GOLDEN_ARTIFACT.replace("30000.0", "1e999"),
            ),
            (
                "no trees",
                GOLDEN_ARTIFACT.replace("\"trees\": [", "\"trees\": []"),
            ),
            (
                "extra field",
                GOLDEN_ARTIFACT.replace("\"base\":", "\"learning_rate\": 0.1, \"base\":"),
            ),
        ];
        for (name, text) in cases {
            let error = TreeEnsemble::from_json(text.as_bytes())
                .err()
                .unwrap_or_else(|| panic!("{name} should not have loaded"));
            assert!(!error.to_string().is_empty(), "{name} produced no message");
        }
    }

    #[test]
    fn predict_refuses_a_segment_from_another_feature_schema() {
        let ensemble = golden();
        let input = SegmentInput::new(0, 60_000, Uuid::from_u128(9))
            .with_feature(Feature::HumanEditCount, 2.0);
        assert_eq!(ensemble.feature_schema_version(), 4);
        assert!(ensemble.predict(&input).is_ok());
        let other = input.with_schema_version(5);
        assert_eq!(
            ensemble.predict(&other),
            Err(InferenceError::IncompatibleSchema {
                expected: 4,
                found: 5
            })
        );
        assert_eq!(
            ensemble.release().model_digest,
            *ensemble.artifact_digest().as_bytes()
        );
    }

    #[test]
    fn a_tampered_byte_changes_the_digest_the_release_records() {
        let honest = golden();
        let tampered = GOLDEN_ARTIFACT.replace("[1.0, -1.0]", "[9.0, -9.0]");
        let model = TreeEnsemble::from_json(tampered.as_bytes()).expect("still valid JSON");
        assert_ne!(honest.artifact_digest(), model.artifact_digest());
        assert_ne!(honest.release(), model.release());
        // The manifest is what turns that difference into a refusal: see tests/release.rs (M43).
    }
}
