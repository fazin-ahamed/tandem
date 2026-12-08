// SPDX-License-Identifier: AGPL-3.0-only
//! Frozen releases and content-addressed artifacts (PRD v4 6.5, 11.2).
//!
//! A release is five digests. An artifact is bytes that a manifest names by digest, so loading one
//! answers two questions before any number is read: is this the file the release promised, and is it
//! a format we know how to interpret without running code? A mismatch fails closed. Signing is not
//! this crate's job: another stream signs manifests, and the caller passes the manifest it verified.

use crate::digest::{Digest, hex32};
use crate::strict_json::{self, Sniffed, sniff};
use serde::{Deserialize, Serialize};
use std::fmt;
use tandem_events::{Label, Slug};

/// Bump when a change can alter an estimate. It is part of every engine digest.
pub const IMPLEMENTATION_VERSION: &str = "1.1.0";
/// The largest manifest we read. One megabyte is generous for five digests and a dozen artifacts.
pub const MAX_MANIFEST_BYTES: usize = 1 << 20;
/// The largest artifact we read. A trained ensemble of a few thousand small trees fits well inside it.
pub const MAX_ARTIFACT_BYTES: usize = 32 << 20;
pub const MANIFEST_SCHEMA_VERSION: u32 = 1;
pub const MAX_ARTIFACTS: usize = 16;

/// The five parts that together decide every number this crate can produce.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseId {
    #[serde(with = "hex32")]
    pub engine_digest: [u8; 32],
    #[serde(with = "hex32")]
    pub feature_digest: [u8; 32],
    #[serde(with = "hex32")]
    pub model_digest: [u8; 32],
    #[serde(with = "hex32")]
    pub calibration_digest: [u8; 32],
    #[serde(with = "hex32")]
    pub policy_digest: [u8; 32],
}

impl ReleaseId {
    pub fn from_parts(
        engine_digest: Digest,
        feature_digest: Digest,
        model_digest: Digest,
        calibration_digest: Digest,
        policy_digest: Digest,
    ) -> Self {
        Self {
            engine_digest: *engine_digest.as_bytes(),
            feature_digest: *feature_digest.as_bytes(),
            model_digest: *model_digest.as_bytes(),
            calibration_digest: *calibration_digest.as_bytes(),
            policy_digest: *policy_digest.as_bytes(),
        }
    }

    pub fn parts(&self) -> [Digest; 5] {
        [
            Digest::from_bytes(self.engine_digest),
            Digest::from_bytes(self.feature_digest),
            Digest::from_bytes(self.model_digest),
            Digest::from_bytes(self.calibration_digest),
            Digest::from_bytes(self.policy_digest),
        ]
    }

    /// One digest for logs and ledger rows, so a release fits in a column.
    pub fn fingerprint(&self) -> Digest {
        let mut builder = crate::digest::DigestBuilder::new();
        for (name, part) in ["engine", "feature", "model", "calibration", "policy"]
            .into_iter()
            .zip(self.parts())
        {
            builder.digest(name, &part);
        }
        builder.finish()
    }

    /// Every part must be a real digest before a release may decide anything.
    pub fn is_complete(&self) -> bool {
        self.parts().iter().all(|d| !d.is_zero())
    }

    /// Which part is missing, in the order the spec lists them.
    pub fn missing_part(&self) -> Option<&'static str> {
        [
            ("engine", self.engine_digest),
            ("feature", self.feature_digest),
            ("model", self.model_digest),
            ("calibration", self.calibration_digest),
            ("policy", self.policy_digest),
        ]
        .into_iter()
        .find(|(_, d)| Digest::from_bytes(*d).is_zero())
        .map(|(name, _)| name)
    }
}

impl fmt::Display for ReleaseId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names = ["engine", "feature", "model", "calibration", "policy"];
        for (name, part) in names.into_iter().zip(self.parts()) {
            if name != "engine" {
                f.write_str(".")?;
            }
            write!(f, "{name}:{part}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for ReleaseId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ReleaseId({})", self.fingerprint())
    }
}

/// The part of a frozen release an artifact belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactKind {
    TreeEnsemble,
    Hsmm,
    Calibration,
    FeatureSchema,
    PolicySnapshot,
    /// Inputs with the masses the exporter got, replayed at load to catch a runtime that disagrees.
    GoldenVectors,
}

impl ArtifactKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ArtifactKind::TreeEnsemble => "tree-ensemble",
            ArtifactKind::Hsmm => "hsmm",
            ArtifactKind::Calibration => "calibration",
            ArtifactKind::FeatureSchema => "feature-schema",
            ArtifactKind::PolicySnapshot => "policy-snapshot",
            ArtifactKind::GoldenVectors => "golden-vectors",
        }
    }
}

/// The only artifact encoding this crate can interpret. Everything else, pickle included, is refused
/// before a byte is deserialized: a format we can load by running code is not an artifact.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactFormat {
    JsonV1,
}

/// Where a release stands. This crate only records it; promoting a release is the server's decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ManifestState {
    Draft,
    Approved,
    Active,
    Retired,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactRef {
    /// A short name for humans reading the manifest, such as `human-engagement`.
    pub name: Slug,
    pub kind: ArtifactKind,
    #[serde(with = "hex32")]
    pub digest: [u8; 32],
    pub size_bytes: u64,
    pub format: ArtifactFormat,
}

/// The frozen description of one release.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseManifest {
    pub schema_version: u32,
    pub release: Slug,
    pub state: ManifestState,
    /// The crediting policy this release was calibrated for, such as `strict-v1`.
    pub policy_id: Slug,
    #[serde(with = "hex32")]
    pub engine_digest: [u8; 32],
    #[serde(with = "hex32")]
    pub feature_digest: [u8; 32],
    #[serde(with = "hex32")]
    pub model_digest: [u8; 32],
    #[serde(with = "hex32")]
    pub calibration_digest: [u8; 32],
    #[serde(with = "hex32")]
    pub policy_digest: [u8; 32],
    pub feature_schema_version: u32,
    /// Which build produced the weights, for the parity note in 6.5. Never a path.
    pub exporter: Label,
    /// A dataset manifest name, not the data.
    pub trained_on: Slug,
    pub created_at_ms: i64,
    pub artifacts: Vec<ArtifactRef>,
}

impl ReleaseManifest {
    /// Read a manifest from bytes. Strict: size cap, no duplicate keys, no trailing input, no
    /// unknown fields, no non-JSON artifact format, every digest present.
    pub fn parse(bytes: &[u8]) -> Result<Self, ArtifactError> {
        if bytes.is_empty() {
            return Err(ArtifactError::Empty);
        }
        if bytes.len() > MAX_MANIFEST_BYTES {
            return Err(ArtifactError::TooLarge {
                limit: MAX_MANIFEST_BYTES,
                found: bytes.len(),
            });
        }
        match sniff(bytes) {
            Sniffed::Json => {}
            other => return Err(ArtifactError::UnsupportedFormat(other.as_str())),
        }
        let manifest: ReleaseManifest = strict_json::from_slice(bytes)?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn to_json(&self) -> Vec<u8> {
        strict_json::canonical(self)
    }

    pub fn validate(&self) -> Result<(), ArtifactError> {
        if self.schema_version != MANIFEST_SCHEMA_VERSION {
            return Err(ArtifactError::Invalid("schema_version"));
        }
        if self.feature_schema_version == 0 {
            return Err(ArtifactError::Invalid("feature_schema_version"));
        }
        if self.created_at_ms <= 0 {
            return Err(ArtifactError::Invalid("created_at_ms"));
        }
        let parts = ReleaseId::from_parts(
            Digest::from_bytes(self.engine_digest),
            Digest::from_bytes(self.feature_digest),
            Digest::from_bytes(self.model_digest),
            Digest::from_bytes(self.calibration_digest),
            Digest::from_bytes(self.policy_digest),
        );
        if let Some(part) = parts.missing_part() {
            return Err(ArtifactError::Invalid(part));
        }
        if self.artifacts.is_empty() || self.artifacts.len() > MAX_ARTIFACTS {
            return Err(ArtifactError::Invalid("artifacts"));
        }
        let mut kinds = Vec::with_capacity(self.artifacts.len());
        for artifact in &self.artifacts {
            if kinds.contains(&artifact.kind) {
                return Err(ArtifactError::Invalid("duplicate artifact kind"));
            }
            kinds.push(artifact.kind);
            if artifact.size_bytes == 0 || artifact.size_bytes as usize > MAX_ARTIFACT_BYTES {
                return Err(ArtifactError::Invalid("artifact size_bytes"));
            }
            if Digest::from_bytes(artifact.digest).is_zero() {
                return Err(ArtifactError::Invalid("artifact digest"));
            }
        }
        Ok(())
    }

    /// The release these digests name.
    pub fn release_id(&self) -> ReleaseId {
        ReleaseId::from_parts(
            Digest::from_bytes(self.engine_digest),
            Digest::from_bytes(self.feature_digest),
            Digest::from_bytes(self.model_digest),
            Digest::from_bytes(self.calibration_digest),
            Digest::from_bytes(self.policy_digest),
        )
    }

    /// Content address of the manifest itself, so a signed manifest can be named by digest too.
    pub fn content_digest(&self) -> Digest {
        Digest::sha256(&self.to_json())
    }

    pub fn artifact(&self, kind: ArtifactKind) -> Option<&ArtifactRef> {
        self.artifacts.iter().find(|a| a.kind == kind)
    }

    /// Check bytes against the manifest and hand back an artifact that is safe to interpret.
    /// Nothing downstream can read a file this refused, so a tampered artifact never loads (M43).
    pub fn verify(
        &self,
        kind: ArtifactKind,
        bytes: &[u8],
    ) -> Result<VerifiedArtifact, ArtifactError> {
        let reference = self
            .artifact(kind)
            .ok_or(ArtifactError::MissingArtifact(kind))?;
        if reference.format != ArtifactFormat::JsonV1 {
            return Err(ArtifactError::UnsupportedFormat("declared"));
        }
        if bytes.len() > MAX_ARTIFACT_BYTES {
            return Err(ArtifactError::TooLarge {
                limit: MAX_ARTIFACT_BYTES,
                found: bytes.len(),
            });
        }
        if bytes.len() as u64 != reference.size_bytes {
            return Err(ArtifactError::SizeMismatch {
                declared: reference.size_bytes,
                found: bytes.len() as u64,
            });
        }
        let digest = Digest::sha256(bytes);
        if digest != Digest::from_bytes(reference.digest) {
            return Err(ArtifactError::DigestMismatch {
                expected: Digest::from_bytes(reference.digest).to_hex(),
                found: digest.to_hex(),
            });
        }
        // The digest matched, yet a file that is not JSON still cannot be interpreted here.
        match sniff(bytes) {
            Sniffed::Json => {}
            other => return Err(ArtifactError::UnsupportedFormat(other.as_str())),
        }
        Ok(VerifiedArtifact {
            kind,
            name: reference.name.clone(),
            digest,
            bytes: bytes.to_vec(),
        })
    }
}

/// Bytes that a manifest vouched for. The only way to get one is `ReleaseManifest::verify`.
#[derive(Clone, Debug)]
pub struct VerifiedArtifact {
    kind: ArtifactKind,
    name: Slug,
    digest: Digest,
    bytes: Vec<u8>,
}

impl VerifiedArtifact {
    pub fn kind(&self) -> ArtifactKind {
        self.kind
    }

    pub fn name(&self) -> &str {
        self.name.as_str()
    }

    pub fn digest(&self) -> Digest {
        self.digest
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Parse the verified bytes with the same strict rules as a manifest.
    pub fn parse<T: serde::de::DeserializeOwned>(&self) -> Result<T, ArtifactError> {
        strict_json::from_slice(&self.bytes).map_err(ArtifactError::from)
    }
}

/// What we can say about a release part that failed to load. Names and numbers only, never content.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ArtifactError {
    #[error("the document is empty")]
    Empty,
    #[error("the document is at most {limit} bytes, this one is {found}")]
    TooLarge { limit: usize, found: usize },
    #[error("no {} artifact in this release", .0.as_str())]
    MissingArtifact(ArtifactKind),
    #[error("the artifact is {found} bytes, the manifest says {declared}")]
    SizeMismatch { declared: u64, found: u64 },
    #[error("the artifact digest is {found}, the manifest says {expected}")]
    DigestMismatch { expected: String, found: String },
    #[error("the artifact is {0} data and only JSON artifacts load")]
    UnsupportedFormat(&'static str),
    #[error("the manifest is {0} data and only JSON artifacts load")]
    ManifestFormat(&'static str),
    #[error("{0}")]
    Json(#[from] strict_json::JsonError),
    #[error("the manifest field or value {0} is not allowed")]
    Invalid(&'static str),
    #[error("the artifact does not describe a valid model: {0}")]
    Contents(&'static str),
}

/// The engine part of a release id: this implementation, its quantizer and its reason codes.
pub fn engine_digest() -> Digest {
    let mut builder = crate::digest::DigestBuilder::new();
    builder
        .text("engine", crate::release::IMPLEMENTATION_VERSION)
        .text("quantizer", crate::estimate::QUANTIZER_VERSION)
        .number("reasons", i128::from(crate::estimate::REASON_CODES_VERSION));
    builder.finish()
}
