// SPDX-License-Identifier: AGPL-3.0-only
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalFamily {
    EditorHeartbeats,
    OsInput,
    BufferDelta,
    Process,
    Git,
    Run,
    Harness,
    ServerChallenge,
    HumanProof,
    CrossAccount,
}

impl SignalFamily {
    pub fn code(self) -> &'static str {
        match self {
            Self::EditorHeartbeats => "F1",
            Self::OsInput => "F2",
            Self::BufferDelta => "F3",
            Self::Process => "F4",
            Self::Git => "F5",
            Self::Run => "F6",
            Self::Harness => "F7",
            Self::ServerChallenge => "F8",
            Self::HumanProof => "F9",
            Self::CrossAccount => "F10",
        }
    }

    pub fn activity(self) -> bool {
        !matches!(self, Self::ServerChallenge | Self::HumanProof | Self::CrossAccount)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Metric {
    Heartbeats,
    KeyboardEvents,
    ModifierEvents,
    PointerEvents,
    ClickEvents,
    ScrollEvents,
    InjectedEvents,
    TypedChars,
    PasteChars,
    CompletionChars,
    AgentChars,
    DeletedChars,
    UndoEvents,
    CursorEvents,
    ViewportEvents,
    SaveEvents,
    DiffAdded,
    DiffRemoved,
    DiffHunks,
    ChildProcesses,
    CpuMicros,
    WorkspaceWrites,
    HarnessEvents,
    PromptEvents,
    ApprovalEvents,
    InterruptEvents,
    AgentRuntimeSeconds,
    HumanEditAfterAgent,
    TestRuns,
    TestFailures,
    TestPasses,
    ErrorMutations,
    FailEditRunCycles,
    Revisits,
    Reverts,
    LinesSurviving,
    HumanPromptEvidence,
    VoiceChars,
    SwitchEvents,
    EyeTrackingEvents,
    DeviceKeyReuse,
    DeclinedSegments,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Flag {
    EditorForeground,
    WorkForeground,
    Locked,
    Asleep,
    NonWorkForeground,
    MediaPlaying,
    HarnessAlive,
    RunProcessMatched,
    TimestampsMonotonic,
    PointerCoupled,
    ClockSkewBound,
    DeviceSignatureValid,
    DeviceConcurrent,
    AgentRunActive,
    AccessibilityMode,
    LowSpec,
    VoiceInput,
    SwitchInput,
    OneHanded,
    BackdatedCommit,
    RewrittenHistory,
    SignedHistory,
    CommitReceiptWithinT,
    SameTaskCluster,
    AgentWindow,
    HumanPresent,
    TestAlive,
    CompletionAllowed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Human,
    Agent,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceState {
    Solid,
    Checker,
    Outline,
    Unseen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OriginSpan {
    pub start: i64,
    pub end: i64,
    pub origin: Origin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustLevel {
    L0,
    L1,
    L2,
    L3,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommitClaim {
    pub hash: String,
    pub author_time: i64,
    pub committer_time: i64,
    pub first_server_receipt: Option<i64>,
    #[serde(default)]
    pub reflog_rewrite: bool,
    #[serde(default)]
    pub signed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Window {
    pub start: i64,
    pub end: i64,
    pub project: String,
    pub origin: Origin,
    #[serde(default)]
    pub origin_spans: Vec<OriginSpan>,
    #[serde(default)]
    pub counts: BTreeMap<Metric, u64>,
    #[serde(default)]
    pub flags: BTreeMap<Flag, bool>,
    pub error_hash: Option<String>,
    pub commit: Option<CommitClaim>,
    #[serde(default)]
    pub families: BTreeSet<SignalFamily>,
}

impl Window {
    pub fn new(start: i64, end: i64, project: impl Into<String>, origin: Origin) -> Self {
        Self {
            start,
            end,
            project: project.into(),
            origin,
            origin_spans: vec![OriginSpan { start, end, origin }],
            counts: BTreeMap::new(),
            flags: BTreeMap::new(),
            error_hash: None,
            commit: None,
            families: BTreeSet::new(),
        }
    }

    pub fn with_count(mut self, metric: Metric, value: u64) -> Self {
        self.counts.insert(metric, value);
        self
    }

    pub fn with_flag(mut self, flag: Flag, value: bool) -> Self {
        self.flags.insert(flag, value);
        self
    }

    pub fn with_family(mut self, family: SignalFamily) -> Self {
        self.families.insert(family);
        self
    }

    pub fn count(&self, metric: Metric) -> u64 {
        self.counts.get(&metric).copied().unwrap_or(0)
    }

    pub fn flag(&self, flag: Flag) -> bool {
        self.flags.get(&flag).copied().unwrap_or(false)
    }

    pub fn duration(&self) -> u64 {
        (self.end - self.start).max(0) as u64
    }

    pub fn validate(&self) -> Result<(), ModelError> {
        if self.start < 0 || self.end <= self.start {
            return Err(ModelError::InvalidWindow { start: self.start, end: self.end });
        }
        if self.project.trim().is_empty() || self.project.len() > 512 {
            return Err(ModelError::InvalidProject);
        }
        if self.counts.values().any(|value| *value > 1_000_000_000_000_000) {
            return Err(ModelError::Arithmetic);
        }
        if let Some(hash) = &self.error_hash {
            validate_hex(hash, 32, "error_hash")?;
        }
        if let Some(commit) = &self.commit {
            let bytes = if commit.hash.len() == 40 { 20 } else if commit.hash.len() == 64 { 32 } else { return Err(ModelError::InvalidEncoding("commit_hash".into())); };
            validate_hex(&commit.hash, bytes, "commit_hash")?;
            if commit.author_time < 0 || commit.committer_time < 0 || commit.first_server_receipt.is_some_and(|time| time < 0) {
                return Err(ModelError::InvalidBatchTime);
            }
        }
        if self.duration() > 60 {
            return Err(ModelError::WindowTooLong(self.duration()));
        }
        if self.families.contains(&SignalFamily::CrossAccount) || self.families.contains(&SignalFamily::HumanProof) {
            return Err(ModelError::ServerOnlyFamily);
        }
        if !self.origin_spans.is_empty() {
            let mut cursor = self.start;
            for span in &self.origin_spans {
                if span.start != cursor || span.end <= span.start || span.end > self.end {
                    return Err(ModelError::InvalidOriginSpans);
                }
                cursor = span.end;
            }
            if cursor != self.end {
                return Err(ModelError::InvalidOriginSpans);
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Batch {
    pub schema_version: u32,
    pub account_id: String,
    pub device_id: String,
    pub key_id: String,
    pub signature_algorithm: String,
    pub sequence: u64,
    pub previous_receipt_hash: Option<String>,
    pub client_start: i64,
    pub client_end: i64,
    pub previous_server_nonce: Option<String>,
    #[serde(default)]
    pub segment_roots: BTreeMap<String, String>,
    #[serde(default)]
    pub windows: Vec<Window>,
    pub payload_root: String,
    pub signature: String,
}

impl Batch {
    pub fn validate(&self) -> Result<(), ModelError> {
        if self.schema_version != 1 {
            return Err(ModelError::Schema(self.schema_version));
        }
        if self.account_id.is_empty() || self.account_id.len() > 128 || self.device_id.is_empty() || self.device_id.len() > 128 || self.key_id.is_empty() || self.key_id.len() > 128 {
            return Err(ModelError::MissingIdentity);
        }
        if self.signature_algorithm != SIGNATURE_ALGORITHM {
            return Err(ModelError::InvalidEncoding("signature_algorithm".into()));
        }
        validate_hex(&self.payload_root, 32, "payload_root")?;
        if !self.signature.is_empty() {
            validate_hex(&self.signature, 64, "signature")?;
        }
        if let Some(hash) = &self.previous_receipt_hash {
            validate_hex(hash, 32, "previous_receipt_hash")?;
        }
        if let Some(nonce) = &self.previous_server_nonce {
            validate_hex(nonce, 32, "previous_server_nonce")?;
        }
        if self.windows.len() > 20_160 {
            return Err(ModelError::TooManyWindows);
        }
        if self.segment_roots.len() > 34 {
            return Err(ModelError::TooManyWindows);
        }
        for (segment, root) in &self.segment_roots {
            let valid_key = segment.split_once('-').is_some_and(|(start, end)| {
                start.parse::<i64>().ok().zip(end.parse::<i64>().ok()).is_some_and(|(start, end)| start >= 0 && start % 600 == 0 && end == start + 600)
            });
            if !valid_key {
                return Err(ModelError::InvalidEncoding("segment_key".into()));
            }
            validate_hex(root, 32, "segment_root")?;
        }
        if self.client_start < 0 || self.client_end < self.client_start {
            return Err(ModelError::InvalidBatchTime);
        }
        let mut previous_end = self.client_start;
        for window in &self.windows {
            window.validate()?;
            if window.start < previous_end || window.end > self.client_end {
                return Err(ModelError::WindowOrder);
            }
            previous_end = window.end;
        }
        Ok(())
    }

    pub fn unsigned(&self) -> Self {
        let mut copy = self.clone();
        copy.signature.clear();
        copy
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerReceipt {
    pub schema_version: u32,
    pub account_id: String,
    pub device_id: String,
    pub sequence: u64,
    pub previous_receipt_hash: Option<String>,
    pub server_time: i64,
    pub nonce: String,
    pub counter: u64,
    pub receipt_hash: String,
    pub batch_root: String,
    pub signature_algorithm: String,
    pub server_key_id: String,
    pub signature: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreditConfig {
    pub bridge_cap_seconds: u64,
    pub extended_bridge_cap_seconds: u64,
    pub max_offline_seconds: u64,
    pub max_claimed_per_hour_seconds: u64,
    pub model_version: String,
}

impl Default for CreditConfig {
    fn default() -> Self {
        Self {
            bridge_cap_seconds: 600,
            extended_bridge_cap_seconds: 1500,
            max_offline_seconds: 14 * 86400,
            max_claimed_per_hour_seconds: 3600,
            model_version: crate::MODEL_VERSION.to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreditDecision {
    pub start: i64,
    pub end: i64,
    pub state: EvidenceState,
    pub origin: Origin,
    pub tracked_seconds: u64,
    pub engaged_seconds: u64,
    pub verified_seconds: u64,
    pub present_milli: u16,
    pub rules: Vec<String>,
    pub failed_invariants: Vec<String>,
    pub unseen_reason: Option<String>,
    pub families: BTreeSet<SignalFamily>,
    pub model_version: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Totals {
    pub tracked: u64,
    pub engaged: u64,
    pub verified: u64,
    pub agent: u64,
    pub unseen: u64,
    pub contradictions: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreditOutput {
    pub decisions: Vec<CreditDecision>,
    pub totals: Totals,
    pub input_root: String,
    pub config_hash: String,
}

pub const BATCH_DOMAIN: &str = "ply.batch.v1\0";
pub const RECEIPT_DOMAIN: &str = "ply.receipt.v1\0";
pub const LEAF_DOMAIN: &str = "ply.leaf.v1\0";
pub const NODE_DOMAIN: &str = "ply.node.v1\0";
pub const CHECKPOINT_DOMAIN: &str = "ply.checkpoint.v1\0";
pub const SIGNATURE_ALGORITHM: &str = "ed25519";

pub fn validate_hex(value: &str, bytes: usize, field: &str) -> Result<(), ModelError> {
    if value.len() != bytes * 2 || !value.bytes().all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()) {
        return Err(ModelError::InvalidEncoding(field.to_string()));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CollectorAttestation {
    pub family: SignalFamily,
    pub collector_id: String,
    pub root: String,
    pub coverage_start: i64,
    pub coverage_end: i64,
    pub server_verified: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerificationContext {
    pub server_time: i64,
    pub previous_receipt_time: Option<i64>,
    pub next_sync_time: Option<i64>,
    pub collectors: Vec<CollectorAttestation>,
    pub commit_receipts: BTreeMap<String, i64>,
    pub valid_device_keys: BTreeSet<String>,
    pub concurrent_device_keys: BTreeSet<String>,
    pub subject_key_id: String,
    pub trusted_flags: BTreeMap<Flag, bool>,
    pub checkpoint_root: String,
}

impl VerificationContext {
    pub fn new(server_time: i64) -> Self {
        Self {
            server_time,
            previous_receipt_time: None,
            next_sync_time: Some(server_time),
            collectors: Vec::new(),
            commit_receipts: BTreeMap::new(),
            valid_device_keys: BTreeSet::new(),
            concurrent_device_keys: BTreeSet::new(),
            subject_key_id: String::new(),
            trusted_flags: BTreeMap::new(),
            checkpoint_root: String::new(),
        }
    }

    pub fn independent_families(&self, window: &Window) -> BTreeSet<SignalFamily> {
        let mut by_family: BTreeMap<SignalFamily, BTreeSet<String>> = BTreeMap::new();
        for attestation in &self.collectors {
            if attestation.server_verified
                && attestation.family.activity()
                && window.families.contains(&attestation.family)
                && attestation.coverage_start <= window.start
                && attestation.coverage_end >= window.end
                && !attestation.collector_id.is_empty()
            {
                by_family.entry(attestation.family).or_default().insert(attestation.collector_id.clone());
            }
        }
        if let (Some(editor), Some(buffer)) = (by_family.get(&SignalFamily::EditorHeartbeats).cloned(), by_family.get(&SignalFamily::BufferDelta).cloned()) {
            if editor.intersection(&buffer).count() == editor.len() && editor.len() == buffer.len() {
                by_family.remove(&SignalFamily::EditorHeartbeats);
            }
        }
        by_family.into_keys().collect()
    }

    pub fn signature_valid(&self, key_id: &str) -> bool {
        self.valid_device_keys.contains(key_id) && !self.concurrent_device_keys.contains(key_id)
    }

    pub fn commit_receipt_time(&self, hash: &str) -> Option<i64> {
        self.commit_receipts.get(hash).copied()
    }

    pub fn trusted_flag(&self, flag: Flag) -> bool {
        self.trusted_flags.get(&flag).copied().unwrap_or(false)
    }
}

impl CreditConfig {
    pub fn validate(&self) -> Result<(), ModelError> {
        if self.bridge_cap_seconds == 0
            || self.extended_bridge_cap_seconds < self.bridge_cap_seconds
            || self.max_offline_seconds == 0
            || self.max_offline_seconds > 14 * 86400
            || self.max_claimed_per_hour_seconds == 0
            || self.max_claimed_per_hour_seconds > 3600
            || self.model_version.is_empty()
        {
            return Err(ModelError::InvalidConfig);
        }
        Ok(())
    }
}

impl CreditDecision {
    pub fn validate(&self) -> Result<(), ModelError> {
        let duration = (self.end - self.start).max(0) as u64;
        if self.start < 0 || self.end <= self.start || (duration > 1500 && (self.verified_seconds > 0 || self.engaged_seconds > 0)) {
            return Err(ModelError::InvalidWindow { start: self.start, end: self.end });
        }
        if self.verified_seconds > self.engaged_seconds || self.engaged_seconds > self.tracked_seconds || self.tracked_seconds > duration {
            return Err(ModelError::InvalidTotals);
        }
        if self.present_milli > 1000 {
            return Err(ModelError::InvalidProbability);
        }
        if self.verified_seconds > 0 && (self.state != EvidenceState::Solid || self.origin != Origin::Human) {
            return Err(ModelError::InvalidCreditState);
        }
        if self.state == EvidenceState::Unseen && self.unseen_reason.is_none() {
            return Err(ModelError::MissingUnseenReason);
        }
        if self.rules.windows(2).any(|pair| pair[0] > pair[1]) || self.failed_invariants.windows(2).any(|pair| pair[0] > pair[1]) {
            return Err(ModelError::UnsortedReceipt);
        }
        Ok(())
    }
}

impl CreditOutput {
    pub fn validate(&self) -> Result<(), ModelError> {
        validate_hex(&self.input_root, 32, "input_root")?;
        validate_hex(&self.config_hash, 32, "config_hash")?;
        let mut totals = Totals::default();
        for decision in &self.decisions {
            decision.validate()?;
            totals.tracked = totals.tracked.checked_add(decision.tracked_seconds).ok_or(ModelError::Arithmetic)?;
            totals.engaged = totals.engaged.checked_add(decision.engaged_seconds).ok_or(ModelError::Arithmetic)?;
            totals.verified = totals.verified.checked_add(decision.verified_seconds).ok_or(ModelError::Arithmetic)?;
            if decision.origin == Origin::Agent {
                totals.agent = totals.agent.checked_add(decision.tracked_seconds).ok_or(ModelError::Arithmetic)?;
            }
            if matches!(decision.state, EvidenceState::Checker | EvidenceState::Unseen) {
                totals.unseen = totals.unseen.checked_add(decision.tracked_seconds).ok_or(ModelError::Arithmetic)?;
            }
            if !decision.failed_invariants.is_empty() {
                totals.contradictions = totals.contradictions.checked_add(decision.tracked_seconds).ok_or(ModelError::Arithmetic)?;
            }
        }
        if totals != self.totals || totals.verified > totals.engaged || totals.engaged > totals.tracked {
            return Err(ModelError::InvalidTotals);
        }
        Ok(())
    }
}

pub fn leaf_id(window: &Window) -> String {
    format!("{}:{}:{}", window.project, window.start, window.end)
}

pub fn canonical_leaf(window: &Window) -> Result<Vec<u8>, ModelError> {
    let mut bytes = LEAF_DOMAIN.as_bytes().to_vec();
    bytes.extend(to_json(window)?);
    Ok(bytes)
}

pub fn segment_key(start: i64) -> String {
    let base = start.div_euclid(600) * 600;
    format!("{base}-{}", base + 600)
}

#[derive(Debug, Clone)]
pub struct SplitMix64(pub u64);

impl SplitMix64 {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E3779B97F4A7C15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94D049BB133111EB);
        value ^ (value >> 31)
    }

    pub fn index(&mut self, length: usize) -> Option<usize> {
        if length == 0 { None } else { Some((self.next() % length as u64) as usize) }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelError {
    InvalidWindow { start: i64, end: i64 },
    InvalidProject,
    WindowTooLong(u64),
    ServerOnlyFamily,
    Schema(u32),
    MissingIdentity,
    InvalidBatchTime,
    WindowOrder,
    InvalidOriginSpans,
    InvalidEncoding(String),
    InvalidConfig,
    InvalidTotals,
    InvalidProbability,
    InvalidCreditState,
    MissingUnseenReason,
    UnsortedReceipt,
    TooManyWindows,
    Arithmetic,
    Json(String),
}

impl fmt::Display for ModelError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl std::error::Error for ModelError {}

pub fn to_json<T: Serialize>(value: &T) -> Result<Vec<u8>, ModelError> {
    serde_json::to_vec(value).map_err(|error| ModelError::Json(error.to_string()))
}

pub fn from_json<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, ModelError> {
    serde_json::from_slice(bytes).map_err(|error| ModelError::Json(error.to_string()))
}
