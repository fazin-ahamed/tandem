// SPDX-License-Identifier: AGPL-3.0-only
use crate::audit::*;
use crate::evidence::ReceiptChain;
use crate::model::{segment_key, Batch, Origin, ServerReceipt, SplitMix64, Window};
use crate::server::AuditCreation;
use crate::store::{AuditRecord, Device, Store};
use rand::{rngs::OsRng, RngCore};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

static SERVER_CHAIN: OnceLock<ReceiptChain> = OnceLock::new();

pub fn install_receipt_chain(chain: ReceiptChain) -> Result<(), String> {
    SERVER_CHAIN.set(chain).map_err(|_| "receipt chain is already installed".to_string())
}

pub fn issue_batch(batch: &Batch, device: &Device, now: i64) -> Result<ServerReceipt, String> {
    SERVER_CHAIN.get().ok_or_else(|| "receipt chain is not installed".to_string())?.issue_from_device(batch, device, now)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CommittedRequest {
    request: ServerOpening,
    commitment: SegmentCommitment,
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64
}

pub fn select_audit(store: &mut Store, account_id: Uuid, creation: &AuditCreation) -> Result<Value, String> {
    let batches = store.batches_for_account(account_id).map_err(|error| error.to_string())?;
    let mut by_segment: BTreeMap<String, (SegmentCommitment, f64, bool)> = BTreeMap::new();
    let mut conflicts = Vec::new();
    for batch in batches {
        let mut grouped: BTreeMap<String, Vec<Window>> = BTreeMap::new();
        for window in batch.windows {
            grouped.entry(segment_key(window.start)).or_default().push(window);
        }
        for (segment, windows) in grouped {
            let commitment = commitment_for_windows(&batch.account_id, &windows).map_err(|error| error.to_string())?;
            if batch.segment_roots.get(&segment) != Some(&commitment.merkle_root) {
                conflicts.push(segment.clone());
                continue;
            }
            if let Some(_) = by_segment.get(&segment) {
                conflicts.push(segment);
                continue;
            }
            let unknown = windows.iter().filter(|window| window.origin != Origin::Human).count();
            let uncertainty = unknown as f64 / windows.len().max(1) as f64;
            let crux = windows.iter().any(|window| window.count(crate::model::Metric::FailEditRunCycles) > 0 || window.count(crate::model::Metric::ErrorMutations) > 0)
                || uncertainty >= 0.9;
            by_segment.insert(segment, (commitment, uncertainty, crux));
        }
    }
    conflicts.sort();
    conflicts.dedup();
    let candidates = by_segment.iter().map(|(segment, (_, uncertainty, crux))| SegmentCandidate {
        segment_id: segment.clone(),
        claimed_crux: *crux || creation.uncertain_segments.contains(segment),
        uncertainty_milli: (*uncertainty * 1000.0) as u16,
        correlation_milli: 0,
    }).collect::<Vec<_>>();
    if candidates.is_empty() {
        return Err("no committed segments are available for this account".into());
    }
    let mut rng = SplitMix64(OsRng.next_u64());
    let selection = select_segments(&candidates, 3.min(candidates.len()), &mut rng).map_err(|error| error.to_string())?;
    let mut requests = Vec::new();
    for segment in &selection.all_segment_ids {
        let (commitment, _, _) = by_segment.get(segment).ok_or_else(|| "selected commitment is missing".to_string())?;
        let leaf_count = commitment.metadata.leaf_count;
        let mut ids = commitment.metadata.leaf_ids.clone();
        let draw = rng.index(leaf_count).ok_or_else(|| "cannot draw from an empty segment".to_string())?;
        ids.swap(0, draw);
        let requested = ids.into_iter().take(2.min(leaf_count)).collect::<Vec<_>>();
        let request = request_opening(commitment, &requested, now() + 86400).map_err(|error| error.to_string())?;
        requests.push(CommittedRequest { request, commitment: commitment.clone() });
    }
    Ok(json!({
        "schema_version": 1,
        "synthetic": true,
        "claimed_hours": creation.claimed_hours,
        "selection": selection,
        "requests": requests,
        "conflicts": conflicts,
    }))
}

pub fn verify_opening(audit: &AuditRecord, value: &Value) -> Result<Vec<(String, String)>, String> {
    let mut requests: Vec<CommittedRequest> = serde_json::from_value(audit.selection.get("requests").cloned().unwrap_or_else(|| json!([])))
        .map_err(|error| error.to_string())?;
    let declined = value.get("declined").and_then(Value::as_bool).unwrap_or(false);
    let segment_id = value.get("segment_id").and_then(Value::as_str).ok_or_else(|| "opening segment_id is required".to_string())?;
    let index = requests.iter().position(|item| item.request.segment_id == segment_id).ok_or_else(|| "segment is not part of this audit".to_string())?;
    if declined {
        let request = decline_opening(requests[index].request.clone(), now()).map_err(|error| error.to_string())?;
        return Ok(vec![(segment_id.to_string(), format!("{:?}", request.state).to_lowercase())]);
    }
    let opening: AuditOpening = serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    let opened_leaf_ids = opening.leaves.iter().map(crate::model::leaf_id).collect();
    requests[index].request.opened_leaf_ids = opened_leaf_ids;
    requests[index].request.opening = Some(opening);
    requests[index].request.state = OpeningState::Opened;
    match verify_server_opening(&requests[index].commitment, &requests[index].request) {
        Ok(_) => Ok(vec![(segment_id.to_string(), "verified".to_string())]),
        Err(error) => Ok(vec![(segment_id.to_string(), format!("mismatch: {error}"))]),
    }
}
