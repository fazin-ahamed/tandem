// SPDX-License-Identifier: AGPL-3.0-only
mod support;

use ply::audit::{request_opening, LocalAuditStore};
use ply::evidence::*;
use ply::model::{CreditConfig, VerificationContext};
use serde::Serialize;
use serde_json::{json, Value};
use std::fs;
use std::process::Command;
use support::{human_window, unsigned_batch};

fn binary() -> Command { Command::new(env!("CARGO_BIN_EXE_ply")) }
fn write<T: Serialize>(path: &std::path::Path, value: &T) { fs::write(path, serde_json::to_vec_pretty(value).unwrap()).unwrap(); }
fn run(args: &[&str]) -> std::process::Output { binary().args(args).output().expect("CLI runs") }

#[test]
fn verify_rejects_tampering_and_replay_is_stable_across_processes() {
    let directory = tempfile::tempdir().unwrap();
    let device = DeviceSecret::generate("device");
    let server = DeviceSecret::generate("server");
    let witness = DeviceSecret::generate("witness");
    let batch = sign_batch(unsigned_batch(&device.key_id, 1, 0, 60), &device).unwrap();
    let chain = ReceiptChain::new(server.clone());
    let receipt = chain.issue_with_nonce(&batch, &device.public_key_hex, &ChainState::default(), 1000, [4; 32]).unwrap();
    let mut log = TransparencyLog::default();
    log.append(&batch.payload_root).unwrap();
    let checkpoint = log.checkpoint("2026-11-26", &server, &witness).unwrap();
    let inclusion = merkle_proof(&[batch.payload_root.as_bytes().to_vec()], 0).unwrap();
    let old_log = TransparencyLog::default();
    let consistency = log.consistency_proof(&old_log).unwrap();
    let artifact = json!({
        "batch": batch,
        "receipt": receipt,
        "checkpoint": checkpoint,
        "inclusion": inclusion,
        "consistency": consistency,
    });
    let artifact_path = directory.path().join("artifact.json");
    write(&artifact_path, &artifact);
    let output = run(&[
        "verify", artifact_path.to_str().unwrap(), &device.public_key_hex, &server.public_key_hex, &witness.public_key_hex,
    ]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(String::from_utf8_lossy(&output.stdout).contains("verified batch"));

    let mut tampered: Value = serde_json::from_str(&fs::read_to_string(&artifact_path).unwrap()).unwrap();
    tampered["receipt"]["server_time"] = json!(1001);
    write(&artifact_path, &tampered);
    assert!(!run(&["verify", artifact_path.to_str().unwrap(), &device.public_key_hex, &server.public_key_hex, &witness.public_key_hex]).status.success());

    let windows = vec![human_window(0)];
    let mut context = VerificationContext::new(1000);
    context.next_sync_time = Some(1000);
    context.checkpoint_root = "ab".repeat(32);
    context.subject_key_id = "device-key".into();
    context.valid_device_keys.insert("device-key".into());
    for family in windows[0].families.clone() {
        context.collectors.push(ply::model::CollectorAttestation {
            family,
            collector_id: family.code().into(),
            root: "cd".repeat(32),
            coverage_start: 0,
            coverage_end: 1000,
            server_verified: true,
        });
    }
    for flag in [ply::model::Flag::EditorForeground, ply::model::Flag::WorkForeground, ply::model::Flag::SameTaskCluster, ply::model::Flag::TimestampsMonotonic, ply::model::Flag::ClockSkewBound, ply::model::Flag::PointerCoupled] {
        context.trusted_flags.insert(flag, true);
    }
    let windows_path = directory.path().join("windows.json");
    let context_path = directory.path().join("context.json");
    let config_path = directory.path().join("config.json");
    write(&windows_path, &windows);
    write(&context_path, &context);
    write(&config_path, &CreditConfig::default());
    let first = run(&["replay", windows_path.to_str().unwrap(), context_path.to_str().unwrap(), config_path.to_str().unwrap()]);
    assert!(first.status.success(), "{}", String::from_utf8_lossy(&first.stderr));
    let expected_path = directory.path().join("expected.json");
    fs::write(&expected_path, &first.stdout).unwrap();
    let second = run(&["replay", windows_path.to_str().unwrap(), context_path.to_str().unwrap(), config_path.to_str().unwrap(), expected_path.to_str().unwrap()]);
    assert!(second.status.success(), "{}", String::from_utf8_lossy(&second.stderr));
    assert_eq!(first.stdout, second.stdout);
}

#[test]
fn checkpoint_and_audit_commands_operate_on_real_artifacts() {
    let directory = tempfile::tempdir().unwrap();
    let server = DeviceSecret::generate("server");
    let witness = DeviceSecret::generate("witness");
    let roots_path = directory.path().join("roots.json");
    let server_path = directory.path().join("server.json");
    let witness_path = directory.path().join("witness.json");
    let checkpoint_path = directory.path().join("checkpoint.json");
    write(&roots_path, &vec!["01".repeat(32), "02".repeat(32)]);
    write(&server_path, &server);
    write(&witness_path, &witness);
    let output = run(&["checkpoint", roots_path.to_str().unwrap(), "2026-11-26", server_path.to_str().unwrap(), witness_path.to_str().unwrap(), checkpoint_path.to_str().unwrap()]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let checkpoint: TransparencyCheckpoint = serde_json::from_slice(&fs::read(&checkpoint_path).unwrap()).unwrap();
    verify_checkpoint(&checkpoint, &server.public(), &witness.public()).unwrap();

    let store = LocalAuditStore::new(directory.path());
    let local = ply::audit::create_segment("synthetic-account", &[human_window(0), human_window(60)], &[7; 32], &mut rand::rngs::OsRng).unwrap();
    let stored_path = store.save_segment(&local, 0).unwrap();
    let request = request_opening(&local.commitment, &local.commitment.metadata.leaf_ids[..1], 100).unwrap();
    let request_path = directory.path().join("request.json");
    let opening_path = directory.path().join("opening.json");
    let commitment_path = directory.path().join("commitment.json");
    write(&request_path, &request);
    write(&commitment_path, &local.commitment);
    let key = "07".repeat(32);
    let output = run(&["audit-open", stored_path.to_str().unwrap(), request_path.to_str().unwrap(), &key, opening_path.to_str().unwrap(), "99"]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let output = run(&["audit-verify", commitment_path.to_str().unwrap(), opening_path.to_str().unwrap()]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
}

#[test]
fn explain_upload_prints_payload_without_secret_material() {
    let directory = tempfile::tempdir().unwrap();
    let device = DeviceSecret::generate("device");
    let batch = sign_batch(unsigned_batch(&device.key_id, 1, 0, 60), &device).unwrap();
    let batch_path = directory.path().join("batch.json");
    write(&batch_path, &batch);
    let output = run(&["explain-upload", batch_path.to_str().unwrap()]);
    assert!(output.status.success());
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("payload_root"));
    assert!(!text.contains(&device.secret_key_hex));
}
