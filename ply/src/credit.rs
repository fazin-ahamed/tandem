// SPDX-License-Identifier: AGPL-3.0-only
use crate::model::*;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fmt;

const CREDIT_DOMAIN: &str = "ply.credit.v1\0";

#[derive(Debug)]
pub enum CreditError {
    Model(ModelError),
    Json(String),
    InvalidInput(String),
}

impl fmt::Display for CreditError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Model(error) => write!(formatter, "{error}"),
            Self::Json(error) | Self::InvalidInput(error) => write!(formatter, "{error}"),
        }
    }
}
impl std::error::Error for CreditError {}
impl From<ModelError> for CreditError {
    fn from(error: ModelError) -> Self { Self::Model(error) }
}
impl From<serde_json::Error> for CreditError {
    fn from(error: serde_json::Error) -> Self { Self::Json(error.to_string()) }
}

#[derive(Clone, Copy)]
struct Piece<'a> {
    start: i64,
    end: i64,
    origin: Origin,
    window: &'a Window,
}

impl Piece<'_> {
    fn duration(self) -> u64 { (self.end - self.start).max(0) as u64 }
}

fn pieces(window: &Window) -> Result<Vec<Piece<'_>>, CreditError> {
    window.validate()?;
    if window.origin_spans.is_empty() {
        return Ok(vec![Piece { start: window.start, end: window.end, origin: window.origin, window }]);
    }
    Ok(window.origin_spans.iter().map(|span| Piece { start: span.start, end: span.end, origin: span.origin, window }).collect())
}

fn physical_flag(window: &Window, context: &VerificationContext, flag: Flag) -> bool {
    window.flag(flag) || context.trusted_flag(flag)
}

fn corroborated_flag(window: &Window, context: &VerificationContext, flag: Flag) -> bool {
    window.flag(flag) && context.trusted_flag(flag)
}

fn human_support(window: &Window) -> u64 {
    let direct = window.count(Metric::KeyboardEvents)
        + window.count(Metric::VoiceChars)
        + window.count(Metric::SwitchEvents)
        + window.count(Metric::EyeTrackingEvents)
        + window.count(Metric::HumanPromptEvidence)
        + window.count(Metric::HumanEditAfterAgent);
    let alternate = window.flag(Flag::AccessibilityMode) as u64
        * (window.count(Metric::ScrollEvents) + window.count(Metric::ViewportEvents) + window.count(Metric::DiffAdded) + window.count(Metric::DiffRemoved));
    direct + alternate
}

fn has_edit(window: &Window) -> bool {
    window.count(Metric::TypedChars) + window.count(Metric::DeletedChars) + window.count(Metric::DiffAdded) + window.count(Metric::DiffRemoved) > 0
}

fn invariants(piece: Piece<'_>, context: &VerificationContext) -> Vec<String> {
    let window = piece.window;
    let mut failed = Vec::new();
    let typed = window.count(Metric::TypedChars);
    let allowed = window.count(Metric::KeyboardEvents).saturating_sub(window.count(Metric::ModifierEvents))
        + window.count(Metric::VoiceChars)
        + window.count(Metric::PasteChars)
        + window.count(Metric::CompletionChars)
        + window.count(Metric::AgentChars);
    if piece.origin == Origin::Human && typed > allowed {
        failed.push("I1".to_string());
    }
    let accessible_alternative = window.flag(Flag::AccessibilityMode) && corroborated_flag(window, context, Flag::WorkForeground) && human_support(window) > 0;
    if piece.origin == Origin::Human && has_edit(window) && !corroborated_flag(window, context, Flag::EditorForeground) && !accessible_alternative {
        failed.push("I2".to_string());
    }
    if piece.origin == Origin::Human && !window.flag(Flag::AccessibilityMode) && typed > 25 * piece.duration() {
        failed.push("I3".to_string());
    }
    if window.count(Metric::TestRuns) > 0
        && (!corroborated_flag(window, context, Flag::RunProcessMatched) || window.count(Metric::ChildProcesses) == 0 || window.count(Metric::CpuMicros) == 0)
    {
        failed.push("I4".to_string());
    }
    if let Some(commit) = &window.commit {
        let receipt = context.commit_receipt_time(&commit.hash);
        let within = receipt.is_some_and(|time| time >= commit.committer_time - 300 && time - commit.committer_time <= 600);
        if !within || commit.reflog_rewrite || commit.committer_time < commit.author_time {
            failed.push("I5".to_string());
        }
    }
    if window.count(Metric::HarnessEvents) > 0 && !corroborated_flag(window, context, Flag::HarnessAlive) {
        failed.push("I6".to_string());
    }
    if piece.origin == Origin::Human && (physical_flag(window, context, Flag::Locked) || physical_flag(window, context, Flag::Asleep)) {
        failed.push("I7".to_string());
    }
    let sync_bound = context.next_sync_time.is_some_and(|time| time + 300 >= piece.end);
    if !corroborated_flag(window, context, Flag::TimestampsMonotonic) || !corroborated_flag(window, context, Flag::ClockSkewBound) || !sync_bound {
        failed.push("I8".to_string());
    }
    if !context.signature_valid(&context.subject_key_id) {
        failed.push("I9".to_string());
    }
    if window.count(Metric::PointerEvents) > 0 && !corroborated_flag(window, context, Flag::PointerCoupled) {
        failed.push("I10".to_string());
    }
    failed.sort();
    failed.dedup();
    failed
}

fn checkpoint_valid(context: &VerificationContext) -> bool {
    validate_hex(&context.checkpoint_root, 32, "checkpoint_root").is_ok()
}

fn decide(piece: Piece<'_>, context: &VerificationContext, config: &CreditConfig) -> CreditDecision {
    let window = piece.window;
    let duration = piece.duration();
    let failed = invariants(piece, context);
    let families = context.independent_families(window);
    let support = human_support(window);
    let mut rules = Vec::new();
    let off_project = physical_flag(window, context, Flag::NonWorkForeground) || physical_flag(window, context, Flag::MediaPlaying);
    let unattended_agent = physical_flag(window, context, Flag::AgentRunActive)
        && window.count(Metric::HumanPromptEvidence) == 0
        && window.count(Metric::HumanEditAfterAgent) == 0;
    let decision_origin = if unattended_agent { Origin::Agent } else { piece.origin };
    let present = if decision_origin == Origin::Human {
        (400 + 200 * families.len() as u64 + support.min(200)).min(1000) as u16
    } else { 0 };
    let artifact_family = families.iter().any(|family| matches!(family, SignalFamily::Process | SignalFamily::Git | SignalFamily::Run));
    let human_origin_family = families.iter().any(|family| matches!(family, SignalFamily::OsInput | SignalFamily::BufferDelta)
        || (*family == SignalFamily::Harness && window.count(Metric::HumanPromptEvidence) > 0));
    let artifact_signal = window.count(Metric::WorkspaceWrites)
        + window.count(Metric::CpuMicros)
        + window.count(Metric::SaveEvents)
        + window.count(Metric::DiffAdded)
        + window.count(Metric::DiffRemoved)
        + window.count(Metric::TestPasses)
        + window.count(Metric::HumanEditAfterAgent) > 0;
    let checkpoint = checkpoint_valid(context);
    let mut engaged = 0;
    let mut verified = 0;
    let mut state = EvidenceState::Unseen;
    let mut unseen_reason = None;

    if decision_origin == Origin::Agent {
        state = EvidenceState::Outline;
        rules.push("agent_only".to_string());
    } else if piece.origin == Origin::Unknown {
        unseen_reason = Some("origin_unknown".to_string());
        rules.push("origin_unknown".to_string());
    } else if off_project {
        unseen_reason = Some("off_project_or_media".to_string());
        rules.push("off_project".to_string());
    } else if !failed.is_empty() {
        unseen_reason = Some("contradicting_evidence".to_string());
        rules.push("contradiction".to_string());
    } else if support == 0 {
        unseen_reason = Some("no_human_origin_evidence".to_string());
        rules.push("origin_not_corroborated".to_string());
    } else if families.len() >= 2 && present >= 800 && checkpoint && artifact_family && human_origin_family && artifact_signal {
        engaged = duration;
        verified = duration;
        state = EvidenceState::Solid;
        rules.push("human_anchor".to_string());
        rules.push("two_independent_families".to_string());
    } else if families.iter().any(|family| *family != SignalFamily::EditorHeartbeats) {
        engaged = duration;
        state = EvidenceState::Checker;
        if !artifact_family || !artifact_signal {
            rules.push("artifact_uncorroborated".to_string());
        } else {
            rules.push("single_family_engaged_only".to_string());
        }
        if !checkpoint {
            rules.push("checkpoint_unverified".to_string());
        }
    } else if families.contains(&SignalFamily::EditorHeartbeats) {
        unseen_reason = Some("heartbeat_claim_only".to_string());
        rules.push("f1_claim_only".to_string());
    } else {
        unseen_reason = Some("no_verified_evidence_family".to_string());
        rules.push("unseen".to_string());
    }

    rules.sort();
    CreditDecision {
        start: piece.start,
        end: piece.end,
        state,
        origin: decision_origin,
        tracked_seconds: duration,
        engaged_seconds: engaged,
        verified_seconds: verified,
        present_milli: present,
        rules,
        failed_invariants: failed,
        unseen_reason,
        families,
        model_version: config.model_version.clone(),
    }
}

fn add_totals(totals: &mut Totals, decision: &CreditDecision) -> Result<(), CreditError> {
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
    Ok(())
}

fn unseen_gap(start: i64, end: i64, reason: &str, families: BTreeSet<SignalFamily>, config: &CreditConfig) -> Vec<CreditDecision> {
    vec![CreditDecision {
        start,
        end,
        state: EvidenceState::Unseen,
        origin: Origin::Unknown,
        tracked_seconds: (end - start) as u64,
        engaged_seconds: 0,
        verified_seconds: 0,
        present_milli: 0,
        rules: vec!["unanchored_gap".to_string()],
        failed_invariants: Vec::new(),
        unseen_reason: Some(reason.to_string()),
        families,
        model_version: config.model_version.clone(),
    }]
}

fn bridge(left: &CreditDecision, right: &CreditDecision, left_window: Option<&Window>, right_window: Option<&Window>, context: &VerificationContext, config: &CreditConfig) -> Option<Vec<CreditDecision>> {
    if left.end > right.start {
        return None;
    }
    let gap = (right.start - left.end) as u64;
    if gap == 0 {
        return None;
    }
    let same_project = left_window.map(|window| &window.project).is_some() && left_window.map(|window| &window.project) == right_window.map(|window| &window.project);
    let eligible = same_project
        && left.engaged_seconds > 0
        && right.engaged_seconds > 0
        && left.failed_invariants.is_empty()
        && right.failed_invariants.is_empty();
    let mut families = left.families.clone();
    families.extend(right.families.iter().copied());
    if !eligible {
        return Some(unseen_gap(left.end, right.start, "unanchored_gap", families, config));
    }
    let extended = [left_window, right_window].into_iter().all(|window| {
        let Some(window) = window else { return false; };
        corroborated_flag(window, context, Flag::WorkForeground)
            && corroborated_flag(window, context, Flag::SameTaskCluster)
            && !physical_flag(window, context, Flag::Locked)
            && !physical_flag(window, context, Flag::Asleep)
            && window.count(Metric::KeyboardEvents) + window.count(Metric::PointerEvents) + window.count(Metric::ScrollEvents) > 0
    });
    let cap = if extended { config.extended_bridge_cap_seconds } else { config.bridge_cap_seconds };
    if gap > cap {
        return Some(unseen_gap(left.end, right.start, "bridge_cap_exceeded", families, config));
    }
    let present = left.present_milli.min(right.present_milli) as u64;
    let credited = gap.saturating_mul(present) / 1000;
    let verified = left.verified_seconds == left.tracked_seconds && right.verified_seconds == right.tracked_seconds && left.verified_seconds > 0 && right.verified_seconds > 0;
    let mut rules = vec!["bridge_capped".to_string(), "same_project_cluster".to_string()];
    if extended {
        rules.push("bridge_extended".to_string());
    }
    rules.sort();
    let mut decisions = Vec::new();
    let state = if verified { EvidenceState::Solid } else { EvidenceState::Checker };
    let verified_seconds = if verified { credited } else { 0 };
    if credited > 0 {
        decisions.push(CreditDecision {
            start: left.end,
            end: left.end + credited as i64,
            state,
            origin: Origin::Human,
            tracked_seconds: credited,
            engaged_seconds: credited,
            verified_seconds,
            present_milli: present as u16,
            rules: rules.clone(),
            failed_invariants: Vec::new(),
            unseen_reason: None,
            families: families.clone(),
            model_version: config.model_version.clone(),
        });
    }
    if credited < gap {
        decisions.push(CreditDecision {
            start: left.end + credited as i64,
            end: right.start,
            state: EvidenceState::Unseen,
            origin: Origin::Unknown,
            tracked_seconds: gap - credited,
            engaged_seconds: 0,
            verified_seconds: 0,
            present_milli: 0,
            rules,
            failed_invariants: Vec::new(),
            unseen_reason: Some("bridge_probability_remainder".to_string()),
            families,
            model_version: config.model_version.clone(),
        });
    }
    Some(decisions)
}

fn credit_hash<T: serde::Serialize>(label: &str, value: &T) -> Result<String, CreditError> {
    let mut bytes = CREDIT_DOMAIN.as_bytes().to_vec();
    bytes.extend(label.as_bytes());
    bytes.extend(serde_json::to_vec(value)?);
    Ok(hex::encode(Sha256::digest(bytes)))
}

pub fn credit_windows(windows: &[Window], context: &VerificationContext, config: &CreditConfig) -> Result<CreditOutput, CreditError> {
    config.validate()?;
    if windows.len() > 20_160 {
        return Err(CreditError::InvalidInput("too many windows".into()));
    }
    let mut ordered = windows.to_vec();
    ordered.sort_by(|a, b| a.start.cmp(&b.start).then(a.end.cmp(&b.end)).then_with(|| leaf_id(a).cmp(&leaf_id(b))));
    for window in &ordered {
        window.validate()?;
    }
    if ordered.windows(2).any(|pair| pair[0].end > pair[1].start) {
        return Err(CreditError::InvalidInput("overlapping windows would double-count time".into()));
    }
    let input_root = credit_hash("input\0", &ordered)?;
    let config_hash = credit_hash("config\0", config)?;
    let mut decisions = Vec::new();
    for window in &ordered {
        for piece in pieces(window)? {
            decisions.push(decide(piece, context, config));
        }
    }
    decisions.sort_by(|a, b| a.start.cmp(&b.start).then(a.end.cmp(&b.end)).then(a.origin.cmp(&b.origin)));
    let mut with_bridges = Vec::new();
    for decision in &decisions {
        if let Some(previous) = with_bridges.last() {
            let previous: &CreditDecision = previous;
            if previous.end <= decision.start && previous.model_version == decision.model_version {
                let left_project = ordered.iter().find(|window| window.start <= previous.start && window.end >= previous.end);
                let right_project = ordered.iter().find(|window| window.start <= decision.start && window.end >= decision.end);
                if let Some(bridge) = bridge(previous, decision, left_project, right_project, context, config) {
                    with_bridges.extend(bridge);
                }
            }
        }
        with_bridges.push(decision.clone());
    }
    with_bridges.sort_by(|a, b| a.start.cmp(&b.start).then(a.end.cmp(&b.end)).then(a.origin.cmp(&b.origin)));
    let mut totals = Totals::default();
    for decision in &with_bridges {
        add_totals(&mut totals, decision)?;
    }
    let output = CreditOutput { decisions: with_bridges, totals, input_root, config_hash };
    output.validate()?;
    Ok(output)
}

pub fn replay_json(input: &[u8], context: &VerificationContext, config: &CreditConfig) -> Result<Vec<u8>, CreditError> {
    let windows: Vec<Window> = serde_json::from_slice(input)?;
    let first = credit_windows(&windows, context, config)?;
    let second = credit_windows(&windows, context, config)?;
    let left = serde_json::to_vec(&first)?;
    let right = serde_json::to_vec(&second)?;
    if left != right {
        return Err(CreditError::InvalidInput("nondeterministic credit output".into()));
    }
    Ok(left)
}

pub fn decision_summary(output: &CreditOutput) -> Value {
    serde_json::json!({
        "tracked": output.totals.tracked,
        "engaged": output.totals.engaged,
        "verified": output.totals.verified,
        "agent": output.totals.agent,
        "unseen": output.totals.unseen,
        "contradictions": output.totals.contradictions,
        "input_root": output.input_root,
        "config_hash": output.config_hash,
    })
}
