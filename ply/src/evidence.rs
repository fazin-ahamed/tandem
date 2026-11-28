// SPDX-License-Identifier: AGPL-3.0-only
use crate::model::{canonical_leaf, leaf_id, segment_key, Batch, CommitClaim, ServerReceipt, BATCH_DOMAIN, CHECKPOINT_DOMAIN, NODE_DOMAIN, RECEIPT_DOMAIN, SIGNATURE_ALGORITHM};
use crate::store::Device;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand::{rngs::OsRng, RngCore};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EvidenceError {
    InvalidBatch(String),
    InvalidSignature,
    InvalidPayloadRoot,
    Sequence { expected: u64, actual: u64 },
    PreviousHash,
    PreviousNonce,
    KeyMismatch,
    Clock(String),
    OfflineLimit,
    ClaimDensity,
    Proof(String),
    Checkpoint(String),
    Json(String),
}

impl fmt::Display for EvidenceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{self:?}")
    }
}
impl std::error::Error for EvidenceError {}
impl From<crate::model::ModelError> for EvidenceError {
    fn from(error: crate::model::ModelError) -> Self { Self::InvalidBatch(error.to_string()) }
}
impl From<serde_json::Error> for EvidenceError {
    fn from(error: serde_json::Error) -> Self { Self::Json(error.to_string()) }
}

fn hash(bytes: &[u8]) -> String { hex::encode(Sha256::digest(bytes)) }
fn random_nonce() -> [u8; 32] { let mut nonce = [0_u8; 32]; OsRng.fill_bytes(&mut nonce); nonce }

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceSecret {
    pub key_id: String,
    pub public_key_hex: String,
    pub secret_key_hex: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DevicePublic {
    pub key_id: String,
    pub public_key_hex: String,
}

impl DeviceSecret {
    pub fn generate(key_id: impl Into<String>) -> Self {
        let key = SigningKey::generate(&mut OsRng);
        Self {
            key_id: key_id.into(),
            public_key_hex: hex::encode(key.verifying_key().to_bytes()),
            secret_key_hex: hex::encode(key.to_bytes()),
        }
    }

    pub fn public(&self) -> DevicePublic {
        DevicePublic { key_id: self.key_id.clone(), public_key_hex: self.public_key_hex.clone() }
    }

    fn signing_key(&self) -> Result<SigningKey, EvidenceError> {
        let bytes = hex::decode(&self.secret_key_hex).map_err(|_| EvidenceError::InvalidSignature)?;
        let bytes: [u8; 32] = bytes.try_into().map_err(|_| EvidenceError::InvalidSignature)?;
        Ok(SigningKey::from_bytes(&bytes))
    }

}

fn verifying_key(public_key_hex: &str) -> Result<VerifyingKey, EvidenceError> {
    let bytes = hex::decode(public_key_hex).map_err(|_| EvidenceError::InvalidSignature)?;
    let bytes: [u8; 32] = bytes.try_into().map_err(|_| EvidenceError::InvalidSignature)?;
    VerifyingKey::from_bytes(&bytes).map_err(|_| EvidenceError::InvalidSignature)
}

fn verify_signature(public_key_hex: &str, bytes: &[u8], signature_hex: &str) -> Result<(), EvidenceError> {
    let signature_bytes = hex::decode(signature_hex).map_err(|_| EvidenceError::InvalidSignature)?;
    let signature = Signature::from_slice(&signature_bytes).map_err(|_| EvidenceError::InvalidSignature)?;
    verifying_key(public_key_hex)?.verify(bytes, &signature).map_err(|_| EvidenceError::InvalidSignature)
}

fn domain_json<T: Serialize>(domain: &str, value: &T) -> Result<Vec<u8>, EvidenceError> {
    let mut bytes = domain.as_bytes().to_vec();
    bytes.extend(serde_json::to_vec(value)?);
    Ok(bytes)
}

pub fn segment_roots_for(batch: &Batch) -> Result<BTreeMap<String, String>, EvidenceError> {
    let mut grouped: BTreeMap<String, Vec<crate::model::Window>> = BTreeMap::new();
    for window in &batch.windows {
        grouped.entry(segment_key(window.start)).or_default().push(window.clone());
    }
    let mut roots = BTreeMap::new();
    for (segment, mut windows) in grouped {
        windows.sort_by(|a, b| leaf_id(a).cmp(&leaf_id(b)));
        let leaves = windows.iter().map(|window| canonical_leaf(window).map_err(EvidenceError::from)).collect::<Result<Vec<_>, _>>()?;
        roots.insert(segment, merkle_root(&leaves));
    }
    Ok(roots)
}

pub fn payload_root(batch: &Batch) -> Result<String, EvidenceError> {
    let mut subject = batch.clone();
    subject.signature.clear();
    subject.payload_root = "00".repeat(32);
    Ok(hash(&domain_json(BATCH_DOMAIN, &subject)?))
}

pub fn sign_batch(mut batch: Batch, device: &DeviceSecret) -> Result<Batch, EvidenceError> {
    if batch.key_id != device.key_id {
        return Err(EvidenceError::KeyMismatch);
    }
    batch.signature.clear();
    batch.signature_algorithm = SIGNATURE_ALGORITHM.to_string();
    batch.payload_root = "00".repeat(32);
    batch.segment_roots = segment_roots_for(&batch)?;
    batch.payload_root = payload_root(&batch)?;
    batch.validate()?;
    let signature = device.signing_key()?.sign(&domain_json(BATCH_DOMAIN, &batch.unsigned())?);
    batch.signature = hex::encode(signature.to_bytes());
    Ok(batch)
}

pub fn verify_batch(batch: &Batch, public_key_hex: &str) -> Result<(), EvidenceError> {
    batch.validate()?;
    if payload_root(batch)? != batch.payload_root || segment_roots_for(batch)? != batch.segment_roots {
        return Err(EvidenceError::InvalidPayloadRoot);
    }
    verify_signature(public_key_hex, &domain_json(BATCH_DOMAIN, &batch.unsigned())?, &batch.signature)
}

pub fn merkle_root(leaves: &[Vec<u8>]) -> String {
    if leaves.is_empty() {
        return hash(NODE_DOMAIN.as_bytes());
    }
    let mut level: Vec<[u8; 32]> = leaves.iter().map(|leaf| Sha256::digest(leaf).into()).collect();
    while level.len() > 1 {
        let mut next = Vec::with_capacity(level.len().div_ceil(2));
        for pair in level.chunks(2) {
            let right = pair.get(1).unwrap_or(&pair[0]);
            let mut bytes = NODE_DOMAIN.as_bytes().to_vec();
            bytes.extend(pair[0]);
            bytes.extend(*right);
            next.push(Sha256::digest(&bytes).into());
        }
        level = next;
    }
    hex::encode(level[0])
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MerkleProof {
    pub leaf_index: usize,
    pub leaf_hash: String,
    pub siblings: Vec<String>,
    pub root: String,
}

pub fn merkle_proof(leaves: &[Vec<u8>], index: usize) -> Result<MerkleProof, EvidenceError> {
    if index >= leaves.len() {
        return Err(EvidenceError::Proof("leaf index is outside the tree".into()));
    }
    let leaf_hash = hex::encode(Sha256::digest(&leaves[index]));
    let mut level: Vec<[u8; 32]> = leaves.iter().map(|leaf| Sha256::digest(leaf).into()).collect();
    let mut position = index;
    let mut siblings = Vec::new();
    while level.len() > 1 {
        let sibling = if position % 2 == 0 { position + 1 } else { position - 1 };
        let sibling_hash = level.get(sibling).unwrap_or(&level[position]);
        siblings.push(hex::encode(sibling_hash));
        let mut next = Vec::with_capacity(level.len().div_ceil(2));
        for pair in level.chunks(2) {
            let right = pair.get(1).unwrap_or(&pair[0]);
            let mut bytes = NODE_DOMAIN.as_bytes().to_vec();
            bytes.extend(pair[0]);
            bytes.extend(*right);
            next.push(Sha256::digest(&bytes).into());
        }
        level = next;
        position /= 2;
    }
    Ok(MerkleProof { leaf_index: index, leaf_hash, siblings, root: hex::encode(level[0]) })
}

pub fn verify_merkle_proof(leaf: &[u8], proof: &MerkleProof) -> bool {
    if proof.leaf_hash != hex::encode(Sha256::digest(leaf)) {
        return false;
    }
    let mut current: [u8; 32] = Sha256::digest(leaf).into();
    let mut position = proof.leaf_index;
    for sibling in &proof.siblings {
        let Ok(sibling_bytes) = hex::decode(sibling) else { return false; };
        let Ok(sibling_bytes) = <[u8; 32]>::try_from(sibling_bytes) else { return false; };
        let mut bytes = NODE_DOMAIN.as_bytes().to_vec();
        if position % 2 == 0 {
            bytes.extend(current);
            bytes.extend(sibling_bytes);
        } else {
            bytes.extend(sibling_bytes);
            bytes.extend(current);
        }
        current = Sha256::digest(&bytes).into();
        position /= 2;
    }
    hex::encode(current) == proof.root
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConsistencyProof {
    pub old_size: usize,
    pub new_size: usize,
    pub old_root: String,
    pub new_root: String,
    pub old_entries: Vec<String>,
    pub inclusion: Vec<MerkleProof>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransparencyCheckpoint {
    pub day: String,
    pub root: String,
    pub tree_size: usize,
    pub checkpoint_hash: String,
    pub server_key_id: String,
    pub server_signature: String,
    pub witness_key_id: String,
    pub witness_signature: String,
}

#[derive(Debug, Default, Clone)]
pub struct TransparencyLog {
    entries: Vec<String>,
}

impl TransparencyLog {
    pub fn append(&mut self, batch_root: &str) -> Result<usize, EvidenceError> {
        crate::model::validate_hex(batch_root, 32, "batch_root")?;
        self.entries.push(batch_root.to_lowercase());
        Ok(self.entries.len())
    }

    pub fn root(&self) -> String {
        merkle_root(&self.entries.iter().map(|entry| entry.as_bytes().to_vec()).collect::<Vec<_>>())
    }

    pub fn checkpoint(&self, day: &str, server: &DeviceSecret, witness: &DeviceSecret) -> Result<TransparencyCheckpoint, EvidenceError> {
        if day.len() != 10 || server.key_id == witness.key_id || server.public_key_hex.eq_ignore_ascii_case(&witness.public_key_hex) {
            return Err(EvidenceError::Checkpoint("day and independent witness keys are required".into()));
        }
        let root = self.root();
        let body = CheckpointBody {
            day,
            root: &root,
            tree_size: self.entries.len(),
            server_key_id: &server.key_id,
            witness_key_id: &witness.key_id,
        };
        let checkpoint_hash = hash(&domain_json(CHECKPOINT_DOMAIN, &body)?);
        let server_signature = hex::encode(server.signing_key()?.sign(&domain_json(CHECKPOINT_DOMAIN, &body)?).to_bytes());
        let witness_signature = hex::encode(witness.signing_key()?.sign(&domain_json(CHECKPOINT_DOMAIN, &body)?).to_bytes());
        Ok(TransparencyCheckpoint {
            day: day.into(),
            root: self.root(),
            tree_size: self.entries.len(),
            checkpoint_hash,
            server_key_id: server.key_id.clone(),
            server_signature,
            witness_key_id: witness.key_id.clone(),
            witness_signature,
        })
    }

    pub fn consistency_proof(&self, old_log: &TransparencyLog) -> Result<ConsistencyProof, EvidenceError> {
        if old_log.entries.len() > self.entries.len() || self.entries.get(..old_log.entries.len()) != Some(old_log.entries.as_slice()) {
            return Err(EvidenceError::Proof("log is not an append-only extension".into()));
        }
        let leaves: Vec<Vec<u8>> = self.entries.iter().map(|entry| entry.as_bytes().to_vec()).collect();
        let inclusion = (0..old_log.entries.len()).map(|index| merkle_proof(&leaves, index)).collect::<Result<Vec<_>, _>>()?;
        Ok(ConsistencyProof {
            old_size: old_log.entries.len(),
            new_size: self.entries.len(),
            old_root: old_log.root(),
            new_root: self.root(),
            old_entries: old_log.entries.clone(),
            inclusion,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckpointBody<'a> {
    day: &'a str,
    root: &'a str,
    tree_size: usize,
    server_key_id: &'a str,
    witness_key_id: &'a str,
}

pub fn verify_checkpoint(checkpoint: &TransparencyCheckpoint, server: &DevicePublic, witness: &DevicePublic) -> Result<(), EvidenceError> {
    if checkpoint.server_key_id != server.key_id || checkpoint.witness_key_id != witness.key_id || checkpoint.server_key_id == checkpoint.witness_key_id
        || server.public_key_hex.eq_ignore_ascii_case(&witness.public_key_hex) {
        return Err(EvidenceError::Checkpoint("checkpoint key identity mismatch".into()));
    }
    let body = CheckpointBody {
        day: &checkpoint.day,
        root: &checkpoint.root,
        tree_size: checkpoint.tree_size,
        server_key_id: &checkpoint.server_key_id,
        witness_key_id: &checkpoint.witness_key_id,
    };
    if hash(&domain_json(CHECKPOINT_DOMAIN, &body)?) != checkpoint.checkpoint_hash {
        return Err(EvidenceError::Checkpoint("checkpoint hash mismatch".into()));
    }
    verify_signature(&server.public_key_hex, &domain_json(CHECKPOINT_DOMAIN, &body)?, &checkpoint.server_signature)?;
    verify_signature(&witness.public_key_hex, &domain_json(CHECKPOINT_DOMAIN, &body)?, &checkpoint.witness_signature)?;
    Ok(())
}

pub fn verify_consistency(proof: &ConsistencyProof) -> Result<(), EvidenceError> {
    if proof.old_size != proof.old_entries.len() || proof.new_size < proof.old_size || proof.inclusion.len() != proof.old_size {
        return Err(EvidenceError::Proof("invalid consistency dimensions".into()));
    }
    let old_leaves: Vec<Vec<u8>> = proof.old_entries.iter().map(|entry| entry.as_bytes().to_vec()).collect();
    if merkle_root(&old_leaves) != proof.old_root {
        return Err(EvidenceError::Proof("old root mismatch".into()));
    }
    for (index, entry) in proof.old_entries.iter().enumerate() {
        let leaf_proof = &proof.inclusion[index];
        if leaf_proof.leaf_index != index || leaf_proof.root != proof.new_root || !verify_merkle_proof(entry.as_bytes(), leaf_proof) {
            return Err(EvidenceError::Proof("new log does not include every old entry at the same index".into()));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Default)]
pub struct ChainState {
    pub counter: u64,
    pub last_receipt_hash: Option<String>,
    pub last_nonce: Option<String>,
    pub last_server_time: Option<i64>,
}

impl ChainState {
    pub fn from_device(device: &Device) -> Self {
        Self {
            counter: device.last_counter,
            last_receipt_hash: device.last_receipt_hash.clone(),
            last_nonce: device.last_nonce.clone(),
            last_server_time: device.last_server_time,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ReceiptChain {
    pub server_key: DeviceSecret,
    pub max_offline_seconds: i64,
    pub max_claimed_per_hour_seconds: u64,
}

impl ReceiptChain {
    pub fn new(server_key: DeviceSecret) -> Self {
        Self { server_key, max_offline_seconds: 14 * 86400, max_claimed_per_hour_seconds: 3600 }
    }

    pub fn issue_from_device(&self, batch: &Batch, device: &Device, now: i64) -> Result<ServerReceipt, String> {
        if batch.key_id != device.key_id {
            return Err("batch key is not the active device key".into());
        }
        let state = ChainState::from_device(device);
        self.issue(batch, &device.public_key_hex, &state, now).map_err(|error| error.to_string())
    }

    pub fn issue(&self, batch: &Batch, device_public_key: &str, state: &ChainState, now: i64) -> Result<ServerReceipt, EvidenceError> {
        self.issue_with_nonce(batch, device_public_key, state, now, random_nonce())
    }

    pub fn issue_with_nonce(&self, batch: &Batch, device_public_key: &str, state: &ChainState, now: i64, nonce: [u8; 32]) -> Result<ServerReceipt, EvidenceError> {
        verify_batch(batch, device_public_key)?;
        let expected = state.counter.checked_add(1).ok_or_else(|| EvidenceError::Sequence { expected: u64::MAX, actual: batch.sequence })?;
        if batch.sequence != expected {
            return Err(EvidenceError::Sequence { expected, actual: batch.sequence });
        }
        if batch.previous_receipt_hash != state.last_receipt_hash {
            return Err(EvidenceError::PreviousHash);
        }
        if batch.previous_server_nonce != state.last_nonce {
            return Err(EvidenceError::PreviousNonce);
        }
        let bracket_start = state.last_server_time.unwrap_or(batch.client_start);
        let elapsed = now.checked_sub(bracket_start).ok_or_else(|| EvidenceError::Clock("server receipt time moved backward".into()))?;
        if elapsed < 0 || elapsed > self.max_offline_seconds {
            return Err(EvidenceError::OfflineLimit);
        }
        if batch.client_start < bracket_start - 300 || batch.client_end > now + 300 {
            return Err(EvidenceError::Clock("client interval is outside the receipt bracket".into()));
        }
        let claimed = batch.windows.iter().try_fold(0_u64, |total, window| total.checked_add(window.duration()).ok_or(EvidenceError::ClaimDensity))?;
        let allowed = (elapsed.max(0) as u64).saturating_add(300);
        if claimed > allowed || claimed.saturating_mul(3600) > (elapsed.max(0) as u64).saturating_add(300).saturating_mul(self.max_claimed_per_hour_seconds) {
            return Err(EvidenceError::ClaimDensity);
        }
        let mut receipt = ServerReceipt {
            schema_version: 1,
            account_id: batch.account_id.clone(),
            device_id: batch.device_id.clone(),
            sequence: batch.sequence,
            previous_receipt_hash: state.last_receipt_hash.clone(),
            server_time: now,
            nonce: hex::encode(nonce),
            counter: expected,
            receipt_hash: String::new(),
            batch_root: batch.payload_root.clone(),
            signature_algorithm: SIGNATURE_ALGORITHM.to_string(),
            server_key_id: self.server_key.key_id.clone(),
            signature: String::new(),
        };
        receipt.receipt_hash = hash(&domain_json(RECEIPT_DOMAIN, &receipt)?);
        receipt.signature = hex::encode(self.server_key.signing_key()?.sign(&domain_json(RECEIPT_DOMAIN, &receipt)?).to_bytes());
        Ok(receipt)
    }
}

pub fn verify_receipt(receipt: &ServerReceipt, server_public_key: &str) -> Result<(), EvidenceError> {
    if receipt.schema_version != 1 || receipt.signature_algorithm != SIGNATURE_ALGORITHM {
        return Err(EvidenceError::InvalidSignature);
    }
    crate::model::validate_hex(&receipt.receipt_hash, 32, "receipt_hash")?;
    crate::model::validate_hex(&receipt.nonce, 32, "nonce")?;
    crate::model::validate_hex(&receipt.batch_root, 32, "batch_root")?;
    let mut unsigned = receipt.clone();
    unsigned.signature.clear();
    unsigned.receipt_hash = String::new();
    if hash(&domain_json(RECEIPT_DOMAIN, &unsigned)?) != receipt.receipt_hash {
        return Err(EvidenceError::InvalidPayloadRoot);
    }
    let mut signed_body = receipt.clone();
    signed_body.signature.clear();
    verify_signature(server_public_key, &domain_json(RECEIPT_DOMAIN, &signed_body)?, &receipt.signature)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommitAssessment {
    pub fresh_receipt: bool,
    pub backdated: bool,
    pub rewritten: bool,
    pub signature_badge: bool,
}

pub fn assess_commit(claim: &CommitClaim, first_receipt_time: Option<i64>, within_seconds: i64, signed_history: bool) -> CommitAssessment {
    let fresh = first_receipt_time.is_some_and(|receipt| receipt >= claim.committer_time && receipt - claim.committer_time <= within_seconds);
    CommitAssessment {
        fresh_receipt: fresh,
        backdated: first_receipt_time.is_some_and(|receipt| claim.committer_time < receipt - within_seconds),
        rewritten: claim.reflog_rewrite,
        signature_badge: claim.signed && signed_history,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldPrivacy {
    pub path: String,
    pub class: String,
    pub purpose: String,
}

pub fn explain_upload(batch: &Batch) -> Result<Value, EvidenceError> {
    batch.validate()?;
    Ok(serde_json::json!({
        "schema_version": batch.schema_version,
        "payload": batch,
        "fields": [
            {"path": "account_id,device_id,key_id,sequence", "class": "C1", "purpose": "account, device and chain identity"},
            {"path": "client_start,client_end,counts,flags", "class": "C0", "purpose": "timing, counts and enums"},
            {"path": "payload_root,segment_roots,error_hash,commit.hash", "class": "C1", "purpose": "commitments and hashes"},
            {"path": "project", "class": "C2", "purpose": "user-visible project name"},
            {"path": "signature", "class": "C1", "purpose": "device authentication"}
        ],
        "never_included": ["typed text", "key identity", "source code", "prompts", "responses", "screenshots", "clipboard", "window titles", "URLs"]
    }))
}
