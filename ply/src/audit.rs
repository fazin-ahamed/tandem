// SPDX-License-Identifier: AGPL-3.0-only
//! Synthetic commit-and-open audit mechanisms. These types do not establish
//! real-world fraud rates, security guarantees, recovery, or calibration.
use crate::evidence::{merkle_root, merkle_proof, verify_merkle_proof, EvidenceError, MerkleProof};
use crate::model::{canonical_leaf, leaf_id, segment_key, Flag, Metric, Origin, SplitMix64, TrustLevel, Window};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use rand::{CryptoRng, RngCore};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::PathBuf;

pub const AUDIT_SCHEMA_VERSION: u32 = 1;
pub const C0_SEGMENT_SECONDS: i64 = 600;
pub const DEFAULT_RETENTION_SECONDS: i64 = 30 * 86_400;
pub const MINHASH_PERMUTATIONS: usize = 64;

#[derive(Debug)]
pub enum AuditError {
    Schema(u32),
    InvalidSegment(String),
    InvalidWindow { segment: String, reason: String },
    InvalidKey,
    InvalidNonce,
    Encryption,
    MissingOpening(String),
    Declined(String),
    Expired(String),
    LeafMismatch(String),
    FeatureMismatch(String),
    ProofMismatch(String),
    InvalidSelection(String),
    InvalidPolicy(String),
    ConsentRequired(String),
    Io(String),
    Json(String),
    Evidence(String),
}

impl fmt::Display for AuditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Schema(v) => write!(f, "unsupported audit schema version {v}"),
            Self::InvalidSegment(s) => write!(f, "invalid segment: {s}"),
            Self::InvalidWindow { segment, reason } => write!(f, "invalid window in {segment}: {reason}"),
            Self::InvalidKey => write!(f, "audit encryption key must contain 32 bytes"),
            Self::InvalidNonce => write!(f, "invalid audit encryption nonce"),
            Self::Encryption => write!(f, "audit segment decryption or authentication failed"),
            Self::MissingOpening(id) => write!(f, "required opening is missing for {id}"),
            Self::Declined(id) => write!(f, "opening was explicitly declined for {id}"),
            Self::Expired(id) => write!(f, "opening request expired for {id}"),
            Self::LeafMismatch(id) => write!(f, "opened leaf does not match its commitment for {id}"),
            Self::FeatureMismatch(id) => write!(f, "opened features do not match the upload for {id}"),
            Self::ProofMismatch(id) => write!(f, "Merkle inclusion proof failed for {id}"),
            Self::InvalidSelection(s) => write!(f, "invalid audit selection: {s}"),
            Self::InvalidPolicy(s) => write!(f, "invalid trust policy: {s}"),
            Self::ConsentRequired(s) => write!(f, "joint audit consent required: {s}"),
            Self::Io(s) => write!(f, "audit storage error: {s}"),
            Self::Json(s) => write!(f, "audit JSON error: {s}"),
            Self::Evidence(s) => write!(f, "evidence error: {s}"),
        }
    }
}

impl std::error::Error for AuditError {}
impl From<serde_json::Error> for AuditError {
    fn from(value: serde_json::Error) -> Self { Self::Json(value.to_string()) }
}
impl From<std::io::Error> for AuditError {
    fn from(value: std::io::Error) -> Self { Self::Io(value.to_string()) }
}
impl From<EvidenceError> for AuditError {
    fn from(value: EvidenceError) -> Self { Self::Evidence(value.to_string()) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditOutcome { Verified, OpenFailed, Mismatch, Declined, MissingOpening, Expired }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeatureSummary {
    pub window_count: u64,
    pub window_seconds: u64,
    pub counts: BTreeMap<Metric, u64>,
    pub flags: BTreeMap<Flag, u64>,
}

impl FeatureSummary {
    pub fn from_windows(windows: &[Window]) -> Result<Self, AuditError> {
        let mut result = Self { window_count: 0, window_seconds: 0, counts: BTreeMap::new(), flags: BTreeMap::new() };
        for window in windows {
            result.window_count = result.window_count.checked_add(1).ok_or_else(|| AuditError::InvalidSegment("window count overflow".into()))?;
            result.window_seconds = result.window_seconds.checked_add(window.duration()).ok_or_else(|| AuditError::InvalidSegment("window duration overflow".into()))?;
            for (metric, value) in &window.counts { *result.counts.entry(*metric).or_default() = result.counts.get(metric).copied().unwrap_or(0).checked_add(*value).ok_or_else(|| AuditError::InvalidSegment("metric overflow".into()))?; }
            for (flag, value) in &window.flags { if *value { *result.flags.entry(*flag).or_default() = result.flags.get(flag).copied().unwrap_or(0).checked_add(1).ok_or_else(|| AuditError::InvalidSegment("flag overflow".into()))?; } }
        }
        Ok(result)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SegmentMetadata {
    pub schema_version: u32,
    pub segment_id: String,
    pub account_id: String,
    pub start: i64,
    pub end: i64,
    pub leaf_count: usize,
    pub leaf_ids: Vec<String>,
    pub leaf_feature_summaries: Vec<FeatureSummary>,
    pub feature_summary: FeatureSummary,
    pub synthetic: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SegmentCommitment {
    pub metadata: SegmentMetadata,
    pub merkle_root: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EncryptedSegment {
    pub metadata: SegmentMetadata,
    pub nonce: String,
    pub ciphertext: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditOpening {
    pub schema_version: u32,
    pub segment_id: String,
    pub leaves: Vec<Window>,
    pub proofs: Vec<MerkleProof>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpeningState { Requested, Opened, Declined, Expired }

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerOpening {
    pub schema_version: u32,
    pub request_id: String,
    pub segment_id: String,
    pub requested_leaf_ids: Vec<String>,
    pub opened_leaf_ids: Vec<String>,
    pub declined_leaf_ids: Vec<String>,
    pub expires_at: i64,
    pub state: OpeningState,
    pub opening: Option<AuditOpening>,
    pub synthetic: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditRecord {
    pub schema_version: u32,
    pub segment_id: String,
    pub outcome: AuditOutcome,
    pub detail: String,
    pub synthetic: bool,
}

#[derive(Debug, Clone)]
pub struct LocalSegment {
    pub commitment: SegmentCommitment,
    pub encrypted: EncryptedSegment,
    plaintext: Vec<Window>,
}

impl LocalSegment {
    pub fn commitment(&self) -> &SegmentCommitment { &self.commitment }
    pub fn open(&self) -> Result<AuditOpening, AuditError> {
        opening_for_windows(&self.commitment.metadata.segment_id, &self.plaintext)
    }
}

fn ordered_windows(windows: &[Window]) -> Result<Vec<Window>, AuditError> {
    let mut ordered = windows.to_vec();
    ordered.sort_by(|a, b| leaf_id(a).cmp(&leaf_id(b)).then_with(|| a.start.cmp(&b.start)).then_with(|| a.end.cmp(&b.end)));
    if ordered.windows(2).any(|pair| leaf_id(&pair[0]) == leaf_id(&pair[1])) {
        return Err(AuditError::InvalidSegment("duplicate leaf id".into()));
    }
    Ok(ordered)
}

fn opening_for_windows(segment_id: &str, windows: &[Window]) -> Result<AuditOpening, AuditError> {
    let ordered = ordered_windows(windows)?;
    let leaves: Vec<Vec<u8>> = ordered.iter().map(|window| canonical_leaf(window).map_err(|error| AuditError::InvalidWindow { segment: segment_id.into(), reason: error.to_string() })).collect::<Result<_, _>>()?;
    let proofs = (0..leaves.len()).map(|index| merkle_proof(&leaves, index).map_err(AuditError::from)).collect::<Result<_, _>>()?;
    Ok(AuditOpening { schema_version: AUDIT_SCHEMA_VERSION, segment_id: segment_id.into(), leaves: ordered, proofs })
}

pub fn validate_c0_windows(windows: &[Window], segment_id: &str) -> Result<(), AuditError> {
    if windows.is_empty() { return Err(AuditError::InvalidSegment("a segment must contain at least one C0 window".into())); }
    let mut ids = BTreeSet::new();
    for window in windows {
        window.validate().map_err(|e| AuditError::InvalidWindow { segment: segment_id.into(), reason: e.to_string() })?;
        if !ids.insert(leaf_id(window)) { return Err(AuditError::InvalidWindow { segment: segment_id.into(), reason: "duplicate leaf id".into() }); }
    }
    Ok(())
}

pub fn commitment_for_windows(account_id: &str, windows: &[Window]) -> Result<SegmentCommitment, AuditError> {
    if account_id.trim().is_empty() { return Err(AuditError::InvalidSegment("account id is empty".into())); }
    validate_c0_windows(windows, "uncommitted")?;
    let start = windows.first().map(|w| w.start.div_euclid(C0_SEGMENT_SECONDS) * C0_SEGMENT_SECONDS).unwrap_or(0);
    let end = start.checked_add(C0_SEGMENT_SECONDS).ok_or_else(|| AuditError::InvalidSegment("segment end overflow".into()))?;
    let id = segment_key(start);
    if windows.iter().any(|w| w.start < start || w.end > end) {
        let bounds = windows.iter().map(|window| (window.start, window.end)).collect::<Vec<_>>();
        return Err(AuditError::InvalidSegment(format!("all C0 windows must fit {start}-{end}, got {bounds:?}")));
    }
    let plaintext = ordered_windows(windows)?;
    validate_c0_windows(&plaintext, &id)?;
    let leaves: Vec<Vec<u8>> = plaintext.iter().map(|window| canonical_leaf(window).map_err(|error| AuditError::InvalidWindow { segment: id.clone(), reason: error.to_string() })).collect::<Result<_, _>>()?;
    let leaf_ids = plaintext.iter().map(leaf_id).collect();
    let leaf_feature_summaries = plaintext.iter().map(|window| FeatureSummary::from_windows(std::slice::from_ref(window))).collect::<Result<Vec<_>, _>>()?;
    let metadata = SegmentMetadata { schema_version: AUDIT_SCHEMA_VERSION, segment_id: id, account_id: account_id.into(), start, end, leaf_count: leaves.len(), leaf_ids, leaf_feature_summaries, feature_summary: FeatureSummary::from_windows(&plaintext)?, synthetic: true };
    Ok(SegmentCommitment { metadata, merkle_root: merkle_root(&leaves) })
}

pub fn create_segment<R: RngCore + CryptoRng>(account_id: &str, windows: &[Window], key: &[u8; 32], rng: &mut R) -> Result<LocalSegment, AuditError> {
    let commitment = commitment_for_windows(account_id, windows)?;
    let plaintext = ordered_windows(windows)?;
    let metadata = commitment.metadata.clone();
    let plaintext_bytes = serde_json::to_vec(&plaintext)?;
    let mut nonce_bytes = [0u8; 12];
    rng.fill_bytes(&mut nonce_bytes);
    let cipher = ChaCha20Poly1305::new(Key::from_slice(key));
    let aad = serde_json::to_vec(&commitment)?;
    let ciphertext = cipher.encrypt(Nonce::from_slice(&nonce_bytes), Payload { msg: &plaintext_bytes, aad: &aad }).map_err(|_| AuditError::Encryption)?;
    let encrypted = EncryptedSegment { metadata, nonce: BASE64.encode(nonce_bytes), ciphertext: BASE64.encode(ciphertext) };
    Ok(LocalSegment { commitment, encrypted, plaintext })
}

pub fn decrypt_segment(encrypted: &EncryptedSegment, commitment: &SegmentCommitment, key: &[u8; 32]) -> Result<Vec<Window>, AuditError> {
    if encrypted.metadata.schema_version != AUDIT_SCHEMA_VERSION || commitment.metadata.schema_version != AUDIT_SCHEMA_VERSION { return Err(AuditError::Schema(encrypted.metadata.schema_version.max(commitment.metadata.schema_version))); }
    if encrypted.metadata != commitment.metadata { return Err(AuditError::FeatureMismatch(commitment.metadata.segment_id.clone())); }
    let nonce_bytes = BASE64.decode(&encrypted.nonce).map_err(|_| AuditError::InvalidNonce)?;
    if nonce_bytes.len() != 12 { return Err(AuditError::InvalidNonce); }
    let ciphertext = BASE64.decode(&encrypted.ciphertext).map_err(|_| AuditError::Encryption)?;
    let aad = serde_json::to_vec(commitment)?;
    let plaintext = ChaCha20Poly1305::new(Key::from_slice(key)).decrypt(Nonce::from_slice(&nonce_bytes), Payload { msg: &ciphertext, aad: &aad }).map_err(|_| AuditError::Encryption)?;
    let windows: Vec<Window> = serde_json::from_slice(&plaintext)?;
    validate_c0_windows(&windows, &commitment.metadata.segment_id)?;
    Ok(windows)
}

pub fn verify_opening(commitment: &SegmentCommitment, opening: &AuditOpening) -> Result<FeatureSummary, AuditError> {
    let id = &commitment.metadata.segment_id;
    if opening.schema_version != AUDIT_SCHEMA_VERSION { return Err(AuditError::Schema(opening.schema_version)); }
    if opening.segment_id != *id { return Err(AuditError::LeafMismatch(id.clone())); }
    if opening.leaves.is_empty() || opening.leaves.len() > commitment.metadata.leaf_count || opening.proofs.len() != opening.leaves.len() || commitment.metadata.leaf_ids.len() != commitment.metadata.leaf_count || commitment.metadata.leaf_feature_summaries.len() != commitment.metadata.leaf_count { return Err(AuditError::LeafMismatch(id.clone())); }
    validate_c0_windows(&opening.leaves, id)?;
    if ordered_windows(&opening.leaves)? != opening.leaves { return Err(AuditError::LeafMismatch(id.clone())); }
    let mut seen = BTreeSet::new();
    for (window, proof) in opening.leaves.iter().zip(&opening.proofs) {
        if proof.leaf_index >= commitment.metadata.leaf_count || !seen.insert(proof.leaf_index) { return Err(AuditError::LeafMismatch(id.clone())); }
        if commitment.metadata.leaf_ids.get(proof.leaf_index) != Some(&leaf_id(window)) { return Err(AuditError::LeafMismatch(id.clone())); }
        let leaf_summary = FeatureSummary::from_windows(std::slice::from_ref(window))?;
        if commitment.metadata.leaf_feature_summaries.get(proof.leaf_index) != Some(&leaf_summary) { return Err(AuditError::FeatureMismatch(id.clone())); }
        let leaf = canonical_leaf(window).map_err(|error| AuditError::InvalidWindow { segment: id.clone(), reason: error.to_string() })?;
        if proof.root != commitment.merkle_root || !verify_merkle_proof(&leaf, proof) { return Err(AuditError::ProofMismatch(id.clone())); }
    }
    let summary = FeatureSummary::from_windows(&opening.leaves)?;
    if opening.leaves.len() == commitment.metadata.leaf_count && summary != commitment.metadata.feature_summary { return Err(AuditError::FeatureMismatch(id.clone())); }
    Ok(summary)
}

pub fn record_verified(segment_id: &str) -> AuditRecord { AuditRecord { schema_version: AUDIT_SCHEMA_VERSION, segment_id: segment_id.into(), outcome: AuditOutcome::Verified, detail: "synthetic opening verified".into(), synthetic: true } }
pub fn record_failure(segment_id: &str, error: &AuditError) -> AuditRecord {
    let outcome = match error { AuditError::Declined(_) => AuditOutcome::Declined, AuditError::MissingOpening(_) => AuditOutcome::MissingOpening, AuditError::Expired(_) => AuditOutcome::Expired, AuditError::FeatureMismatch(_) | AuditError::LeafMismatch(_) | AuditError::ProofMismatch(_) => AuditOutcome::Mismatch, _ => AuditOutcome::OpenFailed };
    AuditRecord { schema_version: AUDIT_SCHEMA_VERSION, segment_id: segment_id.into(), outcome, detail: error.to_string(), synthetic: true }
}

pub fn request_opening(commitment: &SegmentCommitment, requested_leaf_ids: &[String], expires_at: i64) -> Result<ServerOpening, AuditError> {
    if requested_leaf_ids.is_empty() || expires_at < 0 { return Err(AuditError::InvalidSelection("opening needs leaves and a nonnegative expiry".into())); }
    let requested: BTreeSet<String> = requested_leaf_ids.iter().cloned().collect();
    if requested.len() != requested_leaf_ids.len() || requested.iter().any(|id| !commitment.metadata.leaf_ids.contains(id)) { return Err(AuditError::InvalidSelection("unknown or duplicate requested leaf".into())); }
    let request_id = sha256_hex(&serde_json::to_vec(&(&commitment.metadata.segment_id, requested_leaf_ids, expires_at))?);
    Ok(ServerOpening { schema_version: AUDIT_SCHEMA_VERSION, request_id, segment_id: commitment.metadata.segment_id.clone(), requested_leaf_ids: requested_leaf_ids.to_vec(), opened_leaf_ids: Vec::new(), declined_leaf_ids: Vec::new(), expires_at, state: OpeningState::Requested, opening: None, synthetic: true })
}

pub fn expire_opening(request: &mut ServerOpening, now: i64) -> bool {
    if request.state == OpeningState::Requested && now >= request.expires_at {
        request.state = OpeningState::Expired;
        request.opening = None;
        return true;
    }
    false
}

pub fn decline_opening(mut request: ServerOpening, now: i64) -> Result<ServerOpening, AuditError> {
    if expire_opening(&mut request, now) { return Err(AuditError::Expired(request.segment_id)); }
    if request.state != OpeningState::Requested { return Err(AuditError::InvalidSelection("only a requested opening can be declined".into())); }
    request.state = OpeningState::Declined;
    request.declined_leaf_ids = request.requested_leaf_ids.clone();
    request.opening = None;
    Ok(request)
}

pub fn fulfill_opening(local: &LocalSegment, mut request: ServerOpening, now: i64) -> Result<ServerOpening, AuditError> {
    if request.segment_id != local.commitment.metadata.segment_id { return Err(AuditError::InvalidSelection("opening segment does not match local segment".into())); }
    if expire_opening(&mut request, now) { return Err(AuditError::Expired(request.segment_id)); }
    if request.state != OpeningState::Requested { return Err(AuditError::InvalidSelection("only a requested opening can be fulfilled".into())); }
    let requested: BTreeSet<&str> = request.requested_leaf_ids.iter().map(String::as_str).collect();
    let full_opening = opening_for_windows(&request.segment_id, &local.plaintext)?;
    let mut leaves = Vec::new();
    let mut proofs = Vec::new();
    for (window, proof) in full_opening.leaves.into_iter().zip(full_opening.proofs) {
        if requested.contains(leaf_id(&window).as_str()) {
            leaves.push(window);
            proofs.push(proof);
        }
    }
    if leaves.len() != requested.len() { return Err(AuditError::MissingOpening(request.segment_id)); }
    request.opened_leaf_ids = request.requested_leaf_ids.clone();
    request.opening = Some(AuditOpening { schema_version: AUDIT_SCHEMA_VERSION, segment_id: request.segment_id.clone(), leaves, proofs });
    request.state = OpeningState::Opened;
    Ok(request)
}

pub fn open_stored_segment(stored: &StoredSegment, key: &[u8; 32], request: ServerOpening, now: i64) -> Result<ServerOpening, AuditError> {
    let plaintext = decrypt_segment(&stored.encrypted, &stored.commitment, key)?;
    let local = LocalSegment {
        commitment: stored.commitment.clone(),
        encrypted: stored.encrypted.clone(),
        plaintext,
    };
    fulfill_opening(&local, request, now)
}

pub fn verify_server_opening(commitment: &SegmentCommitment, request: &ServerOpening) -> Result<FeatureSummary, AuditError> {
    match request.state {
        OpeningState::Requested => return Err(AuditError::MissingOpening(request.segment_id.clone())),
        OpeningState::Declined => return Err(AuditError::Declined(request.segment_id.clone())),
        OpeningState::Expired => return Err(AuditError::Expired(request.segment_id.clone())),
        OpeningState::Opened => {}
    }
    let opening = request.opening.as_ref().ok_or_else(|| AuditError::MissingOpening(request.segment_id.clone()))?;
    let mut actual: Vec<String> = opening.leaves.iter().map(leaf_id).collect();
    let mut expected = request.opened_leaf_ids.clone();
    let mut requested = request.requested_leaf_ids.clone();
    actual.sort(); expected.sort(); requested.sort();
    if actual != expected || expected != requested { return Err(AuditError::LeafMismatch(request.segment_id.clone())); }
    verify_opening(commitment, opening)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetentionPolicy { pub retention_seconds: i64 }
impl Default for RetentionPolicy { fn default() -> Self { Self { retention_seconds: DEFAULT_RETENTION_SECONDS } } }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlaintextSegment { pub segment_id: String, pub created_at: i64, pub windows: Vec<Window> }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredSegment {
    pub segment_id: String,
    pub created_at: i64,
    pub commitment: SegmentCommitment,
    pub encrypted: EncryptedSegment,
}

#[derive(Debug, Default)]
pub struct LocalAuditStore { root: PathBuf }
impl LocalAuditStore {
    pub fn new(root: impl Into<PathBuf>) -> Self { Self { root: root.into() } }
    pub fn save_segment(&self, segment: &LocalSegment, created_at: i64) -> Result<PathBuf, AuditError> {
        let segment_id = &segment.commitment.metadata.segment_id;
        if segment_id.is_empty() || segment_id.contains('/') || segment_id.contains('\\') || segment_id.contains("..") { return Err(AuditError::InvalidSegment("unsafe segment id".into())); }
        if created_at < 0 { return Err(AuditError::InvalidSegment("negative creation time".into())); }
        fs::create_dir_all(&self.root)?;
        let stored = StoredSegment { segment_id: segment_id.clone(), created_at, commitment: segment.commitment.clone(), encrypted: segment.encrypted.clone() };
        let path = self.root.join(format!("{segment_id}.json"));
        let temporary = self.root.join(format!(".{segment_id}.tmp"));
        fs::write(&temporary, serde_json::to_vec(&stored)?)?;
        fs::rename(temporary, &path)?;
        Ok(path)
    }
    pub fn delete_expired_plaintext(&self, now: i64, policy: &RetentionPolicy) -> Result<Vec<String>, AuditError> {
        if policy.retention_seconds < 0 { return Err(AuditError::InvalidPolicy("retention cannot be negative".into())); }
        if !self.root.exists() { return Ok(Vec::new()); }
        let mut deleted = Vec::new();
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|v| v.to_str()) != Some("plaintext") { continue; }
            let bytes = fs::read(&path)?;
            let segment: PlaintextSegment = match serde_json::from_slice(&bytes) { Ok(v) => v, Err(_) => continue };
            let expired = now.checked_sub(segment.created_at).map(|age| age >= policy.retention_seconds).unwrap_or(false);
            if expired { fs::remove_file(path)?; deleted.push(segment.segment_id); }
        }
        deleted.sort();
        Ok(deleted)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SegmentCandidate {
    pub segment_id: String,
    pub claimed_crux: bool,
    pub uncertainty_milli: u16,
    pub correlation_milli: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditSelection {
    pub schema_version: u32,
    pub random_segment_ids: Vec<String>,
    pub crux_segment_ids: Vec<String>,
    pub all_segment_ids: Vec<String>,
    pub synthetic: bool,
}

pub fn select_segments(candidates: &[SegmentCandidate], k: usize, rng: &mut SplitMix64) -> Result<AuditSelection, AuditError> {
    let mut ids = BTreeSet::new();
    for candidate in candidates { if candidate.segment_id.is_empty() || !ids.insert(candidate.segment_id.clone()) { return Err(AuditError::InvalidSelection("empty or duplicate segment id".into())); } }
    if k > candidates.len() { return Err(AuditError::InvalidSelection("k exceeds segment count".into())); }
    let mut ranked: Vec<_> = candidates.iter().collect();
    ranked.sort_by(|a, b| b.uncertainty_milli.cmp(&a.uncertainty_milli).then_with(|| b.correlation_milli.cmp(&a.correlation_milli)).then_with(|| a.segment_id.cmp(&b.segment_id)));
    let mut random_segment_ids = Vec::with_capacity(k);
    for _ in 0..k {
        let total: u64 = ranked.iter().map(|c| 1u64 + c.uncertainty_milli as u64 + c.correlation_milli as u64).sum();
        let mut draw = if total == 0 { 0 } else { rng.next() % total };
        let mut selected = 0;
        for (index, candidate) in ranked.iter().enumerate() {
            let weight = 1 + candidate.uncertainty_milli as u64 + candidate.correlation_milli as u64;
            if draw < weight { selected = index; break; }
            draw -= weight;
        }
        random_segment_ids.push(ranked.remove(selected).segment_id.clone());
    }
    let mut crux: Vec<_> = candidates.iter().filter(|c| c.claimed_crux).map(|c| c.segment_id.clone()).collect();
    crux.sort();
    let mut all = BTreeSet::new();
    all.extend(random_segment_ids.iter().cloned());
    all.extend(crux.iter().cloned());
    Ok(AuditSelection { schema_version: AUDIT_SCHEMA_VERSION, random_segment_ids, crux_segment_ids: crux, all_segment_ids: all.into_iter().collect(), synthetic: true })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrustPolicy {
    pub base_audit_probability: f64,
    pub gamma: f64,
    pub trust_factors: [f64; 4],
    pub minimum_signal_families: [usize; 4],
    pub mismatch_penalty_milli: i32,
    pub accurate_declaration_reward_milli: u32,
    pub slow_reward_delay_seconds: u64,
    pub revoke_requires_opening_failure: bool,
}
impl Default for TrustPolicy {
    fn default() -> Self { Self { base_audit_probability: 0.02, gamma: 0.5, trust_factors: [1.0, 1.5, 2.5, 4.0], minimum_signal_families: [5, 4, 3, 2], mismatch_penalty_milli: 500, accurate_declaration_reward_milli: 25, slow_reward_delay_seconds: 7 * 86_400, revoke_requires_opening_failure: true } }
}
impl TrustPolicy {
    pub fn validate(&self) -> Result<(), AuditError> {
        if !self.base_audit_probability.is_finite() || !(0.0..=1.0).contains(&self.base_audit_probability) || !self.gamma.is_finite() || self.gamma < 0.0 { return Err(AuditError::InvalidPolicy("base probability or gamma is invalid".into())); }
        if self.trust_factors.iter().any(|v| !v.is_finite() || *v <= 0.0) { return Err(AuditError::InvalidPolicy("trust factors must be positive".into())); }
        if !(0..3).all(|i| self.minimum_signal_families[i] >= self.minimum_signal_families[i + 1]) { return Err(AuditError::InvalidPolicy("family requirements must increase as trust decreases".into())); }
        Ok(())
    }
}

pub fn trust_index(level: TrustLevel) -> usize { match level { TrustLevel::L0 => 0, TrustLevel::L1 => 1, TrustLevel::L2 => 2, TrustLevel::L3 => 3 } }
pub fn audit_probability(base: f64, claimed_hours: f64, gamma: f64, trust_factor: f64) -> f64 {
    if !base.is_finite() || !claimed_hours.is_finite() || !gamma.is_finite() || !trust_factor.is_finite() || trust_factor <= 0.0 { return 0.0; }
    (base * claimed_hours.max(0.0).powf(gamma.max(0.0)) / trust_factor).clamp(0.0, 1.0)
}
pub fn published_audit_probability(policy: &TrustPolicy, claimed_seconds: u64, trust: TrustLevel) -> Result<f64, AuditError> {
    policy.validate()?;
    Ok(audit_probability(policy.base_audit_probability, claimed_seconds as f64 / 3600.0, policy.gamma, policy.trust_factors[trust_index(trust)]))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeclarationOutcome { Accurate, Inaccurate, Unobserved }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Declaration {
    pub origin: Origin,
    pub away: bool,
    pub outcome: DeclarationOutcome,
    pub verified_at: i64,
    pub server_verified: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrustState {
    pub account_id: String,
    pub level: TrustLevel,
    pub score_milli: i32,
    pub last_slow_reward_at: Option<i64>,
    pub rewarded_declaration_times: BTreeSet<i64>,
    pub accurate_declarations: u64,
    pub synthetic: bool,
}
impl TrustState {
    pub fn new(account_id: impl Into<String>) -> Self { Self { account_id: account_id.into(), level: TrustLevel::L1, score_milli: 500, last_slow_reward_at: None, rewarded_declaration_times: BTreeSet::new(), accurate_declarations: 0, synthetic: true } }
    fn refresh(&mut self) { self.level = match self.score_milli { i32::MIN..=249 => TrustLevel::L0, 250..=549 => TrustLevel::L1, 550..=799 => TrustLevel::L2, _ => TrustLevel::L3 }; }
    pub fn apply_audit(&mut self, record: &AuditRecord, policy: &TrustPolicy) {
        match record.outcome { AuditOutcome::Mismatch => self.score_milli = self.score_milli.saturating_sub(policy.mismatch_penalty_milli.max(0)), AuditOutcome::Verified | AuditOutcome::OpenFailed | AuditOutcome::Declined | AuditOutcome::MissingOpening | AuditOutcome::Expired => {} }
        self.score_milli = self.score_milli.clamp(0, 1000); self.refresh();
    }
    pub fn apply_declaration(&mut self, declaration: &Declaration, now: i64, policy: &TrustPolicy) -> bool {
        if declaration.outcome != DeclarationOutcome::Accurate || !declaration.server_verified { return false; }
        if declaration.origin != Origin::Agent && !declaration.away { return false; }
        let delay = i64::try_from(policy.slow_reward_delay_seconds).unwrap_or(i64::MAX);
        if declaration.verified_at > now || now.checked_sub(declaration.verified_at).map_or(true, |age| age < delay) { return false; }
        if self.rewarded_declaration_times.contains(&declaration.verified_at) { return false; }
        if self.last_slow_reward_at.is_some_and(|last| now.checked_sub(last).map_or(true, |elapsed| elapsed < delay)) { return false; }
        self.rewarded_declaration_times.insert(declaration.verified_at);
        self.last_slow_reward_at = Some(now);
        self.accurate_declarations = self.accurate_declarations.saturating_add(1);
        let reward = i32::try_from(policy.accurate_declaration_reward_milli).unwrap_or(i32::MAX);
        self.score_milli = self.score_milli.saturating_add(reward).min(1000);
        self.refresh(); true
    }
}

pub fn minimum_families(policy: &TrustPolicy, trust: TrustLevel) -> usize { policy.minimum_signal_families[trust_index(trust)] }
pub fn correlation_can_revoke(_policy: &TrustPolicy) -> bool { false }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComprehensionQuestion { pub question_id: String, pub prompt: String }
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalComprehensionReceipt { pub segment_id: String, pub metadata_description_hash: String, pub questions: Vec<ComprehensionQuestion>, pub answers: Vec<String> }
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComprehensionUpload { pub schema_version: u32, pub segment_id: String, pub receipt_hash: String, pub question_count: u64, pub answer_count: u64, pub correct_count: u64, pub synthetic: bool }

fn sha256_hex(bytes: &[u8]) -> String { hex::encode(Sha256::digest(bytes)) }
pub fn metadata_only_description(window: &Window) -> String {
    format!("synthetic metadata diff: project={}, start={}, end={}, origin={:?}, added={}, removed={}, hunks={}", window.project, window.start, window.end, window.origin, window.count(Metric::DiffAdded), window.count(Metric::DiffRemoved), window.count(Metric::DiffHunks))
}
pub fn generate_comprehension_receipt(segment_id: &str, window: &Window, answers: &[String]) -> Result<LocalComprehensionReceipt, AuditError> {
    let description = metadata_only_description(window);
    let description_hash = sha256_hex(description.as_bytes());
    let questions = vec![
        ComprehensionQuestion { question_id: "q1".into(), prompt: format!("Which project does this metadata-only diff describe? {}", description) },
        ComprehensionQuestion { question_id: "q2".into(), prompt: format!("How many added and removed lines are declared? {}", description) },
    ];
    if answers.len() != questions.len() { return Err(AuditError::InvalidSegment("one local answer is required per comprehension question".into())); }
    Ok(LocalComprehensionReceipt { segment_id: segment_id.into(), metadata_description_hash: description_hash, questions, answers: answers.to_vec() })
}
pub fn upload_comprehension_receipt(local: &LocalComprehensionReceipt, correct_count: u64) -> Result<ComprehensionUpload, AuditError> {
    if correct_count > local.questions.len() as u64 { return Err(AuditError::InvalidSegment("correct answers exceed question count".into())); }
    let mut canonical = serde_json::to_vec(local)?;
    canonical.extend_from_slice(&correct_count.to_le_bytes());
    Ok(ComprehensionUpload { schema_version: AUDIT_SCHEMA_VERSION, segment_id: local.segment_id.clone(), receipt_hash: sha256_hex(&canonical), question_count: local.questions.len() as u64, answer_count: local.answers.len() as u64, correct_count, synthetic: true })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NormalizedDiff { pub account_id: String, pub device_key: String, pub normalized_tokens: Vec<String>, pub cadence_seconds: Vec<u64> }

fn shingle_hash(tokens: &[String], index: usize) -> u64 {
    let mut hasher = Sha256::new();
    for token in tokens.iter().skip(index).take(3) { hasher.update((token.len() as u64).to_le_bytes()); hasher.update(token.as_bytes()); }
    let digest = hasher.finalize();
    u64::from_le_bytes(digest[0..8].try_into().unwrap_or([0; 8]))
}
pub fn normalized_minhash(diff: &NormalizedDiff, template_allowlist: &BTreeSet<String>) -> [u64; MINHASH_PERMUTATIONS] {
    let filtered: Vec<String> = diff.normalized_tokens.iter().filter(|token| !template_allowlist.contains(*token)).cloned().collect();
    let shingles: BTreeSet<u64> = if filtered.len() < 3 { filtered.iter().map(|token| { let d = Sha256::digest(token.as_bytes()); u64::from_le_bytes(d[0..8].try_into().unwrap_or([0; 8])) }).collect() } else { (0..=filtered.len() - 3).map(|i| shingle_hash(&filtered, i)).collect() };
    let mut signature = [u64::MAX; MINHASH_PERMUTATIONS];
    for (i, slot) in signature.iter_mut().enumerate() {
        let a = (i as u64).wrapping_mul(2).wrapping_add(1);
        let b = (i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        for value in &shingles { *slot = (*slot).min(a.wrapping_mul(*value).wrapping_add(b)); }
    }
    signature
}
pub fn minhash_similarity(left: &[u64; MINHASH_PERMUTATIONS], right: &[u64; MINHASH_PERMUTATIONS]) -> f64 {
    if left.iter().all(|value| *value == u64::MAX) || right.iter().all(|value| *value == u64::MAX) { return 0.0; }
    left.iter().zip(right).filter(|(a, b)| a == b).count() as f64 / MINHASH_PERMUTATIONS as f64
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CollusionSignal { pub left_account: String, pub right_account: String, pub minhash_similarity: f64, pub device_key_reuse: bool, pub cadence_correlation_milli: u16 }
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JointAuditRequest { pub left_account: String, pub right_account: String, pub left_consent: bool, pub right_consent: bool, pub signal: CollusionSignal, pub correlation_only: bool, pub synthetic: bool }

pub fn collusion_signal(left: &NormalizedDiff, right: &NormalizedDiff, allowlist: &BTreeSet<String>) -> CollusionSignal {
    let a = normalized_minhash(left, allowlist); let b = normalized_minhash(right, allowlist);
    let max_len = left.cadence_seconds.len().max(right.cadence_seconds.len());
    let agreement = if max_len == 0 { 0 } else { (0..max_len).filter(|i| match (left.cadence_seconds.get(*i), right.cadence_seconds.get(*i)) { (Some(a), Some(b)) => a.abs_diff(*b) <= 1, _ => false }).count() };
    CollusionSignal { left_account: left.account_id.clone(), right_account: right.account_id.clone(), minhash_similarity: minhash_similarity(&a, &b), device_key_reuse: !left.device_key.is_empty() && left.device_key == right.device_key, cadence_correlation_milli: ((agreement * 1000) / max_len.max(1)) as u16 }
}
pub fn joint_audit_request(left: &NormalizedDiff, right: &NormalizedDiff, allowlist: &BTreeSet<String>, left_consent: bool, right_consent: bool) -> Result<JointAuditRequest, AuditError> {
    if left.account_id == right.account_id { return Err(AuditError::ConsentRequired("joint accounts must be distinct".into())); }
    if !left_consent || !right_consent { return Err(AuditError::ConsentRequired("both accounts must explicitly consent".into())); }
    Ok(JointAuditRequest { left_account: left.account_id.clone(), right_account: right.account_id.clone(), left_consent, right_consent, signal: collusion_signal(left, right, allowlist), correlation_only: true, synthetic: true })
}
pub fn correlation_selection_milli(signal: &CollusionSignal) -> u16 { ((signal.minhash_similarity.clamp(0.0, 1.0) * 700.0) as u16).saturating_add(if signal.device_key_reuse { 150 } else { 0 }).saturating_add((signal.cadence_correlation_milli as u32 * 150 / 1000) as u16).min(1000) }
