// SPDX-License-Identifier: AGPL-3.0-only
//! Synthetic correctness fixtures only. These tests measure no real fraud rate.
use ply::audit::*;
use ply::model::{leaf_id, Metric, Origin, SplitMix64, TrustLevel, Window};
use rand::{rngs::StdRng, SeedableRng};
use std::collections::BTreeSet;

fn window(start: i64, project: &str) -> Window {
    Window::new(start, start + 60, project, Origin::Human)
        .with_count(Metric::DiffAdded, 4)
        .with_count(Metric::DiffRemoved, 1)
        .with_count(Metric::DiffHunks, 1)
        .with_count(Metric::TypedChars, 20)
}

fn windows_at(start: i64) -> Vec<Window> { vec![window(start, "alpha"), window(start + 60, "beta")] }
fn segment(start: i64, seed: u64) -> LocalSegment {
    create_segment("synthetic-account", &windows_at(start), &[7; 32], &mut StdRng::seed_from_u64(seed)).unwrap()
}

#[test]
fn encryption_roundtrip_wrong_key_and_independent_nonces() {
    let local = segment(0, 1);
    let decrypted = decrypt_segment(&local.encrypted, &local.commitment, &[7; 32]).unwrap();
    assert_eq!(decrypted, windows_at(0));
    assert_eq!(local.commitment.metadata.segment_id, "0-600");
    assert_eq!(local.commitment.metadata.leaf_count, 2);
    let error = decrypt_segment(&local.encrypted, &local.commitment, &[8; 32]).unwrap_err();
    assert!(matches!(error, AuditError::Encryption));
    assert_eq!(record_failure(&local.commitment.metadata.segment_id, &error).outcome, AuditOutcome::OpenFailed);
    let other = segment(0, 2);
    assert_ne!(local.encrypted.nonce, other.encrypted.nonce);
    assert_ne!(local.encrypted.ciphertext, other.encrypted.ciphertext);
    assert_eq!(local.commitment.merkle_root, other.commitment.merkle_root);
}

#[test]
fn retention_deletes_only_expired_plaintext() {
    let directory = tempfile::tempdir().unwrap();
    let store = LocalAuditStore::new(directory.path());
    let old = PlaintextSegment { segment_id: "old".into(), created_at: 0, windows: windows_at(0) };
    let recent = PlaintextSegment { segment_id: "recent".into(), created_at: 20, windows: windows_at(0) };
    let old_path = directory.path().join("old.plaintext");
    let recent_path = directory.path().join("recent.plaintext");
    std::fs::write(&old_path, serde_json::to_vec(&old).unwrap()).unwrap();
    std::fs::write(&recent_path, serde_json::to_vec(&recent).unwrap()).unwrap();
    let encrypted_path = store.save_segment(&segment(0, 44), 0).unwrap();
    let deleted = store.delete_expired_plaintext(DEFAULT_RETENTION_SECONDS + 10, &RetentionPolicy::default()).unwrap();
    assert_eq!(deleted, vec!["old"]);
    assert!(!old_path.exists());
    assert!(recent_path.exists());
    assert!(encrypted_path.exists());
    let stored: StoredSegment = serde_json::from_slice(&std::fs::read(encrypted_path).unwrap()).unwrap();
    assert_eq!(decrypt_segment(&stored.encrypted, &stored.commitment, &[7; 32]).unwrap(), windows_at(0));
}

#[test]
fn valid_full_opening_verifies_canonical_proofs_and_features() {
    let local = segment(0, 3);
    let opening = local.open().unwrap();
    let summary = verify_opening(&local.commitment, &opening).unwrap();
    assert_eq!(summary, local.commitment.metadata.feature_summary);
    assert_eq!(opening.leaves[0].start, 0);
    assert_eq!(opening.proofs[0].leaf_index, 0);
}

#[test]
fn selective_opening_returns_only_requested_leaves() {
    let local = segment(0, 4);
    let requested = vec![local.commitment.metadata.leaf_ids[1].clone()];
    let request = request_opening(&local.commitment, &requested, 100).unwrap();
    assert_eq!(request.state, OpeningState::Requested);
    let opened = fulfill_opening(&local, request, 99).unwrap();
    let opening = opened.opening.as_ref().unwrap();
    assert_eq!(opening.leaves.len(), 1);
    assert_eq!(opening.proofs.len(), 1);
    assert_eq!(leaf_id(&opening.leaves[0]), requested[0]);
    assert_eq!(opening.proofs[0].leaf_index, 1);
    assert_eq!(verify_server_opening(&local.commitment, &opened).unwrap(), local.commitment.metadata.leaf_feature_summaries[1]);
}

#[test]
fn selective_opening_rejects_same_count_substitution() {
    let local = segment(0, 41);
    let requested = vec![local.commitment.metadata.leaf_ids[1].clone()];
    let request = request_opening(&local.commitment, &requested, 100).unwrap();
    let mut opened = fulfill_opening(&local, request, 99).unwrap();
    let mut alternate = local.open().unwrap();
    alternate.leaves.truncate(1);
    alternate.proofs.truncate(1);
    opened.opened_leaf_ids = vec![leaf_id(&alternate.leaves[0])];
    opened.opening = Some(alternate);
    assert!(matches!(verify_server_opening(&local.commitment, &opened), Err(AuditError::LeafMismatch(_))));
}

#[test]
fn changed_leaf_fails_inclusion_verification() {
    let local = segment(0, 5);
    let mut opening = local.open().unwrap();
    opening.leaves[0].error_hash = Some("00".repeat(32));
    let error = verify_opening(&local.commitment, &opening).unwrap_err();
    assert!(matches!(error, AuditError::ProofMismatch(_)));
    assert_eq!(record_failure(&local.commitment.metadata.segment_id, &error).outcome, AuditOutcome::Mismatch);
}

#[test]
fn changed_committed_leaf_features_fail_even_with_valid_proofs() {
    let local = segment(0, 6);
    let opening = local.open().unwrap();
    let mut commitment = local.commitment.clone();
    commitment.metadata.leaf_feature_summaries[0].window_count = 99;
    let error = verify_opening(&commitment, &opening).unwrap_err();
    assert!(matches!(error, AuditError::FeatureMismatch(_)));
    assert_eq!(record_failure(&commitment.metadata.segment_id, &error).outcome, AuditOutcome::Mismatch);
}

#[test]
fn changed_full_segment_features_fail() {
    let local = segment(0, 7);
    let opening = local.open().unwrap();
    let mut commitment = local.commitment.clone();
    commitment.metadata.feature_summary.window_seconds = 1;
    assert!(matches!(verify_opening(&commitment, &opening), Err(AuditError::FeatureMismatch(_))));
}

#[test]
fn missing_opening_is_not_success() {
    let local = segment(0, 8);
    let request = request_opening(&local.commitment, &local.commitment.metadata.leaf_ids[..1], 100).unwrap();
    let error = verify_server_opening(&local.commitment, &request).unwrap_err();
    assert!(matches!(error, AuditError::MissingOpening(_)));
    let record = record_failure(&local.commitment.metadata.segment_id, &error);
    assert_eq!(record.outcome, AuditOutcome::MissingOpening);
    assert_ne!(record.outcome, AuditOutcome::Verified);
}

#[test]
fn explicit_decline_and_expiry_are_distinct_and_unverified() {
    let local = segment(0, 9);
    let request = request_opening(&local.commitment, &local.commitment.metadata.leaf_ids[..1], 100).unwrap();
    let declined = decline_opening(request.clone(), 50).unwrap();
    assert_eq!(declined.state, OpeningState::Declined);
    let decline_error = verify_server_opening(&local.commitment, &declined).unwrap_err();
    assert!(matches!(decline_error, AuditError::Declined(_)));
    assert_eq!(record_failure(&declined.segment_id, &decline_error).outcome, AuditOutcome::Declined);
    let mut policy = TrustPolicy::default();
    policy.slow_reward_delay_seconds = 10;
    let mut trust = TrustState::new("synthetic-account");
    trust.apply_audit(&record_failure(&declined.segment_id, &decline_error), &policy);
    assert_eq!(trust, TrustState::new("synthetic-account"));
    let error = fulfill_opening(&local, request, 100).unwrap_err();
    assert!(matches!(error, AuditError::Expired(_)));
    assert_eq!(record_failure(&local.commitment.metadata.segment_id, &error).outcome, AuditOutcome::Expired);
}

#[test]
fn selection_is_deterministic_and_always_includes_cruxes() {
    let candidates = vec![
        SegmentCandidate { segment_id: "0-600".into(), claimed_crux: false, uncertainty_milli: 900, correlation_milli: 0 },
        SegmentCandidate { segment_id: "600-1200".into(), claimed_crux: true, uncertainty_milli: 0, correlation_milli: 0 },
        SegmentCandidate { segment_id: "1200-1800".into(), claimed_crux: false, uncertainty_milli: 100, correlation_milli: 0 },
    ];
    let first = select_segments(&candidates, 1, &mut SplitMix64(42)).unwrap();
    let second = select_segments(&candidates, 1, &mut SplitMix64(42)).unwrap();
    assert_eq!(first, second);
    assert_eq!(first.random_segment_ids.len(), 1);
    assert_eq!(first.crux_segment_ids, vec!["600-1200"]);
    assert!(first.all_segment_ids.contains(&"600-1200".into()));
    assert!(first.all_segment_ids.contains(&first.random_segment_ids[0]));
}

#[test]
fn stated_synthetic_fabricated_log_fixture_fails_at_one_quarter() {
    // Fixture: 20 independent synthetic segments; exactly 5 have one changed leaf.
    let mut rng = StdRng::seed_from_u64(0xfab_1ca7ed);
    let mut failed = 0usize;
    for index in 0..20i64 {
        let local = create_segment("synthetic-fixture", &windows_at(index * 600), &[7; 32], &mut rng).unwrap();
        let mut opening = local.open().unwrap();
        if index % 4 == 0 { opening.leaves[0].error_hash = Some("11".repeat(32)); }
        if verify_opening(&local.commitment, &opening).is_err() { failed += 1; }
    }
    assert_eq!(failed, 5);
    assert_eq!(failed as f64 / 20.0, 0.25);
}

#[test]
fn trust_penalizes_mismatch_and_slowly_rewards_accurate_agent_declarations() {
    let mut policy = TrustPolicy::default();
    policy.slow_reward_delay_seconds = 100;
    let mut trust = TrustState::new("synthetic-account");
    assert_eq!(trust.level, TrustLevel::L1);
    let mismatch = AuditRecord { schema_version: 1, segment_id: "0-600".into(), outcome: AuditOutcome::Mismatch, detail: "synthetic".into(), synthetic: true };
    trust.apply_audit(&mismatch, &policy);
    assert_eq!(trust.level, TrustLevel::L0);
    assert_eq!(trust.score_milli, 0);
    let declaration = Declaration { origin: Origin::Agent, away: false, outcome: DeclarationOutcome::Accurate, verified_at: 1_000, server_verified: true };
    assert!(!trust.apply_declaration(&declaration, 1_050, &policy));
    for index in 0..22 {
        let mut current = declaration.clone();
        current.verified_at += index * 1_000;
        assert!(trust.apply_declaration(&current, current.verified_at + 100, &policy));
    }
    assert_eq!(trust.score_milli, 550);
    assert_eq!(trust.level, TrustLevel::L2);
    assert!(!trust.apply_declaration(&declaration, 2_000, &policy));
    let human = Declaration { origin: Origin::Human, away: false, outcome: DeclarationOutcome::Accurate, verified_at: 50_000, server_verified: true };
    assert!(!trust.apply_declaration(&human, 50_100, &policy));
    let mut self_asserted = declaration.clone();
    self_asserted.verified_at = 60_000;
    self_asserted.server_verified = false;
    assert!(!trust.apply_declaration(&self_asserted, 60_100, &policy));
}

#[test]
fn audit_probability_is_published_clamped_and_trust_adjusted() {
    let policy = TrustPolicy::default();
    let low = published_audit_probability(&policy, 3_600, TrustLevel::L0).unwrap();
    let high = published_audit_probability(&policy, 3_600, TrustLevel::L3).unwrap();
    assert!((0.0..=1.0).contains(&low));
    assert!((0.0..=1.0).contains(&high));
    assert!(low > high);
    assert!(published_audit_probability(&policy, 7_200, TrustLevel::L0).unwrap() > low);
    assert_eq!(audit_probability(0.2, -1.0, 0.5, 1.0), 0.0);
    assert_eq!(audit_probability(2.0, 100.0, 1.0, 1.0), 1.0);
    assert!(minimum_families(&policy, TrustLevel::L0) > minimum_families(&policy, TrustLevel::L3));
}

#[test]
fn comprehension_questions_and_answers_stay_local() {
    let source = window(0, "private-project-name");
    let answers = vec!["private answer one".into(), "private answer two".into()];
    let local = generate_comprehension_receipt("0-600", &source, &answers).unwrap();
    assert!(local.questions[0].prompt.contains("private-project-name"));
    let upload = upload_comprehension_receipt(&local, 1).unwrap();
    let json = serde_json::to_string(&upload).unwrap();
    assert!(!json.contains("private answer"));
    assert!(!json.contains("private-project-name"));
    assert!(!json.contains("prompt"));
    assert!(!json.contains("metadata_description"));
    assert_eq!(upload.question_count, 2);
    assert_eq!(upload.answer_count, 2);
    assert_eq!(upload.correct_count, 1);
    assert!(upload_comprehension_receipt(&local, 3).is_err());
}

fn diff(account: &str, device: &str, tokens: &[&str]) -> NormalizedDiff {
    NormalizedDiff { account_id: account.into(), device_key: device.into(), normalized_tokens: tokens.iter().map(|v| (*v).into()).collect(), cadence_seconds: vec![2, 2, 3, 2] }
}

#[test]
fn minhash_ignores_templates_and_correlations_never_revoke() {
    let allowlist = BTreeSet::from(["<project-template>".to_string(), "<generated-header>".to_string()]);
    let template_a = diff("a", "device-a", &["<project-template>", "<generated-header>"]);
    let template_b = diff("b", "device-b", &["<project-template>"]);
    let empty_signal = collusion_signal(&template_a, &template_b, &allowlist);
    assert_eq!(empty_signal.minhash_similarity, 0.0);
    let left = diff("a", "shared-device", &["<project-template>", "alpha", "beta", "gamma"]);
    let right = diff("b", "shared-device", &["<generated-header>", "alpha", "beta", "gamma"]);
    let signal = collusion_signal(&left, &right, &allowlist);
    assert_eq!(signal.minhash_similarity, 1.0);
    assert!(signal.device_key_reuse);
    assert_eq!(signal.cadence_correlation_milli, 1000);
    assert_eq!(correlation_selection_milli(&signal), 1000);
    assert!(joint_audit_request(&left, &right, &allowlist, true, false).is_err());
    let joint = joint_audit_request(&left, &right, &allowlist, true, true).unwrap();
    assert!(joint.correlation_only);
    let trust = TrustState::new("a");
    assert!(!correlation_can_revoke(&TrustPolicy::default()));
    assert_eq!(trust.level, TrustLevel::L1);
}
