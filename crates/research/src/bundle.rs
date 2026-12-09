// SPDX-License-Identifier: AGPL-3.0-only

//! Model bundles: the one path from signed files to a model that can produce numbers.
//!
//! A bundle is a directory of five data files and nothing else. The manifest is signed in its own domain;
//! it names the other four by digest. Loading checks, in order, the directory, the signature against the
//! trust store as it stands now, each file's size and digest, that this build's engine and feature schema
//! are the ones the model was made for, that the policy has not expired, and that the model reproduces the
//! exporter's golden vectors. Any failure refuses the whole bundle. Nothing in a bundle is executed.

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Read;
use std::path::Path;
use tandem_events::{Label, Slug};
use tandem_inference::calibrate::{Calibrated, Calibration};
use tandem_inference::digest::Digest;
use tandem_inference::release::{
    ArtifactFormat, ArtifactKind, ArtifactRef, MANIFEST_SCHEMA_VERSION, MAX_ARTIFACT_BYTES,
    MAX_MANIFEST_BYTES, ManifestState, ReleaseId, ReleaseManifest, engine_digest,
};
use tandem_inference::segment::{FEATURE_SCHEMA_VERSION, Feature, FeatureSchema, FeatureVector};
use tandem_inference::strict_json;
use tandem_inference::tree::TreeEnsemble;
use tandem_manifest::{Domain, Signed, SigningKey, TrustStore};

pub const MANIFEST_FILE: &str = "manifest.json";
pub const POLICY_SCHEMA: &str = "tandem.model-policy.v1";
pub const MAX_GOLDEN_VECTORS: usize = 512;

const FILES: [(ArtifactKind, &str); 4] = [
    (ArtifactKind::TreeEnsemble, "model.json"),
    (ArtifactKind::Calibration, "calibration.json"),
    (ArtifactKind::PolicySnapshot, "policy.json"),
    (ArtifactKind::GoldenVectors, "golden.json"),
];

/// Which figures a model may be asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Strict,
    DelegationInclusive,
}

/// What the model learned from. A synthetic model proves the pipeline and says nothing about real work. A personal
/// one learned from one person's own labels, with made-up data around them, and says nothing about anyone else.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Evidence {
    Synthetic,
    Personal,
    Representative,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelPolicy {
    pub schema: String,
    pub modes: Vec<Mode>,
    pub evidence: Evidence,
    pub expires_at_ms: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Golden {
    /// One entry per name in the model's feature list order does not matter: names are explicit. A null is
    /// a recorded missing value.
    pub features: Vec<(String, Option<f64>)>,
    /// The calibrated masses in `StateClass::ALL` order, quantized to ppm.
    pub ppm: [u32; 6],
}

impl Golden {
    pub fn vector(&self) -> Result<FeatureVector> {
        let mut vector = FeatureVector::new(FEATURE_SCHEMA_VERSION);
        for (name, value) in &self.features {
            let feature =
                Feature::from_name(name).context("a golden vector names no known feature")?;
            vector = match value {
                Some(value) => vector.observed(feature, *value),
                None => vector.missing(
                    feature,
                    tandem_inference::segment::MissingReason::SourceUnsupported,
                ),
            };
        }
        Ok(vector)
    }
}

/// A bundle that passed every check. Immutable: a new release is a new value.
#[derive(Debug)]
pub struct VerifiedBundle {
    pub model: std::sync::Arc<Calibrated>,
    pub policy: ModelPolicy,
    pub release: ReleaseId,
    /// `sha256:` of the canonical manifest, which is what the release registry points at.
    pub manifest_digest: String,
    pub name: String,
    pub key_id: String,
}

impl VerifiedBundle {
    pub fn allows(&self, mode: Mode) -> bool {
        self.policy.modes.contains(&mode)
    }

    pub fn synthetic(&self) -> bool {
        self.policy.evidence == Evidence::Synthetic
    }

    /// Learned from one person's labels, so it is theirs.
    pub fn personal(&self) -> bool {
        self.policy.evidence == Evidence::Personal
    }

    /// Whether it may be used without the operator saying so.
    pub fn representative(&self) -> bool {
        self.policy.evidence == Evidence::Representative
    }

    pub fn expired(&self, now_ms: i64) -> bool {
        now_ms >= self.policy.expires_at_ms
    }
}

fn read_bounded(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let meta =
        fs::symlink_metadata(path).with_context(|| format!("{} is missing", path.display()))?;
    ensure!(
        meta.file_type().is_file(),
        "{} is not a regular file",
        path.display()
    );
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= limit,
        "{} is larger than {limit} bytes",
        path.display()
    );
    Ok(bytes)
}

/// Nothing may sit beside the five files: an extra file is either a mistake or something we would not read.
fn only_known_files(dir: &Path) -> Result<()> {
    for entry in fs::read_dir(dir).with_context(|| format!("cannot read {}", dir.display()))? {
        let name = entry?.file_name();
        ensure!(
            name == MANIFEST_FILE || FILES.iter().any(|(_, file)| name == *file),
            "unexpected file {} in the bundle",
            name.to_string_lossy()
        );
    }
    Ok(())
}

pub fn load(dir: &Path, trust: &TrustStore, now_ms: i64) -> Result<VerifiedBundle> {
    only_known_files(dir)?;
    let envelope = read_bounded(&dir.join(MANIFEST_FILE), MAX_MANIFEST_BYTES)?;
    let signed: Signed =
        serde_json::from_slice(&envelope).context("the manifest envelope is not readable")?;
    ensure!(
        signed.domain == Domain::MODEL.0,
        "the manifest was signed for {}, not for a model release",
        signed.domain
    );
    let body = signed.verify(trust, now_ms)?;
    let manifest = ReleaseManifest::parse(&serde_json::to_vec(&body)?)?;

    ensure!(
        manifest.state != ManifestState::Retired,
        "the release is retired"
    );
    ensure!(
        manifest.engine_digest == *engine_digest().as_bytes(),
        "the model was built for another engine version"
    );
    ensure!(
        manifest.feature_schema_version == FEATURE_SCHEMA_VERSION
            && manifest.feature_digest == *FeatureSchema::current().digest().as_bytes(),
        "the model was built for another feature schema"
    );

    let artifact = |kind: ArtifactKind| -> Result<_> {
        let file = FILES
            .iter()
            .find(|(k, _)| *k == kind)
            .map(|(_, file)| *file)
            .context("no file for this artifact")?;
        let bytes = read_bounded(&dir.join(file), MAX_ARTIFACT_BYTES)?;
        Ok(manifest.verify(kind, &bytes)?)
    };
    let release = manifest.release_id();
    let tree = artifact(ArtifactKind::TreeEnsemble)?;
    let calibration = artifact(ArtifactKind::Calibration)?;
    let policy = artifact(ArtifactKind::PolicySnapshot)?;
    let golden = artifact(ArtifactKind::GoldenVectors)?;
    ensure!(
        calibration.digest() == Digest::from_bytes(manifest.calibration_digest)
            && policy.digest() == Digest::from_bytes(manifest.policy_digest),
        "the release digests do not name these artifacts"
    );

    let policy: ModelPolicy = policy.parse()?;
    ensure!(
        policy.schema == POLICY_SCHEMA && !policy.modes.is_empty(),
        "the policy snapshot is not one this build understands"
    );
    ensure!(now_ms < policy.expires_at_ms, "the release has expired");

    let tree = TreeEnsemble::from_artifact(&tree, release)?;
    let calibration = Calibration::from_json(calibration.as_bytes())?;
    let model = Calibrated::new(tree, calibration).context("the calibration is not valid")?;

    let golden: Vec<Golden> = golden.parse()?;
    ensure!(
        !golden.is_empty() && golden.len() <= MAX_GOLDEN_VECTORS,
        "a release carries between 1 and {MAX_GOLDEN_VECTORS} golden vectors"
    );
    for (index, case) in golden.iter().enumerate() {
        let got = model
            .adjust(model.tree().masses(&case.vector()?))
            .quantized();
        if got != case.ppm {
            bail!(
                "golden vector {index} differs: expected {:?}, got {got:?}",
                case.ppm
            );
        }
    }

    Ok(VerifiedBundle {
        model: std::sync::Arc::new(model),
        policy,
        release,
        manifest_digest: format!("sha256:{}", manifest.content_digest().to_hex()),
        name: manifest.release.as_str().to_owned(),
        key_id: signed.key_id,
    })
}

/// What a packager supplies. `golden_inputs` are the features only: the expected masses are computed here,
/// from the same code that will replay them.
pub struct Package<'a> {
    pub name: &'a str,
    pub trained_on: &'a str,
    pub exporter: &'a str,
    pub tree: &'a [u8],
    pub calibration: &'a Calibration,
    pub policy: &'a ModelPolicy,
    pub golden_inputs: &'a [Vec<(String, Option<f64>)>],
    pub created_at_ms: i64,
}

/// Writes a signed bundle into an empty or absent directory and returns the manifest digest.
pub fn write(dir: &Path, package: &Package<'_>, key: &SigningKey) -> Result<String> {
    if dir.exists() {
        ensure!(
            fs::read_dir(dir)?.next().is_none(),
            "{} is not empty",
            dir.display()
        );
    }
    let tree = TreeEnsemble::from_json(package.tree)?;
    let model = Calibrated::new(tree, package.calibration.clone())
        .context("the calibration is not valid")?;
    let golden = package
        .golden_inputs
        .iter()
        .map(|features| {
            let mut case = Golden {
                features: features.clone(),
                ppm: [0; 6],
            };
            case.ppm = model
                .adjust(model.tree().masses(&case.vector()?))
                .quantized();
            Ok(case)
        })
        .collect::<Result<Vec<_>>>()?;
    ensure!(!golden.is_empty(), "a release needs golden vectors");

    let bodies: [Vec<u8>; 4] = [
        package.tree.to_vec(),
        package.calibration.to_json(),
        strict_json::canonical(package.policy),
        strict_json::canonical(&golden),
    ];
    let artifacts = FILES
        .iter()
        .zip(&bodies)
        .map(|((kind, _), bytes)| {
            Ok(ArtifactRef {
                name: Slug::new(kind.as_str()).context("artifact name")?,
                kind: *kind,
                digest: *Digest::sha256(bytes).as_bytes(),
                size_bytes: bytes.len() as u64,
                format: ArtifactFormat::JsonV1,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let manifest = ReleaseManifest {
        schema_version: MANIFEST_SCHEMA_VERSION,
        release: Slug::new(package.name).context("the release name is not a slug")?,
        state: ManifestState::Draft,
        policy_id: Slug::new("learned-shadow-v1").context("policy id")?,
        engine_digest: *engine_digest().as_bytes(),
        feature_digest: *FeatureSchema::current().digest().as_bytes(),
        model_digest: *Digest::sha256(&bodies[0]).as_bytes(),
        calibration_digest: *Digest::sha256(&bodies[1]).as_bytes(),
        policy_digest: *Digest::sha256(&bodies[2]).as_bytes(),
        feature_schema_version: FEATURE_SCHEMA_VERSION,
        exporter: Label::new(package.exporter).context("the exporter label is not valid")?,
        trained_on: Slug::new(package.trained_on).context("the dataset name is not a slug")?,
        created_at_ms: package.created_at_ms,
        artifacts,
    };
    manifest.validate()?;

    fs::create_dir_all(dir)?;
    for ((_, file), bytes) in FILES.iter().zip(&bodies) {
        fs::write(dir.join(file), bytes)?;
    }
    let signed = Signed::sign_in_domain(&Domain::MODEL, &manifest, key)?;
    fs::write(dir.join(MANIFEST_FILE), serde_json::to_vec_pretty(&signed)?)?;
    Ok(format!("sha256:{}", manifest.content_digest().to_hex()))
}
