// SPDX-License-Identifier: AGPL-3.0-only

//! The loader accepts one thing: a bundle that is signed, intact, current and reproducible. Every other case
//! here is a refusal. The model is the inference crate's hand-written test ensemble, not a trained one.

use std::fs;
use std::path::PathBuf;
use tandem_inference::calibrate::{Calibration, CalibrationTarget};
use tandem_manifest::sign::TrustedKey;
use tandem_manifest::{Signed, SigningKey, TrustStore};
use tandem_research::bundle::{
    self, Evidence, MANIFEST_FILE, Mode, ModelPolicy, POLICY_SCHEMA, Package,
};

const TREE: &[u8] = include_bytes!("../../inference/testdata/tree-ensemble-v1.json");
const NOW: i64 = 1_700_000_000_000;

fn key(seed: u8) -> SigningKey {
    SigningKey::from_bytes(&[seed; 32])
}

fn trust(key: &SigningKey) -> TrustStore {
    TrustStore::from_keys([TrustedKey {
        key_id: key.key_id(),
        public_key: key.verifying_key().to_hex(),
        label: "test".into(),
        valid_from_ms: 0,
        valid_until_ms: None,
        revoked_at_ms: None,
        replaced_by: None,
    }])
    .unwrap()
}

fn policy() -> ModelPolicy {
    ModelPolicy {
        schema: POLICY_SCHEMA.into(),
        modes: vec![Mode::Strict],
        evidence: Evidence::Synthetic,
        expires_at_ms: NOW + 1_000,
    }
}

fn written(policy: &ModelPolicy) -> (tempfile::TempDir, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("bundle");
    bundle::write(
        &dir,
        &Package {
            name: "test-release",
            trained_on: "hand-written",
            exporter: "test",
            tree: TREE,
            calibration: &Calibration::identity(CalibrationTarget::CreditedMass),
            policy,
            golden_inputs: &[vec![("human_edit_count".into(), Some(3.0))]],
            created_at_ms: NOW,
        },
        &key(1),
    )
    .unwrap();
    (root, dir)
}

fn refused(dir: &PathBuf, store: &TrustStore, at: i64) -> String {
    format!("{:#}", bundle::load(dir, store, at).unwrap_err())
}

#[test]
fn a_signed_bundle_loads_with_its_own_identity() {
    let (_root, dir) = written(&policy());
    let loaded = bundle::load(&dir, &trust(&key(1)), NOW).unwrap();
    assert!(loaded.synthetic());
    assert!(loaded.allows(Mode::Strict));
    assert!(!loaded.allows(Mode::DelegationInclusive));
    assert!(loaded.release.is_complete());
    assert!(loaded.manifest_digest.starts_with("sha256:"));
    assert_eq!(loaded.name, "test-release");
}

#[test]
fn only_a_trusted_unrevoked_key_may_sign() {
    let (_root, dir) = written(&policy());
    assert!(refused(&dir, &trust(&key(2)), NOW).contains("not in the trust store"));
    let mut revoked = trust(&key(1));
    revoked.revoke(&key(1).key_id(), NOW - 1).unwrap();
    assert!(refused(&dir, &revoked, NOW).contains("revoked"));
}

#[test]
fn a_changed_artifact_or_manifest_is_refused() {
    let (_root, dir) = written(&policy());
    let store = trust(&key(1));
    let model = fs::read_to_string(dir.join("model.json")).unwrap();
    fs::write(dir.join("model.json"), model.replacen('1', "2", 1)).unwrap();
    assert!(refused(&dir, &store, NOW).contains("digest"));
    fs::write(dir.join("model.json"), model).unwrap();

    let mut envelope: Signed =
        serde_json::from_slice(&fs::read(dir.join(MANIFEST_FILE)).unwrap()).unwrap();
    envelope.body["trained_on"] = "something-else".into();
    fs::write(
        dir.join(MANIFEST_FILE),
        serde_json::to_vec(&envelope).unwrap(),
    )
    .unwrap();
    assert!(refused(&dir, &store, NOW).contains("signature"));
}

#[test]
fn missing_extra_and_linked_files_are_refused() {
    let store = trust(&key(1));
    let (_root, dir) = written(&policy());
    fs::remove_file(dir.join("calibration.json")).unwrap();
    assert!(refused(&dir, &store, NOW).contains("calibration.json is missing"));

    let (_root, dir) = written(&policy());
    fs::write(dir.join("hook.sh"), "#!/bin/sh").unwrap();
    assert!(refused(&dir, &store, NOW).contains("unexpected file"));

    #[cfg(unix)]
    {
        let (root, dir) = written(&policy());
        let outside = root.path().join("outside.json");
        fs::rename(dir.join("model.json"), &outside).unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("model.json")).unwrap();
        assert!(refused(&dir, &store, NOW).contains("not a regular file"));
    }
}

#[test]
fn expiry_and_an_unknown_policy_are_refused() {
    let store = trust(&key(1));
    let (_root, dir) = written(&policy());
    assert!(refused(&dir, &store, NOW + 1_000).contains("expired"));
    let (_root, dir) = written(&ModelPolicy {
        schema: "tandem.model-policy.v9".into(),
        ..policy()
    });
    assert!(refused(&dir, &store, NOW).contains("policy snapshot"));
}

#[test]
fn a_model_for_another_engine_is_refused_even_when_properly_signed() {
    let (_root, dir) = written(&policy());
    let envelope: Signed =
        serde_json::from_slice(&fs::read(dir.join(MANIFEST_FILE)).unwrap()).unwrap();
    for (field, words) in [
        ("engine_digest", "engine version"),
        ("feature_digest", "feature schema"),
    ] {
        let mut body = envelope.body.clone();
        body[field] = "ab".repeat(32).into();
        let resigned =
            Signed::sign_in_domain(&tandem_manifest::Domain::MODEL, &body, &key(1)).unwrap();
        fs::write(
            dir.join(MANIFEST_FILE),
            serde_json::to_vec(&resigned).unwrap(),
        )
        .unwrap();
        assert!(
            refused(&dir, &trust(&key(1)), NOW).contains(words),
            "{field}"
        );
    }
    // A signature made for another purpose does not open a model release.
    let other =
        Signed::sign_in_domain(&tandem_manifest::Domain::RELEASE, &envelope.body, &key(1)).unwrap();
    fs::write(dir.join(MANIFEST_FILE), serde_json::to_vec(&other).unwrap()).unwrap();
    assert!(refused(&dir, &trust(&key(1)), NOW).contains("not for a model release"));
}
