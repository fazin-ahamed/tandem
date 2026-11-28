// SPDX-License-Identifier: AGPL-3.0-only
mod support;

use ply::evidence::*;
use ply::model::{Metric, Origin, BATCH_DOMAIN, SIGNATURE_ALGORITHM};
use support::{human_window, unsigned_batch};

fn keys() -> (DeviceSecret, DeviceSecret) {
    (DeviceSecret::generate("server"), DeviceSecret::generate("witness"))
}

fn signed_device_batch() -> (DeviceSecret, ply::model::Batch) {
    let device = DeviceSecret::generate("device-key");
    let batch = unsigned_batch(&device.key_id, 1, 0, 60);
    let batch = sign_batch(batch, &device).expect("batch signs");
    (device, batch)
}

#[test]
fn signed_batch_receipt_round_trip_and_tamper_detection() {
    let (server, _witness) = keys();
    let (device, batch) = signed_device_batch();
    verify_batch(&batch, &device.public_key_hex).expect("signature verifies");
    let chain = ReceiptChain::new(server.clone());
    let receipt = chain.issue_with_nonce(&batch, &device.public_key_hex, &ChainState::default(), 1000, [7; 32]).expect("receipt issues");
    verify_receipt(&receipt, &server.public_key_hex).expect("receipt verifies");
    assert_eq!(receipt.account_id, "account-a");
    assert_eq!(receipt.device_id, "device-a");
    assert_eq!(receipt.sequence, 1);
    assert_eq!(receipt.previous_receipt_hash, None);

    let mut changed = batch.clone();
    changed.windows[0].counts.insert(Metric::TypedChars, 11);
    assert!(verify_batch(&changed, &device.public_key_hex).is_err());
    let mut changed_receipt = receipt.clone();
    changed_receipt.server_time += 1;
    assert!(verify_receipt(&changed_receipt, &server.public_key_hex).is_err());
}

#[test]
fn subsequent_receipt_requires_exact_sequence_hash_and_nonce() {
    let (server, _witness) = keys();
    let (device, first) = signed_device_batch();
    let chain = ReceiptChain::new(server.clone());
    let first_receipt = chain.issue_with_nonce(&first, &device.public_key_hex, &ChainState::default(), 1000, [8; 32]).unwrap();
    let state = ChainState {
        counter: first_receipt.counter,
        last_receipt_hash: Some(first_receipt.receipt_hash.clone()),
        last_nonce: Some(first_receipt.nonce.clone()),
        last_server_time: Some(first_receipt.server_time),
    };
    assert!(chain.issue_with_nonce(&first, &device.public_key_hex, &state, 1001, [9; 32]).is_err());
    let mut second = unsigned_batch(&device.key_id, 2, 1000, 1060);
    second.previous_receipt_hash = Some(first_receipt.receipt_hash.clone());
    second.previous_server_nonce = Some(first_receipt.nonce.clone());
    let second = sign_batch(second, &device).unwrap();
    let second_receipt = chain.issue_with_nonce(&second, &device.public_key_hex, &state, 1100, [9; 32]).expect("valid subsequent receipt");
    assert_eq!(second_receipt.previous_receipt_hash, Some(first_receipt.receipt_hash.clone()));
    verify_receipt(&second_receipt, &server.public_key_hex).unwrap();

    let mut wrong_nonce = state.clone();
    wrong_nonce.last_nonce = Some("00".repeat(32));
    assert!(matches!(chain.issue_with_nonce(&second, &device.public_key_hex, &wrong_nonce, 1101, [10; 32]), Err(EvidenceError::PreviousNonce)));
    let mut wrong_hash = state.clone();
    wrong_hash.last_receipt_hash = Some("00".repeat(32));
    assert!(matches!(chain.issue_with_nonce(&second, &device.public_key_hex, &wrong_hash, 1101, [10; 32]), Err(EvidenceError::PreviousHash)));
}

#[test]
fn offline_and_density_limits_fail_without_erasing_input() {
    let (server, _witness) = keys();
    let (device, batch) = signed_device_batch();
    let mut chain = ReceiptChain::new(server);
    assert!(matches!(chain.issue_with_nonce(&batch, &device.public_key_hex, &ChainState::default(), 15 * 86400, [1; 32]), Err(EvidenceError::OfflineLimit)));
    chain.max_claimed_per_hour_seconds = 1;
    assert!(matches!(chain.issue_with_nonce(&batch, &device.public_key_hex, &ChainState::default(), 1000, [1; 32]), Err(EvidenceError::ClaimDensity)));
    assert_eq!(batch.windows.len(), 1);
    assert_eq!(batch.windows[0].duration(), 60);
}

#[test]
fn merkle_inclusion_and_consistency_detect_history_changes() {
    let leaves = (0..5).map(|index| format!("leaf-{index}").into_bytes()).collect::<Vec<_>>();
    for (index, leaf) in leaves.iter().enumerate() {
        let proof = merkle_proof(&leaves, index).unwrap();
        assert!(verify_merkle_proof(leaf, &proof));
        let mut changed = leaf.clone();
        changed.push(0);
        assert!(!verify_merkle_proof(&changed, &proof));
    }
    let (server, witness) = keys();
    let mut old_log = TransparencyLog::default();
    old_log.append(&"01".repeat(32)).unwrap();
    old_log.append(&"02".repeat(32)).unwrap();
    let mut new_log = old_log.clone();
    new_log.append(&"03".repeat(32)).unwrap();
    let consistency = new_log.consistency_proof(&old_log).unwrap();
    verify_consistency(&consistency).unwrap();
    let checkpoint = new_log.checkpoint("2026-11-26", &server, &witness).unwrap();
    let duplicate = DeviceSecret { key_id: "different-id".into(), ..server.clone() };
    assert!(new_log.checkpoint("2026-11-26", &server, &duplicate).is_err());
    verify_checkpoint(&checkpoint, &server.public(), &witness.public()).unwrap();
    let mut wrong_checkpoint = checkpoint.clone();
    wrong_checkpoint.root = "00".repeat(32);
    assert!(verify_checkpoint(&wrong_checkpoint, &server.public(), &witness.public()).is_err());
    let mut wrong_witness = checkpoint.clone();
    wrong_witness.witness_signature = checkpoint.server_signature;
    assert!(verify_checkpoint(&wrong_witness, &server.public(), &witness.public()).is_err());
}

#[test]
fn commit_assessment_distinguishes_receipts_rewrite_and_badges() {
    let mut window = human_window(0);
    window.origin = Origin::Human;
    window.commit = Some(ply::model::CommitClaim {
        hash: "ab".repeat(20),
        author_time: 100,
        committer_time: 100,
        first_server_receipt: Some(200),
        reflog_rewrite: true,
        signed: true,
    });
    let claim = window.commit.unwrap();
    let assessment = assess_commit(&claim, Some(200), 60, true);
    assert!(!assessment.fresh_receipt);
    assert!(assessment.backdated);
    assert!(assessment.rewritten);
    assert!(assessment.signature_badge);
    let fresh = assess_commit(&claim, Some(130), 60, true);
    assert!(fresh.fresh_receipt);
}

#[test]
fn privacy_explanation_has_no_device_secret_or_unbounded_fields() {
    let (_device, batch) = signed_device_batch();
    let explanation = explain_upload(&batch).unwrap();
    let text = explanation.to_string();
    assert!(!text.contains("secret_key_hex"));
    assert!(text.contains("C0"));
    assert!(text.contains("C1"));
    assert!(text.contains("C2"));
    assert!(text.contains("typed text"));
}

#[test]
fn domain_separation_is_stable() {
    assert_eq!(support::domain_marker(), BATCH_DOMAIN);
    assert_eq!(SIGNATURE_ALGORITHM, "ed25519");
}
