// SPDX-License-Identifier: AGPL-3.0-only
use ply::audit::{open_stored_segment, verify_opening, SegmentCommitment, ServerOpening, StoredSegment};
use ply::credit::{credit_windows, replay_json};
use ply::evidence::*;
use ply::integration;
use ply::model::{CreditConfig, VerificationContext, Window};
use ply::server::PlyService;
use ply::store::Store;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::fs;
use std::path::Path;

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct VerificationArtifact {
    batch: ply::model::Batch,
    receipt: ply::model::ServerReceipt,
    checkpoint: TransparencyCheckpoint,
    inclusion: MerkleProof,
    consistency: Option<ConsistencyProof>,
}

fn read_json<T: DeserializeOwned>(path: &str) -> Result<T, String> {
    let bytes = fs::read(path).map_err(|error| format!("{path}: {error}"))?;
    serde_json::from_slice(&bytes).map_err(|error| format!("{path}: {error}"))
}

fn write_json<T: Serialize>(path: &str, value: &T) -> Result<(), String> {
    if let Some(parent) = Path::new(path).parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let bytes = serde_json::to_vec_pretty(value).map_err(|error| error.to_string())?;
    fs::write(path, bytes).map_err(|error| format!("{path}: {error}"))
}

fn require_args<'a>(args: &'a [String], count: usize, usage: &str) -> Result<&'a [String], String> {
    if args.len() != count {
        return Err(usage.into());
    }
    Ok(args)
}

fn run() -> Result<(), String> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let Some(command) = args.first().map(String::as_str) else {
        return Err("usage: ply keygen|sign-batch|explain-upload|verify|replay|checkpoint|audit-open|audit-verify|serve".into());
    };
    match command {
        "keygen" => {
            require_args(&args, 3, "ply keygen KEY_ID OUTPUT.json")?;
            let secret = DeviceSecret::generate(&args[1]);
            write_json(&args[2], &secret)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&args[2], fs::Permissions::from_mode(0o600)).map_err(|error| error.to_string())?;
            }
            println!("wrote device key {} with public key {}", secret.key_id, secret.public_key_hex);
        }
        "sign-batch" => {
            require_args(&args, 4, "ply sign-batch UNSIGNED_BATCH.json DEVICE_SECRET.json OUTPUT.json")?;
            let batch: ply::model::Batch = read_json(&args[1])?;
            let device: DeviceSecret = read_json(&args[2])?;
            let signed = sign_batch(batch, &device).map_err(|error| error.to_string())?;
            write_json(&args[3], &signed)?;
            println!("signed batch {} with root {}", signed.sequence, signed.payload_root);
        }
        "explain-upload" => {
            require_args(&args, 2, "ply explain-upload BATCH.json")?;
            let batch: ply::model::Batch = read_json(&args[1])?;
            let explanation = explain_upload(&batch).map_err(|error| error.to_string())?;
            println!("{}", serde_json::to_string_pretty(&explanation).map_err(|error| error.to_string())?);
        }
        "verify" => {
            require_args(&args, 5, "ply verify ARTIFACT.json DEVICE_PUBLIC_KEY SERVER_PUBLIC_KEY WITNESS_PUBLIC_KEY")?;
            let artifact: VerificationArtifact = read_json(&args[1])?;
            verify_batch(&artifact.batch, &args[2]).map_err(|error| error.to_string())?;
            verify_receipt(&artifact.receipt, &args[3]).map_err(|error| error.to_string())?;
            if artifact.receipt.account_id != artifact.batch.account_id
                || artifact.receipt.device_id != artifact.batch.device_id
                || artifact.receipt.sequence != artifact.batch.sequence
                || artifact.receipt.batch_root != artifact.batch.payload_root
                || artifact.receipt.server_key_id != artifact.checkpoint.server_key_id
            {
                return Err("receipt does not bind the submitted batch".into());
            }
            let server = DevicePublic { key_id: artifact.checkpoint.server_key_id.clone(), public_key_hex: args[3].clone() };
            let witness = DevicePublic { key_id: artifact.checkpoint.witness_key_id.clone(), public_key_hex: args[4].clone() };
            verify_checkpoint(&artifact.checkpoint, &server, &witness).map_err(|error| error.to_string())?;
            if artifact.inclusion.root != artifact.checkpoint.root || !verify_merkle_proof(artifact.batch.payload_root.as_bytes(), &artifact.inclusion) {
                return Err("batch is not included in the trusted checkpoint".into());
            }
            if let Some(consistency) = &artifact.consistency {
                verify_consistency(consistency).map_err(|error| error.to_string())?;
                if consistency.new_root != artifact.checkpoint.root || consistency.new_size != artifact.checkpoint.tree_size {
                    return Err("consistency proof does not match the trusted checkpoint".into());
                }
            }
            println!("verified batch, receipt, checkpoint and inclusion at tree size {}", artifact.checkpoint.tree_size);
        }
        "replay" => {
            if args.len() != 4 && args.len() != 5 {
                return Err("ply replay WINDOWS.json CONTEXT.json CONFIG.json [EXPECTED.json]".into());
            }
            let windows: Vec<Window> = read_json(&args[1])?;
            let context: VerificationContext = read_json(&args[2])?;
            let config: CreditConfig = read_json(&args[3])?;
            let output = credit_windows(&windows, &context, &config).map_err(|error| error.to_string())?;
            let bytes = serde_json::to_vec(&output).map_err(|error| error.to_string())?;
            let replayed = replay_json(&serde_json::to_vec(&windows).map_err(|error| error.to_string())?, &context, &config).map_err(|error| error.to_string())?;
            if bytes != replayed {
                return Err("replay changed between identical calls".into());
            }
            if args.len() == 5 {
                let expected = fs::read(&args[4]).map_err(|error| error.to_string())?;
                if expected != bytes {
                    return Err("replay differs from expected output".into());
                }
            }
            print!("{}", String::from_utf8(bytes).map_err(|error| error.to_string())?);
        }
        "checkpoint" => {
            require_args(&args, 6, "ply checkpoint ROOTS.json DAY SERVER_SECRET.json WITNESS_SECRET.json OUTPUT.json")?;
            let roots: Vec<String> = read_json(&args[1])?;
            let mut log = TransparencyLog::default();
            for root in roots {
                log.append(&root).map_err(|error| error.to_string())?;
            }
            let server: DeviceSecret = read_json(&args[3])?;
            let witness: DeviceSecret = read_json(&args[4])?;
            let checkpoint = log.checkpoint(&args[2], &server, &witness).map_err(|error| error.to_string())?;
            write_json(&args[5], &checkpoint)?;
            println!("wrote checkpoint for {} at tree size {}", args[2], checkpoint.tree_size);
        }
        "audit-open" => {
            require_args(&args, 6, "ply audit-open STORED.json REQUEST.json KEY_HEX OUTPUT.json NOW")?;
            let stored: StoredSegment = read_json(&args[1])?;
            let request: ServerOpening = read_json(&args[2])?;
            let key = hex::decode(&args[3]).map_err(|_| "audit key must be hex".to_string())?;
            let key: [u8; 32] = key.try_into().map_err(|_| "audit key must contain 32 bytes".to_string())?;
            let now = args[5].parse::<i64>().map_err(|_| "NOW must be integer seconds".to_string())?;
            let opening = open_stored_segment(&stored, &key, request, now).map_err(|error| error.to_string())?;
            write_json(&args[4], &opening.opening)?;
            println!("opened {}", opening.segment_id);
        }
        "audit-verify" => {
            require_args(&args, 3, "ply audit-verify COMMITMENT.json OPENING.json")?;
            let commitment: SegmentCommitment = read_json(&args[1])?;
            let opening: ply::audit::AuditOpening = read_json(&args[2])?;
            let summary = verify_opening(&commitment, &opening).map_err(|error| error.to_string())?;
            println!("{}", serde_json::to_string_pretty(&summary).map_err(|error| error.to_string())?);
        }
        "serve" => {
            require_args(&args, 6, "ply serve DATABASE_URL BOOTSTRAP_TOKEN UI_ORIGIN ADDRESS SERVER_SECRET.json")?;
            let chain = ReceiptChain::new(read_json(&args[5])?);
            integration::install_receipt_chain(chain)?;
            let mut store = Store::connect(&args[1]).map_err(|error| error.to_string())?;
            store.migrate().map_err(|error| error.to_string())?;
            let service = PlyService {
                store,
                issue_batch: integration::issue_batch,
                select_audit: integration::select_audit,
                verify_opening: integration::verify_opening,
                bootstrap_token: args[2].clone(),
                admin_token: std::env::var("PLY_ADMIN_TOKEN").unwrap_or_default(),
                ui_origin: args[3].clone(),
                clock: PlyService::system_time,
            };
            service.serve(&args[4])?;
        }
        _ => return Err(format!("unknown command: {command}")),
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(2);
    }
}
