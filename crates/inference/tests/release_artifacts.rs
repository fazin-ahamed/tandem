// SPDX-License-Identifier: AGPL-3.0-only
//! M43, 11.2: a release is five digests, and nothing loads unless its bytes match the one the manifest
//! names. A file that passes the digest check but is not JSON still does not load, so a serialized Python
//! object cannot become a model.
//!
//! Digests only: this crate verifies content, it never signs or trusts a signature.

mod common;

use common::{artifact_ref, canonical, digest_of, manifest_for};

use tandem_inference::Digest;
use tandem_inference::model::InferenceModel;
use tandem_inference::release::{
    ArtifactError, ArtifactFormat, ArtifactKind, ArtifactRef, IMPLEMENTATION_VERSION,
    MANIFEST_SCHEMA_VERSION, MAX_ARTIFACT_BYTES, MAX_MANIFEST_BYTES, ManifestState, ReleaseId,
    ReleaseManifest, engine_digest,
};
use tandem_inference::segment::FeatureSchema;
use tandem_inference::strict_json::{JsonError, Sniffed, sniff};
use tandem_inference::tree::{
    GOLDEN_ARTIFACT, MAX_CLASSES, MAX_FEATURES, MAX_TREES, TREE_SCHEMA, TreeEnsemble, TreeError,
};

/// The bytes every artifact test names in a manifest.
fn model_bytes() -> Vec<u8> {
    GOLDEN_ARTIFACT.as_bytes().to_vec()
}

fn manifest() -> ReleaseManifest {
    manifest_for("r-2026-12-06-a", &model_bytes(), Vec::new())
}

fn bytes_of(manifest: &ReleaseManifest) -> Vec<u8> {
    manifest.to_json()
}

// --- the manifest itself --------------------------------------------------------------------------

/// A manifest survives a byte round trip, and its canonical form is a function of its content only.
#[test]
fn a_manifest_round_trips_through_its_own_bytes() {
    let original = manifest();
    let bytes = bytes_of(&original);
    let reparsed = ReleaseManifest::parse(&bytes).expect("a manifest the crate wrote");
    assert_eq!(original, reparsed);
    assert_eq!(
        bytes,
        bytes_of(&reparsed),
        "canonical bytes were not stable"
    );
    assert_eq!(
        original.content_digest().to_hex(),
        reparsed.content_digest().to_hex()
    );
    assert_eq!(
        digest_of(&bytes).to_hex(),
        original.content_digest().to_hex(),
        "the content digest is the sha256 of the canonical bytes"
    );
    // a field the reader does not know about is refused, so a typo cannot silently widen a release
    let with_extra = String::from_utf8(bytes.clone()).expect("utf-8").replacen(
        "\"schema_version\"",
        "\"unknown_field\": 1, \"schema_version\"",
        1,
    );
    assert!(matches!(
        ReleaseManifest::parse(with_extra.as_bytes()),
        Err(ArtifactError::Json(_))
    ));
}

/// Every part of the release id must be a real digest before a manifest may name a release.
#[test]
fn a_manifest_missing_a_release_part_is_refused() {
    let zeros = [0u8; 32];
    for (field, zero) in [
        ("engine", "engine_digest"),
        ("feature", "feature_digest"),
        ("model", "model_digest"),
        ("calibration", "calibration_digest"),
        ("policy", "policy_digest"),
    ] {
        let mut m = manifest();
        match zero {
            "engine_digest" => m.engine_digest = zeros,
            "feature_digest" => m.feature_digest = zeros,
            "model_digest" => m.model_digest = zeros,
            "calibration_digest" => m.calibration_digest = zeros,
            _ => m.policy_digest = zeros,
        }
        assert_eq!(m.validate(), Err(ArtifactError::Invalid(field)), "{field}");
        assert!(ReleaseManifest::parse(&bytes_of(&m)).is_err(), "{field}");
    }
}

/// A manifest has one shape: wrong version, no artifacts, or a bad timestamp is refused.
#[test]
fn a_manifest_that_describes_nothing_loadable_is_refused() {
    let mut m = manifest();
    m.schema_version = MANIFEST_SCHEMA_VERSION + 1;
    assert_eq!(m.validate(), Err(ArtifactError::Invalid("schema_version")));

    m = manifest();
    m.feature_schema_version = 0;
    assert_eq!(
        m.validate(),
        Err(ArtifactError::Invalid("feature_schema_version"))
    );

    m = manifest();
    m.created_at_ms = 0;
    assert_eq!(m.validate(), Err(ArtifactError::Invalid("created_at_ms")));

    m = manifest();
    m.artifacts.clear();
    assert_eq!(m.validate(), Err(ArtifactError::Invalid("artifacts")));

    // two artifacts of the same kind would leave "the model" ambiguous
    m = manifest();
    m.artifacts.push(artifact_ref(
        ArtifactKind::TreeEnsemble,
        "second-model",
        b"{\"schema\":\"tandem.tree-ensemble.v1\"}",
    ));
    assert_eq!(
        m.validate(),
        Err(ArtifactError::Invalid("duplicate artifact kind"))
    );

    m = manifest();
    m.artifacts[0].size_bytes = 0;
    assert_eq!(
        m.validate(),
        Err(ArtifactError::Invalid("artifact size_bytes"))
    );

    m = manifest();
    m.artifacts[0].size_bytes = MAX_ARTIFACT_BYTES as u64 + 1;
    assert_eq!(
        m.validate(),
        Err(ArtifactError::Invalid("artifact size_bytes"))
    );

    m = manifest();
    m.artifacts[0].digest = [0u8; 32];
    assert_eq!(m.validate(), Err(ArtifactError::Invalid("artifact digest")));

    // more artifacts than one release may hold
    m = manifest();
    for i in 0..MAX_KINDS_FILLER {
        let kind = match i % 4 {
            0 => ArtifactKind::Hsmm,
            1 => ArtifactKind::Calibration,
            2 => ArtifactKind::FeatureSchema,
            _ => ArtifactKind::PolicySnapshot,
        };
        if m.artifacts.iter().any(|a| a.kind == kind) {
            continue;
        }
        m.artifacts.push(artifact_ref(
            kind,
            &format!("extra-{i}"),
            format!("{{\"schema\":\"x{i}\"}}").as_bytes(),
        ));
    }
    m.validate().expect("one of each remaining kind");
    assert_eq!(m.artifacts.len(), 5);
}

const MAX_KINDS_FILLER: usize = 8;

/// A manifest is a small document on purpose: a megabyte of JSON is not a release description.
#[test]
fn an_oversized_or_empty_manifest_is_refused() {
    assert_eq!(
        ReleaseManifest::parse(&[]).unwrap_err(),
        ArtifactError::Empty
    );
    let huge = vec![b' '; MAX_MANIFEST_BYTES + 1];
    assert_eq!(
        ReleaseManifest::parse(&huge).unwrap_err(),
        ArtifactError::TooLarge {
            limit: MAX_MANIFEST_BYTES,
            found: MAX_MANIFEST_BYTES + 1,
        }
    );
    // whitespace is not a document
    assert!(matches!(
        ReleaseManifest::parse(b"   \n\t ").unwrap_err(),
        ArtifactError::UnsupportedFormat("binary")
    ));
}

// --- strict JSON as the only readable form ---------------------------------------------------------

/// Duplicate keys, trailing bytes, runaway nesting and absurd key lengths are all refused.
#[test]
fn a_manifest_that_is_not_one_strict_json_value_is_refused() {
    let text = String::from_utf8(bytes_of(&manifest())).expect("canonical json");

    let duplicated = format!("{}, \"state\": \"draft\"", text.trim_end_matches('}'));
    assert_eq!(
        ReleaseManifest::parse(duplicated.as_bytes()).unwrap_err(),
        ArtifactError::Json(JsonError::DuplicateKey("state".into()))
    );

    let trailing = format!("{text} {{}}");
    assert_eq!(
        ReleaseManifest::parse(trailing.as_bytes()).unwrap_err(),
        ArtifactError::Json(JsonError::TrailingInput)
    );

    let deep = format!("{}{}", "{{".repeat(40), text);
    assert_eq!(
        ReleaseManifest::parse(deep.as_bytes()).unwrap_err(),
        ArtifactError::Json(JsonError::TooDeep)
    );

    let long_key = format!("\"{}\": 1,", "a".repeat(80));
    let long = text.replacen('{', &format!("{{{long_key}"), 1);
    assert_eq!(
        ReleaseManifest::parse(long.as_bytes()).unwrap_err(),
        ArtifactError::Json(JsonError::KeyTooLong("a".repeat(80)))
    );

    // a non-finite number cannot be smuggled in
    let nan = text.replace("\"created_at_ms\":", "\"created_at_ms\": NaN, //");
    assert!(matches!(
        ReleaseManifest::parse(nan.as_bytes()).unwrap_err(),
        ArtifactError::Json(JsonError::Parse(_))
    ));

    // invalid UTF-8 inside a document that otherwise starts like JSON
    let mut broken = b"{\"schema_version\":".to_vec();
    broken.extend_from_slice(&[0xff, 0xfe, 0x00, 0x41]);
    assert_eq!(
        ReleaseManifest::parse(&broken).unwrap_err(),
        ArtifactError::Json(JsonError::NotUtf8)
    );
}

/// A file named by the right digest is still refused when it is not JSON: the pickle never runs.
#[test]
fn bytes_that_are_not_json_never_load_even_at_the_right_digest() {
    let blobs: [(&str, Vec<u8>, Sniffed); 8] = [
        (
            "pickle",
            vec![0x80, 0x05, 0x95, 0x01, 0x00, 0x00, 0x93],
            Sniffed::Pickle,
        ),
        (
            "gzip",
            vec![0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00],
            Sniffed::Gzip,
        ),
        (
            "zlib",
            vec![0x78, 0x9c, 0xab, 0x34, 0x00, 0x00],
            Sniffed::Zlib,
        ),
        ("bzip2", b"BZh91AY&SY".to_vec(), Sniffed::Bzip2),
        (
            "zip",
            vec![0x50, 0x4b, 0x03, 0x04, 0x14, 0x00],
            Sniffed::Zip,
        ),
        ("parquet", b"PAR1\x01\x02\x03".to_vec(), Sniffed::Parquet),
        ("utf16", vec![0xff, 0xfe, 0x7b, 0x00], Sniffed::Utf16),
        (
            "binary",
            vec![0x00, 0x01, 0x02, 0x03, 0x04],
            Sniffed::Binary,
        ),
    ];
    for (name, bytes, want) in blobs {
        assert_eq!(sniff(&bytes), want, "{name} sniffed wrong");
        let reference = artifact_ref(ArtifactKind::TreeEnsemble, "model", &bytes);
        let m = ReleaseManifest {
            artifacts: vec![reference],
            model_digest: *digest_of(&bytes).as_bytes(),
            ..manifest()
        };
        let parsed = ReleaseManifest::parse(&bytes_of(&m)).expect("the manifest itself is json");
        let err = parsed
            .verify(ArtifactKind::TreeEnsemble, &bytes)
            .expect_err("{name} loaded");
        assert_eq!(
            err,
            ArtifactError::UnsupportedFormat(want.as_str()),
            "{name}"
        );
    }
}

/// A manifest cannot even be written with a format other than JSON: the field has no other name.
#[test]
fn a_non_json_artifact_format_cannot_be_expressed() {
    for format in [
        "cbm", "bin", "pkl", "joblib", "onnx", "pickle", "json", "JSON_V1",
    ] {
        let json = canonical(&manifest_for("r-2026-12-06-a", &model_bytes(), Vec::new())).replace(
            "\"format\":\"json_v1\"",
            &format!("\"format\":\"{format}\""),
        );
        assert!(
            !json.contains("\"format\":\"json_v1\""),
            "the replacement did not apply"
        );
        assert!(
            matches!(
                ReleaseManifest::parse(json.as_bytes()),
                Err(ArtifactError::Json(JsonError::Parse(_)))
            ),
            "a manifest declaring {format} parsed"
        );
    }
    // the one format that does parse keeps its name
    assert_eq!(canonical(&ArtifactFormat::JsonV1), "\"json_v1\"");
}

// --- verify: the digest gate (M43) -----------------------------------------------------------------

/// Untouched bytes at the declared size and digest load, and the verified artifact keeps them.
#[test]
fn bytes_the_manifest_named_load_and_keep_their_digest() {
    let bytes = model_bytes();
    let m = manifest();
    let artifact = m
        .verify(ArtifactKind::TreeEnsemble, &bytes)
        .expect("the artifact the manifest named");
    assert_eq!(artifact.kind(), ArtifactKind::TreeEnsemble);
    assert_eq!(artifact.name(), "human-engagement");
    assert_eq!(artifact.digest(), digest_of(&bytes));
    assert_eq!(artifact.as_bytes(), bytes.as_slice());
    assert_eq!(
        artifact.digest().to_hex(),
        "51d3291f91286b941f4cd64e6ba7354a4e57514947797b9792810e7316f01572"
    );
    let reference = m
        .artifact(ArtifactKind::TreeEnsemble)
        .expect("a tree artifact");
    assert_eq!(
        digest_of(&bytes).to_hex(),
        Digest::from_bytes(reference.digest).to_hex()
    );
    assert_eq!(reference.size_bytes, bytes.len() as u64);
}

/// One changed byte is enough: the digest check is the whole point.
#[test]
fn a_single_changed_byte_fails_the_digest() {
    let m = manifest();
    let mut tampered = model_bytes();
    // flip a leaf weight's sign: same length, same shape, different model
    let before = tampered.len();
    let text = String::from_utf8(tampered.clone()).expect("utf-8");
    tampered = text.replace("[1.0, -1.0]", "[1.0, -1.1]").into_bytes();
    assert_eq!(tampered.len(), before, "the mutation kept the length");
    let err = m.verify(ArtifactKind::TreeEnsemble, &tampered).unwrap_err();
    match err {
        ArtifactError::DigestMismatch { expected, found } => {
            assert_eq!(expected, digest_of(&model_bytes()).to_hex());
            assert_eq!(found, digest_of(&tampered).to_hex());
            assert_ne!(expected, found);
            // the error names digests, never the content that differed
            assert!(!found.is_empty() && found.len() == 64);
            assert!(!expected.contains("1.0"));
        }
        other => panic!("a tampered artifact reported {other:?}"),
    }
}

/// A file of the wrong length is refused before the digest is even computed, so size is checked twice.
#[test]
fn an_artifact_of_the_declared_length_but_wrong_bytes_is_still_refused() {
    let real = model_bytes();
    let mut same_length = real.clone();
    let last = same_length.len() - 1;
    same_length[last] = b'}';
    same_length[20] = b' ';
    let m = manifest();
    // a byte swap that keeps the length: SizeMismatch cannot catch it, the digest must
    assert_eq!(same_length.len(), real.len());
    assert!(matches!(
        m.verify(ArtifactKind::TreeEnsemble, &same_length)
            .unwrap_err(),
        ArtifactError::DigestMismatch { .. }
    ));

    let mut truncated = real.clone();
    truncated.truncate(real.len() - 1);
    assert_eq!(
        m.verify(ArtifactKind::TreeEnsemble, &truncated)
            .unwrap_err(),
        ArtifactError::SizeMismatch {
            declared: real.len() as u64,
            found: (real.len() - 1) as u64,
        }
    );

    let mut padded = real.clone();
    padded.push(b'\n');
    assert_eq!(
        m.verify(ArtifactKind::TreeEnsemble, &padded).unwrap_err(),
        ArtifactError::SizeMismatch {
            declared: real.len() as u64,
            found: (real.len() + 1) as u64,
        }
    );

    // an artifact past the size cap is refused outright, before hashing
    let oversized = vec![b' '; MAX_ARTIFACT_BYTES + 1];
    let big = ReleaseManifest {
        artifacts: vec![ArtifactRef {
            size_bytes: oversized.len() as u64,
            digest: *digest_of(&oversized).as_bytes(),
            ..artifact_ref(ArtifactKind::TreeEnsemble, "model", &oversized)
        }],
        ..manifest()
    };
    assert!(
        big.validate().is_err(),
        "an over-cap artifact must not be nameable"
    );
    assert_eq!(
        m.verify(ArtifactKind::TreeEnsemble, &oversized)
            .unwrap_err(),
        ArtifactError::TooLarge {
            limit: MAX_ARTIFACT_BYTES,
            found: oversized.len(),
        }
    );
}

/// A kind the manifest never named has no bytes that could satisfy it.
#[test]
fn a_kind_the_manifest_does_not_name_has_no_artifact() {
    let m = manifest();
    assert_eq!(
        m.verify(ArtifactKind::Hsmm, b"{}").unwrap_err(),
        ArtifactError::MissingArtifact(ArtifactKind::Hsmm)
    );
    assert_eq!(
        m.verify(ArtifactKind::Calibration, b"{}").unwrap_err(),
        ArtifactError::MissingArtifact(ArtifactKind::Calibration)
    );
    assert!(m.artifact(ArtifactKind::TreeEnsemble).is_some());
    assert!(m.artifact(ArtifactKind::Hsmm).is_none());
}

/// A verified artifact is the only way to parse: the typed read happens on bytes already vouched for.
#[test]
fn a_verified_artifact_parses_into_the_declared_shape() {
    let m = manifest();
    let artifact = m
        .verify(ArtifactKind::TreeEnsemble, &model_bytes())
        .expect("verified bytes");
    let raw: serde_json::Value = artifact.parse().expect("a json object");
    assert_eq!(raw["schema"].as_str(), Some(TREE_SCHEMA));
    assert_eq!(raw["feature_schema_version"].as_u64(), Some(2));
    assert_eq!(raw["trees"].as_array().map(|t| t.len()), Some(2));
    assert_eq!(raw["classes"].as_array().map(|c| c.len()), Some(2));

    // and the model built from it reports the same artifact digest the manifest named
    let ensemble = TreeEnsemble::from_artifact(&artifact, m.release_id()).expect("the named model");
    assert_eq!(ensemble.artifact_digest(), digest_of(&model_bytes()));
    assert_eq!(ensemble.tree_count(), 2);
    assert_eq!(ensemble.features().len(), 4);
    assert_eq!(ensemble.classes().len(), 2);
    assert_eq!(ensemble.release(), &m.release_id());
    assert_eq!(ensemble.feature_schema_version(), m.feature_schema_version);
}

// --- the model refuses a release that names something else -----------------------------------------

/// A release whose model part points at different bytes cannot adopt this ensemble (M43, M42).
#[test]
fn a_model_cannot_claim_a_release_that_named_another_artifact() {
    let m = manifest();
    let artifact = m
        .verify(ArtifactKind::TreeEnsemble, &model_bytes())
        .expect("verified bytes");

    let swapped = ReleaseId::from_parts(
        engine_digest(),
        FeatureSchema::current().digest(),
        digest_of(b"a-different-tree-file"),
        digest_of(b"calibration"),
        digest_of(b"strict-v1"),
    );
    let named_elsewhere = TreeEnsemble::from_artifact(&artifact, swapped).unwrap_err();
    assert!(
        named_elsewhere
            .to_string()
            .contains("a different model artifact"),
        "{named_elsewhere}"
    );
    let adopted_elsewhere = TreeEnsemble::from_json(&model_bytes())
        .expect("a bare model")
        .with_release(swapped)
        .unwrap_err();
    assert!(
        adopted_elsewhere
            .to_string()
            .contains("a different model artifact"),
        "{adopted_elsewhere}"
    );

    // the same model does adopt the release that named it
    let bare = TreeEnsemble::from_json(&model_bytes()).expect("a bare model");
    let adopted = bare
        .with_release(m.release_id())
        .expect("the matching release");
    assert_eq!(adopted.release(), &m.release_id());
}

/// Bytes verified as some other kind cannot be handed to the tree loader.
#[test]
fn an_artifact_of_another_kind_is_not_a_tree_ensemble() {
    let calibration = b"{\"schema_version\":1}".to_vec();
    let m = ReleaseManifest {
        artifacts: vec![artifact_ref(
            ArtifactKind::Calibration,
            "calibration",
            &calibration,
        )],
        calibration_digest: *digest_of(&calibration).as_bytes(),
        ..manifest()
    };
    let artifact = m
        .verify(ArtifactKind::Calibration, &calibration)
        .expect("verified calibration");
    let wrong_kind = TreeEnsemble::from_artifact(&artifact, m.release_id()).unwrap_err();
    assert!(
        wrong_kind.to_string().contains("not the tree ensemble"),
        "{wrong_kind}"
    );
}

/// A file whose digest the manifest named, but whose contents are not a tree artifact, fails to build.
#[test]
fn json_that_is_not_a_tree_artifact_does_not_become_a_model() {
    // shaped like a tree artifact, but declaring a schema this loader does not implement
    let not_a_model = GOLDEN_ARTIFACT
        .replace("tandem.tree-ensemble.v1", "tandem.tree-ensemble.v2")
        .into_bytes();
    let reference = artifact_ref(ArtifactKind::TreeEnsemble, "model", &not_a_model);
    let m = ReleaseManifest {
        artifacts: vec![reference],
        model_digest: *digest_of(&not_a_model).as_bytes(),
        ..manifest()
    };
    let artifact = m
        .verify(ArtifactKind::TreeEnsemble, &not_a_model)
        .expect("the digest matches");
    assert!(matches!(
        TreeEnsemble::from_artifact(&artifact, m.release_id()).unwrap_err(),
        TreeError::WrongSchema
    ));
}

// --- the release id as a value ----------------------------------------------------------------------

/// The fingerprint covers all five parts, so no two releases that differ anywhere collide.
#[test]
fn a_release_fingerprint_changes_with_any_part() {
    let base = ReleaseId::from_parts(
        engine_digest(),
        FeatureSchema::current().digest(),
        digest_of(b"model"),
        digest_of(b"calibration"),
        digest_of(b"strict-v1"),
    );
    let mut seen = vec![base.fingerprint().to_hex()];
    for (i, digest) in [
        digest_of(b"other-engine"),
        digest_of(b"other-features"),
        digest_of(b"other-model"),
        digest_of(b"other-calibration"),
        digest_of(b"other-policy"),
    ]
    .into_iter()
    .enumerate()
    {
        let parts = [
            digest_of(b"engine"),
            FeatureSchema::current().digest(),
            digest_of(b"model"),
            digest_of(b"calibration"),
            digest_of(b"strict-v1"),
        ];
        let mut changed = parts;
        changed[i] = digest;
        let id = ReleaseId::from_parts(changed[0], changed[1], changed[2], changed[3], changed[4]);
        let hex = id.fingerprint().to_hex();
        assert!(!seen.contains(&hex), "fingerprint collision at part {i}");
        seen.push(hex);
        assert_ne!(id, base);
    }
    assert_eq!(seen.len(), 6);
    assert_eq!(base.parts().len(), 5);
    assert_eq!(base.parts()[2], digest_of(b"model"));
}

/// An incomplete release cannot decide anything, and says which part is missing.
#[test]
fn an_incomplete_release_names_its_missing_part() {
    let mut id = ReleaseId::from_parts(
        engine_digest(),
        FeatureSchema::current().digest(),
        digest_of(b"model"),
        digest_of(b"calibration"),
        digest_of(b"strict-v1"),
    );
    assert!(id.is_complete());
    assert_eq!(id.missing_part(), None);
    id.calibration_digest = [0u8; 32];
    assert!(!id.is_complete());
    assert_eq!(id.missing_part(), Some("calibration"));
    let zeroed = ReleaseId::from_parts(
        Digest::ZERO,
        Digest::ZERO,
        Digest::ZERO,
        Digest::ZERO,
        Digest::ZERO,
    );
    assert_eq!(zeroed.missing_part(), Some("engine"));
    assert!(!zeroed.is_complete());
}

/// The text form of a release id is five named hex parts, for a log line that stays readable.
#[test]
fn a_release_id_prints_its_five_parts() {
    let id = manifest().release_id();
    let text = id.to_string();
    let parts: Vec<&str> = text.split('.').collect();
    assert_eq!(parts.len(), 5, "{text}");
    for (name, part) in ["engine", "feature", "model", "calibration", "policy"]
        .iter()
        .zip(parts)
    {
        assert!(part.starts_with(&format!("{name}:")), "{part}");
        assert_eq!(part.split(':').nth(1).map(str::len), Some(64));
    }
    assert!(format!("{id:?}").starts_with("ReleaseId("));
}

/// Digests travel as hex, with and without the `sha256:` prefix the engine writes.
#[test]
fn digests_are_hex_and_refuse_anything_else() {
    let digest = engine_digest();
    assert_eq!(digest.to_hex().len(), 64);
    assert_eq!(Digest::from_hex(&digest.to_hex()).unwrap(), digest);
    assert_eq!(
        digest.to_hex().parse::<Digest>().unwrap(),
        Digest::from_hex(&format!("sha256:{}", digest.to_hex())).unwrap()
    );
    for junk in [
        "",
        "zz",
        &"0".repeat(63),
        &"0".repeat(65),
        "sha256:",
        &"0".repeat(64).to_uppercase().replace('0', "g"),
    ] {
        assert!(Digest::from_hex(junk).is_err(), "{junk:?} parsed");
    }
    assert!(Digest::ZERO.is_zero());
    assert!(!digest.is_zero());
    assert_eq!(Digest::from_bytes([7u8; 32]).as_bytes(), &[7u8; 32]);
    assert_eq!(canonical(&digest), format!("\"{}\"", digest.to_hex()));
}

// --- frozen digests (M41) ---------------------------------------------------------------------------

/// The engine part of a release id is a function of these three published constants, and this is its
/// frozen value. A change to the implementation version, the quantizer or the reason-code table moves it,
/// which is exactly what a release must not do silently.
#[test]
fn the_engine_digest_is_frozen() {
    assert_eq!(IMPLEMENTATION_VERSION, "1.0.0");
    assert_eq!(
        tandem_inference::estimate::QUANTIZER_VERSION,
        "ppm-half-to-even-v1"
    );
    assert_eq!(tandem_inference::estimate::REASON_CODES_VERSION, 1);
    assert_eq!(
        engine_digest().to_hex(),
        "d3e541b2a69198841d30a099a99b4a4351252bed605649c54946c233cb9b2602"
    );
    assert_eq!(engine_digest(), engine_digest());
    assert_eq!(
        MAX_MANIFEST_BYTES,
        1 << 20,
        "a manifest is 1 MiB by contract"
    );
    assert_eq!(MAX_ARTIFACT_BYTES, 32 << 20);
    assert_eq!(MAX_TREES, 1024);
    assert_eq!(MAX_FEATURES, 64);
    assert_eq!(MAX_CLASSES, 6);
    assert_eq!(ArtifactKind::TreeEnsemble.as_str(), "tree-ensemble");
    assert_eq!(ArtifactKind::Hsmm.as_str(), "hsmm");
    assert_eq!(ArtifactKind::Calibration.as_str(), "calibration");
    assert_eq!(ArtifactKind::FeatureSchema.as_str(), "feature-schema");
    assert_eq!(ArtifactKind::PolicySnapshot.as_str(), "policy-snapshot");
}

/// The feature vocabulary is frozen too: its digest is a release part, so a new feature name is a new
/// release rather than a silent redefinition.
#[test]
fn the_feature_schema_digest_is_frozen() {
    let schema = FeatureSchema::current();
    assert_eq!(schema.version, 2);
    assert_eq!(schema.features().len(), 34);
    assert_eq!(
        schema.digest().to_hex(),
        "f1510a4544ae95f16e75a19664a3f2ea11f6688006bd45f7ae2b54d0ba1b181b"
    );
    // a narrower schema is a different digest, and so a different release
    let narrow = FeatureSchema::new(1, vec![FeatureSchema::current().features()[0]])
        .expect("a one-feature schema");
    assert_ne!(narrow.digest(), schema.digest());
    assert_eq!(narrow.features().len(), 1);
    assert!(narrow.allows(schema.features()[0]));
    assert!(!narrow.allows(schema.features()[1]));
    assert_eq!(narrow.index_of(schema.features()[0]), Some(0));
    assert_eq!(narrow.index_of(schema.features()[1]), None);
    assert!(FeatureSchema::new(0, vec![schema.features()[0]]).is_err());
    assert!(FeatureSchema::new(1, Vec::new()).is_err());
    assert!(
        FeatureSchema::new(1, vec![schema.features()[0], schema.features()[0]]).is_err(),
        "a repeated feature would make the digest ambiguous"
    );
}

/// Two runs of the whole load path produce the same release id, byte for byte.
#[test]
fn loading_a_release_twice_gives_the_same_id() {
    let mut ids = Vec::new();
    for _ in 0..3 {
        let bytes = model_bytes();
        let m = ReleaseManifest::parse(&bytes_of(&manifest_for(
            "r-2026-12-06-a",
            &bytes,
            Vec::new(),
        )))
        .expect("reparse");
        let artifact = m
            .verify(ArtifactKind::TreeEnsemble, &bytes)
            .expect("verify");
        let ensemble = TreeEnsemble::from_artifact(&artifact, m.release_id()).expect("load");
        ids.push((
            ensemble.release().fingerprint().to_hex(),
            ensemble.artifact_digest().to_hex(),
            m.content_digest().to_hex(),
        ));
    }
    assert_eq!(ids[0], ids[1]);
    assert_eq!(ids[1], ids[2]);
}

/// A manifest keeps its state as recorded: this crate never promotes a release.
#[test]
fn a_manifest_records_state_without_promoting_anything() {
    for state in [
        ManifestState::Draft,
        ManifestState::Approved,
        ManifestState::Active,
        ManifestState::Retired,
    ] {
        let m = ReleaseManifest {
            state,
            ..manifest()
        };
        let parsed = ReleaseManifest::parse(&bytes_of(&m)).expect("reparse");
        assert_eq!(parsed.state, state);
        assert_eq!(parsed.release_id(), m.release_id());
    }
    // a slug is a bounded lowercase identifier, so a path or a shell fragment cannot be a release name
    for bad in [
        "../etc/passwd",
        "R-UPPER",
        &"x".repeat(60),
        "",
        "with space",
        "a*b",
        "a/b",
    ] {
        assert!(
            tandem_events::Slug::new(bad).is_none(),
            "{bad:?} was accepted as a slug"
        );
    }
    assert!(tandem_events::Slug::new("r-2026-12-06.a_1").is_some());
    // and a manifest carrying one cannot be written at all
    let json = canonical(&manifest()).replace(
        "\"release\":\"r-2026-12-06-a\"",
        "\"release\":\"../../etc/passwd\"",
    );
    assert_ne!(json, canonical(&manifest()));
    assert!(matches!(
        ReleaseManifest::parse(json.as_bytes()),
        Err(ArtifactError::Json(_))
    ));
}
