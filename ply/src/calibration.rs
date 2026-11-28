// SPDX-License-Identifier: AGPL-3.0-only
//! Synthetic engagement calibration. Scores and struggle annotations are not verification
//! receipts. All training, selection, and reporting use disjoint participant/session pools.

use crate::model::{CreditDecision, EvidenceState, Flag, Metric, ModelError, Origin, SignalFamily, SplitMix64, Window};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use statrs::distribution::{Beta, ContinuousCDF};
use std::collections::BTreeMap;
use thiserror::Error;

pub const SCALE: u16 = 1000;
pub const MAX_STUMPS: usize = 16;
pub const SCORE_CUTOFF: u16 = 500;
pub const ALPHA_MILLI: u16 = 30;
pub const DELTA_MILLI: u16 = 50;
/// 98 clean selections still have a one-sided 95% upper bound above 3%.
pub const MIN_SELECTED: usize = 99;
const MODEL_DOMAIN: &[u8] = b"ply.synthetic.residual-stumps.features-v1\0";
pub const MAX_MODEL_BYTES: usize = 4096;

#[derive(Debug, Error)]
pub enum CalibrationError {
    #[error(transparent)]
    Window(#[from] ModelError),
    #[error("duplicate or overlapping window in session {0}")]
    Duplicate(String),
    #[error("participant or session appears in multiple pools: {0}")]
    Overlap(String),
    #[error("training requires at least one synthetic label")]
    EmptyTraining,
    #[error("false selections exceed all selections")]
    InvalidCounts,
    #[error("could not compute a finite exact binomial upper bound")]
    InvalidBound,
    #[error("invalid or oversized synthetic stump model")]
    InvalidModel,
}

/// Optional explanations of an engaged label. None of these carries a duration or multiplier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Struggle {
    /// Debug loop.
    S1,
    /// Learning loop.
    S2,
    /// Design thinking.
    S3,
    /// Agent supervision by a human.
    S4,
    /// Attended wait.
    S5,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SyntheticLabel {
    Engaged(Option<Struggle>),
    NotEngaged,
    /// Unobserved or disputed labels are excluded from all labeled denominators.
    Unseen,
}

impl SyntheticLabel {
    fn target(self) -> Option<bool> {
        match self {
            Self::Engaged(_) => Some(true),
            Self::NotEngaged => Some(false),
            Self::Unseen => None,
        }
    }
}

/// Preassigned evaluation metadata, never inferred from typing speed or supplied to stumps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Stratum { Standard, SlowTyping, NonNativeKeyboard, Voice, Switch, OneHanded, LowSpec, OtherAccessibility }

impl Stratum {
    pub const ALL: [Self; 8] = [Self::Standard, Self::SlowTyping, Self::NonNativeKeyboard, Self::Voice,
        Self::Switch, Self::OneHanded, Self::LowSpec, Self::OtherAccessibility];
}

/// Typed feature indices also serve as stable identifiers in the model hash.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum Feature {
    ErrorQuotient, Watwin, RepeatedErrorDensity, FailEditRun, ErrorMutation, TimeToGreen,
    Churn, UndoRevertDensity, HumanEditShare, InputPerCharacter, ViewportPerEdit,
    ProcessPresence, HarnessPresence, Burstiness, Entropy,
}

impl Feature {
    pub const ALL: [Self; 15] = [Self::ErrorQuotient, Self::Watwin, Self::RepeatedErrorDensity,
        Self::FailEditRun, Self::ErrorMutation, Self::TimeToGreen, Self::Churn, Self::UndoRevertDensity,
        Self::HumanEditShare, Self::InputPerCharacter, Self::ViewportPerEdit, Self::ProcessPresence,
        Self::HarnessPresence, Self::Burstiness, Self::Entropy];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Features {
    milli: [u16; Feature::ALL.len()],
    /// Trust diagnostic only: structurally inaccessible to stump splits and the activity gate.
    pub survival_trust_milli: u16,
    pub has_activity: bool,
}

impl Features {
    pub fn get(&self, feature: Feature) -> u16 { self.milli[feature as usize] }
}

fn ratio(a: u128, b: u128) -> u16 {
    if b == 0 { 0 } else { (a.min(b) * u128::from(SCALE) / b) as u16 }
}

/// Extract a standalone window with no assumed history. Use `FeatureHistory::observe`
/// for ordered windows: raw event times are neither needed nor returned.
pub fn extract_features(window: &Window) -> Result<Features, CalibrationError> {
    FeatureHistory::default().observe("", window)
}

/// Causal, window-resolution approximations to EQ and Watwin. We cannot reconstruct
/// individual compiler attempts from aggregates. Charge repeated errors for EQ and
/// unsuccessful edit/run cycles plus unresolved windows for Watwin. Time-to-green is
/// binned in windows (125 per bucket, capped at eight); unresolved failures are 1000.
/// Burstiness compares adjacent aggregate rates, never individual inter-event times.
#[derive(Default)]
pub struct FeatureHistory<'a> {
    previous: Option<(&'a str, &'a Window)>,
    volume: u128,
    red_windows: u8,
}

impl<'a> FeatureHistory<'a> {
    pub fn observe(&mut self, session: &'a str, window: &'a Window) -> Result<Features, CalibrationError> {
        window.validate()?;
        Ok(features_from_window(self, session, window))
    }
}

fn features_from_window<'a>(history: &mut FeatureHistory<'a>, session: &'a str, window: &'a Window) -> Features {
    let previous = history.previous.filter(|&(id, w)| id == session && w.project == window.project && w.end == window.start)
        .map(|(_, w)| w);
    let red = if previous.is_some() { u128::from(history.red_windows) } else { 0 };
    use Metric::*;
    let c = |m| u128::from(window.count(m));
    let failures = c(TestFailures);
    let passes = c(TestPasses);
    let runs = c(TestRuns).max(failures + passes);
    let cycles = c(FailEditRunCycles);
    let signatures = previous.filter(|p| p.count(TestFailures) > 0 && p.count(TestPasses) == 0 && failures > 0)
        .and_then(|p| p.error_hash.as_deref()).zip(window.error_hash.as_deref());
    let pair = u128::from(signatures.is_some());
    let same = u128::from(signatures.is_some_and(|(a, b)| a == b));
    let repeat = failures.saturating_sub(1).saturating_sub(c(ErrorMutations)) + same;
    let episode = if red + failures > 0 { (red + 1).min(8) } else { 0 };
    let time_to_green = if episode > 0 && passes == 0 { SCALE } else { ratio(episode, 8) };
    let added = c(DiffAdded);
    let removed = c(DiffRemoved);
    let undos = c(UndoEvents) + c(Reverts);
    // TypedChars can already include attributed insertions (credit invariant I1).
    // Do not count the same voice, completion or agent text twice.
    let agent = c(AgentChars) + c(CompletionChars);
    let chars = c(TypedChars).max(c(VoiceChars) + c(PasteChars) + agent);
    let human = chars - agent;
    let input = c(KeyboardEvents) + c(VoiceChars) + c(SwitchEvents) + c(EyeTrackingEvents)
        + c(PointerEvents) + c(ClickEvents);
    let edits = chars + c(DeletedChars);
    let nav = c(CursorEvents) + c(ViewportEvents) + c(ScrollEvents);
    let execution = runs + c(HarnessEvents) + c(ChildProcesses);
    let channels = [input, edits, nav, execution];
    let total: u128 = channels.iter().sum();
    let sum_squares: u128 = channels.iter().map(|&n| n * n).sum();
    let diversity = ratio(4 * (total * total - sum_squares), 3 * total * total);
    let burst = previous.map_or(0, |p| {
        let now = total * u128::from(p.duration());
        let prior = history.volume * u128::from(window.duration());
        ratio(now.abs_diff(prior), now + prior)
    });
    let process = window.families.contains(&SignalFamily::Process) || c(ChildProcesses) > 0
        || c(WorkspaceWrites) > 0 || window.flag(Flag::RunProcessMatched);
    let harness = window.families.contains(&SignalFamily::Harness) || c(HarnessEvents) > 0
        || window.flag(Flag::HarnessAlive);
    let milli = [
        ratio(failures + repeat, runs + failures.saturating_sub(1) + pair),
        ratio(failures + cycles + red, runs + cycles + red),
        ratio(repeat, runs.saturating_sub(1) + pair),
        ratio(cycles, runs),
        ratio(c(ErrorMutations) + pair - same, failures),
        time_to_green,
        ratio(2 * added.min(removed), added + removed),
        ratio(undos, c(SaveEvents) + c(DiffHunks) + undos),
        ratio(human, chars), ratio(input, chars), ratio(c(ViewportEvents), c(DiffHunks).max(c(SaveEvents))),
        u16::from(process) * SCALE, u16::from(harness) * SCALE,
        burst, diversity,
    ];
    history.previous = Some((session, window));
    history.volume = total;
    history.red_windows = if passes > 0 { 0 } else { episode as u8 };
    Features { milli, survival_trust_milli: ratio(c(LinesSurviving), added),
        has_activity: total + added + removed + undos + cycles + c(SaveEvents) + c(DiffHunks) + c(Revisits)
            + c(PromptEvents) + c(HumanPromptEvidence) + c(ApprovalEvents) + c(InterruptEvents) + c(HumanEditAfterAgent) > 0 }
}

/// Session and participant identifiers are opaque synthetic split keys, not model inputs.
#[derive(Debug, Clone)]
pub struct SyntheticRow {
    pub participant: String,
    pub session: String,
    pub stratum: Stratum,
    pub window: Window,
    pub label: SyntheticLabel,
}

/// Split pools are assigned before labels are read. A fourth pool supplies review candidates
/// so uncertainty sampling never changes the untouched evaluation denominator.
#[derive(Debug)]
pub struct SyntheticSplit<'a> {
    train: Vec<&'a SyntheticRow>,
    calibration: Vec<&'a SyntheticRow>,
    evaluation: Vec<&'a SyntheticRow>,
    review: Vec<&'a SyntheticRow>,
    sampling_seed: Option<u64>,
}

impl<'a> SyntheticSplit<'a> {
    pub fn new(train: &'a [SyntheticRow], calibration: &'a [SyntheticRow], evaluation: &'a [SyntheticRow],
        review: &'a [SyntheticRow]) -> Result<Self, CalibrationError> {
        Self::from_pools([train, calibration, evaluation, review].map(|rows| rows.iter().collect()), None)
    }

    /// Seeded 60/20/10/10 assignment by participant, independent of labels, row order
    /// and other participants. Small samples can produce empty pools; never rebalance
    /// after looking at outcomes. `new` also accepts an externally frozen manifest.
    pub fn sampled(rows: &'a [SyntheticRow], seed: u64) -> Result<Self, CalibrationError> {
        let mut pools: [Vec<_>; 4] = std::array::from_fn(|_| Vec::new());
        let mut assignments = BTreeMap::new();
        for row in rows {
            let pool = *assignments.entry(row.participant.as_str()).or_insert_with(|| {
                match seeded_key(b"ply.synthetic.split.v1\0", seed, &row.participant, 0) % 10 {
                    0..=5 => 0, 6..=7 => 1, 8 => 2, _ => 3,
                }
            });
            pools[pool].push(row);
        }
        Self::from_pools(pools, Some(seed))
    }

    fn from_pools(mut pools: [Vec<&'a SyntheticRow>; 4], sampling_seed: Option<u64>) -> Result<Self, CalibrationError> {
        let mut participants = BTreeMap::new();
        let mut sessions = BTreeMap::new();
        for (pool, rows) in pools.iter_mut().enumerate() {
            rows.sort_unstable_by_key(|r| (r.session.as_str(), r.window.start));
            for pair in rows.windows(2) {
                if pair[0].session == pair[1].session && pair[0].window.end > pair[1].window.start {
                    return Err(CalibrationError::Duplicate(pair[0].session.clone()));
                }
            }
            for &row in rows.iter() {
                if row.participant.is_empty() || row.session.is_empty() { return Err(ModelError::MissingIdentity.into()); }
                if participants.insert(row.participant.as_str(), pool).is_some_and(|old| old != pool) {
                    return Err(CalibrationError::Overlap(row.participant.clone()));
                }
                let owner = (pool, row.participant.as_str());
                if sessions.insert(row.session.as_str(), owner).is_some_and(|old| old != owner) {
                    return Err(CalibrationError::Overlap(row.session.clone()));
                }
                row.window.validate()?;
            }
        }
        let [train, calibration, evaluation, review] = pools;
        Ok(Self { train, calibration, evaluation, review, sampling_seed })
    }

    pub fn fit(&self, seed: u64) -> Result<Experiment<'_>, CalibrationError> {
        let train: Vec<_> = pool_features(&self.train).filter_map(|(row, f)| {
            row.label.target().map(|y| (f, if y { i32::from(SCALE) } else { 0 }))
        }).collect();
        let model = BoostedStumps::fit(&train, seed)?;
        let mut cells: BTreeMap<_, _> = Stratum::ALL.into_iter().map(|s| (s, Cell::default())).collect();
        for (row, f) in pool_features(&self.calibration) {
            let Some(engaged) = row.label.target() else { continue; };
            let cell = cells.get_mut(&row.stratum).expect("all strata initialized");
            cell.labeled += 1;
            // Freeze both cutoff and model BEFORE inspecting the calibration labels. No
            // search over thresholds on this pool and no pooling support across strata.
            if model.candidate(&f) {
                cell.selected += 1;
                cell.false_selected += usize::from(!engaged);
            }
        }
        for cell in cells.values_mut() {
            cell.upper_milli = clopper_pearson_upper_milli(cell.false_selected, cell.selected)?;
        }
        Ok(Experiment { model, cells, train_count: train.len(), seed, sampling_seed: self.sampling_seed,
            // A fitted experiment may evaluate only its own validated, disjoint pools.
            evaluation: &self.evaluation, review: &self.review })
    }
}

// Rows are validated and ordered once by the split. Even an unlabeled row supplies
// past observations, but its label is never used in fitting or any denominator.
fn pool_features<'s, 'r: 's>(rows: &'s [&'r SyntheticRow]) -> impl Iterator<Item = (&'r SyntheticRow, Features)> + 's {
    let mut history = FeatureHistory::default();
    rows.iter().copied().map(move |row| (row, features_from_window(&mut history, &row.session, &row.window)))
}

fn seeded_key(domain: &[u8], seed: u64, id: &str, ordinal: i64) -> u64 {
    let mut hash = Sha256::new();
    hash.update(domain);
    hash.update(id.as_bytes());
    hash.update(ordinal.to_le_bytes());
    let digest = hash.finalize();
    SplitMix64(seed ^ u64::from_le_bytes(digest[..8].try_into().expect("eight bytes"))).next()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stump {
    pub feature: Feature,
    pub threshold: u16,
    pub left: i16,
    pub right: i16,
}

impl Stump {
    fn delta(self, f: &Features) -> i32 {
        i32::from(if f.get(self.feature) <= self.threshold { self.left } else { self.right })
    }
}

/// Additive regression stumps with half-step integer shrinkage. Model size is
/// independent of the training set; the version-1 JSON artifact is capped at 4 KiB.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BoostedStumps { schema_version: u8, bias: u16, stumps: Vec<Stump> }

impl BoostedStumps {
    fn fit(train: &[(Features, i32)], seed: u64) -> Result<Self, CalibrationError> {
        if train.is_empty() { return Err(CalibrationError::EmptyTraining); }
        let bias = (train.iter().map(|(_, y)| i128::from(*y)).sum::<i128>() / train.len() as i128) as u16;
        let mut model = Self { schema_version: 1, bias, stumps: Vec::with_capacity(MAX_STUMPS) };
        let mut residuals: Vec<_> = train.iter().map(|(_, y)| y - i32::from(bias)).collect();
        let mut rng = SplitMix64(seed);
        for _ in 0..MAX_STUMPS {
            let mut best: Option<(i128, u64, Stump)> = None;
            // Exact histogram over the bounded milli domain; no sorting or floating
            // point, and a split never separates two equal feature values.
            let total: i128 = residuals.iter().map(|&r| i128::from(r)).sum();
            for feature in Feature::ALL {
                let mut bins = [(0_i128, 0_i128); SCALE as usize + 1];
                for ((f, _), &r) in train.iter().zip(&residuals) {
                    let bin = &mut bins[f.get(feature) as usize];
                    bin.0 += 1;
                    bin.1 += i128::from(r);
                }
                let (mut n, mut sum) = (0_i128, 0_i128);
                for (threshold, &(count, residual)) in bins.iter().enumerate() {
                    if count == 0 { continue; }
                    n += count;
                    sum += residual;
                    let m = train.len() as i128 - n;
                    if m == 0 { break; }
                    let other = total - sum;
                    let left = (sum / (2 * n)).clamp(-500, 500);
                    let right = (other / (2 * m)).clamp(-500, 500);
                    // Actual reduction in SSE from applying the two quantized leaves.
                    let gain = left * (2 * sum - n * left) + right * (2 * other - m * right);
                    let tie = rng.next();
                    if gain > 0 && best.as_ref().map_or(true, |&(g, t, _)| (gain, tie) > (g, t)) {
                        best = Some((gain, tie, Stump { feature, threshold: threshold as u16,
                            left: left as i16, right: right as i16 }));
                    }
                }
            }
            let Some((_, _, stump)) = best else { break; };
            for ((f, _), r) in train.iter().zip(&mut residuals) { *r -= stump.delta(f); }
            model.stumps.push(stump);
        }
        Ok(model)
    }

    pub fn bias_milli(&self) -> u16 { self.bias }
    pub fn stumps(&self) -> &[Stump] { &self.stumps }
    pub fn score_milli(&self, f: &Features) -> u16 {
        self.score_without(f, None)
    }
    fn score_without(&self, f: &Features, omit: Option<Feature>) -> u16 {
        self.stumps.iter().filter(|s| Some(s.feature) != omit).fold(i32::from(self.bias),
            |score, s| score + s.delta(f)).clamp(0, i32::from(SCALE)) as u16
    }
    fn candidate(&self, f: &Features) -> bool { f.has_activity && self.score_milli(f) >= SCORE_CUTOFF }

    /// Load a frozen scoring artifact without retaining training or evaluation data.
    /// Check the byte limit before asking serde to allocate any leaves.
    pub fn from_json(bytes: &[u8]) -> Result<Self, CalibrationError> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Stored { schema_version: u8, bias: u16, stumps: Vec<Stump> }
        if bytes.len() > MAX_MODEL_BYTES { return Err(CalibrationError::InvalidModel); }
        let stored: Stored = serde_json::from_slice(bytes).map_err(|_| CalibrationError::InvalidModel)?;
        if stored.schema_version != 1 || stored.bias > SCALE || stored.stumps.len() > MAX_STUMPS
            || stored.stumps.iter().any(|s| s.threshold >= SCALE || s.left.unsigned_abs() > 500 || s.right.unsigned_abs() > 500) {
            return Err(CalibrationError::InvalidModel);
        }
        Ok(Self { schema_version: stored.schema_version, bias: stored.bias, stumps: stored.stumps })
    }

    /// Version commits to feature definitions (domain), parameters, order and decision cutoff.
    pub fn version_hash(&self) -> String {
        let mut hash = Sha256::new();
        hash.update(MODEL_DOMAIN);
        hash.update([self.schema_version]);
        hash.update(SCORE_CUTOFF.to_le_bytes());
        hash.update(self.bias.to_le_bytes());
        for s in &self.stumps {
            hash.update([s.feature as u8]);
            hash.update(s.threshold.to_le_bytes());
            hash.update(s.left.to_le_bytes());
            hash.update(s.right.to_le_bytes());
        }
        hex::encode(hash.finalize())
    }
}

/// One-sided exact binomial bound for false credit *among selections*. Only statistical
/// inference uses floating point. Round UP for storage so the integer comparison never
/// passes a value just above alpha. Empty selection has no conditional risk bound.
/// The 95% bound is pointwise for one prespecified stratum and a frozen candidate
/// rule, under independent binomial sampling. Correlated windows from real sessions
/// do not gain an independence guarantee merely by using different train/test sessions.
pub fn clopper_pearson_upper_milli(false_selected: usize, selected: usize) -> Result<Option<u16>, CalibrationError> {
    if false_selected > selected { return Err(CalibrationError::InvalidCounts); }
    if selected == 0 { return Ok(None); }
    if false_selected == selected { return Ok(Some(SCALE)); }
    let delta = f64::from(DELTA_MILLI) / f64::from(SCALE);
    let upper = if false_selected == 0 {
        -(delta.ln() / selected as f64).exp_m1()
    } else {
        Beta::new(false_selected as f64 + 1.0, (selected - false_selected) as f64)
            .map_err(|_| CalibrationError::InvalidBound)?.inverse_cdf(1.0 - delta)
    };
    if !upper.is_finite() || upper <= 0.0 || upper > 1.0 { return Err(CalibrationError::InvalidBound); }
    Ok(Some((upper * f64::from(SCALE)).ceil() as u16))
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Cell {
    pub labeled: usize,
    pub selected: usize,
    pub false_selected: usize,
    pub upper_milli: Option<u16>,
}

impl Cell {
    pub fn passes(&self) -> bool {
        self.selected >= MIN_SELECTED && self.upper_milli.is_some_and(|u| u <= ALPHA_MILLI)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Selection { Selected, BelowCutoff, NoActivity, EmptyCell, Undersupported, RiskTooHigh }

/// Fractions apply to this existing window only. A bridge remains unseen and cannot
/// certify another window. A selected window is not itself a verified neighbor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SelectiveCredit {
    pub selection: Selection,
    pub credit_milli: u16,
    pub credited_seconds: u64,
    pub unseen: bool,
}

/// Neighbor receipts must belong to the same session as the candidate window.
#[derive(Debug, Clone, Copy)]
pub struct Neighbor<'a> { pub session: &'a str, pub project: &'a str, pub receipt: &'a CreditDecision }

impl Neighbor<'_> {
    fn verified(&self, session: &str, project: &str) -> bool {
        let d = self.receipt;
        self.project == project && self.session == session && d.origin == Origin::Human
            && d.state == EvidenceState::Solid && d.start >= 0 && d.end > d.start
            && d.verified_seconds == (d.end - d.start) as u64 && d.failed_invariants.is_empty()
            && d.validate().is_ok()
    }
}

#[derive(Debug)]
pub struct Experiment<'a> {
    model: BoostedStumps,
    cells: BTreeMap<Stratum, Cell>,
    train_count: usize,
    seed: u64,
    sampling_seed: Option<u64>,
    evaluation: &'a [&'a SyntheticRow],
    review: &'a [&'a SyntheticRow],
}

impl Experiment<'_> {
    pub fn model(&self) -> &BoostedStumps { &self.model }
    pub fn cells(&self) -> &BTreeMap<Stratum, Cell> { &self.cells }

    fn selection(&self, stratum: Stratum, f: &Features) -> Selection {
        let cell = &self.cells[&stratum];
        if !f.has_activity { Selection::NoActivity }
        else if self.model.score_milli(f) < SCORE_CUTOFF { Selection::BelowCutoff }
        else if cell.selected == 0 { Selection::EmptyCell }
        else if cell.selected < MIN_SELECTED { Selection::Undersupported }
        else if !cell.passes() { Selection::RiskTooHigh }
        else { Selection::Selected }
    }

    /// This is selective engaged credit, not a source of verified seconds. Bridge only
    /// an immediately adjacent, bounded window between two independent verified receipts.
    pub fn selective_credit(&self, window: &Window, stratum: Stratum, session: &str,
        left: Option<Neighbor<'_>>, right: Option<Neighbor<'_>>) -> Result<SelectiveCredit, CalibrationError> {
        self.selective_credit_next(&mut FeatureHistory::default(), window, stratum, session, left, right)
    }

    /// Streaming counterpart: preserve one history per ordered stream, just as in fitting.
    pub fn selective_credit_next<'w>(&self, history: &mut FeatureHistory<'w>, window: &'w Window,
        stratum: Stratum, session: &'w str, left: Option<Neighbor<'_>>, right: Option<Neighbor<'_>>)
        -> Result<SelectiveCredit, CalibrationError> {
        let selection = self.selection(stratum, &history.observe(session, window)?);
        let selected = selection == Selection::Selected;
        let bridge = !selected && !session.is_empty() && left.zip(right).is_some_and(|(l, r)| {
            l.receipt.end == window.start && window.end == r.receipt.start
                && l.verified(session, &window.project) && r.verified(session, &window.project)
        });
        let credit_milli = if selected { SCALE } else if bridge { SCALE / 2 } else { 0 };
        Ok(SelectiveCredit { selection, credit_milli, unseen: !selected,
            credited_seconds: window.duration() * u64::from(credit_milli) / u64::from(SCALE) })
    }

    /// The uncertainty pool is disjoint before scoring. Neither the ranking nor review
    /// labels can change which evaluation rows are reported. Highest uncertainty first.
    pub fn active_learning_queue(&self, limit: usize) -> Result<Vec<ReviewCandidate<'_>>, CalibrationError> {
        if limit == 0 { return Ok(Vec::new()); }
        let mut rows = Vec::with_capacity(self.review.len());
        for (row, f) in pool_features(self.review) {
            let score = self.model.score_milli(&f);
            let tie = seeded_key(b"ply.synthetic.review.v1\0", self.seed, &row.session, row.window.start);
            rows.push(ReviewCandidate { session: &row.session, start: row.window.start,
                uncertainty_milli: SCALE - 2 * score.abs_diff(SCORE_CUTOFF), tie });
        }
        rows.sort_unstable_by_key(|r| (std::cmp::Reverse(r.uncertainty_milli), r.tie, r.session, r.start));
        rows.truncate(limit);
        Ok(rows)
    }

    /// Every arm scores exactly the same labeled holdout windows. The statistical
    /// control is the training prevalence, with no learned splits; ablations remove
    /// one feature's stumps at inference and are diagnostic, never certified policies.
    pub fn evaluate(&self) -> Result<SyntheticReport, CalibrationError> {
        let empty = self.cells.values().filter(|c| c.selected == 0).count();
        let mut report = SyntheticReport {
            evidence_class: "synthetic", model_version: self.model.version_hash(), training_labels: self.train_count,
            sampling_seed: self.sampling_seed, training_seed: self.seed, review_pool_windows: self.review.len(),
            alpha_milli: ALPHA_MILLI, delta_milli: DELTA_MILLI,
            evaluation_windows: self.evaluation.len(), unseen_labels: 0, calibration: self.cells.clone(),
            empty_calibration_cells: empty, empty_cell_rate_milli: ratio(empty as u128, self.cells.len() as u128),
            calibrated: Counts::default(), uncalibrated: Counts::default(), prevalence_control: Counts::default(),
            accessibility: Stratum::ALL.into_iter().map(|s| (s, Counts::default())).collect(),
            ablations: Feature::ALL.into_iter().map(|feature| Ablation { feature, counts: Counts::default() }).collect(),
        };
        for (row, f) in pool_features(self.evaluation) {
            let Some(y) = row.label.target() else { report.unseen_labels += 1; continue; };
            let selected = self.selection(row.stratum, &f) == Selection::Selected;
            report.calibrated.observe(y, selected);
            report.accessibility.get_mut(&row.stratum).expect("all strata initialized").observe(y, selected);
            report.uncalibrated.observe(y, self.model.candidate(&f));
            report.prevalence_control.observe(y, f.has_activity && self.model.bias >= SCORE_CUTOFF);
            for ablation in &mut report.ablations {
                ablation.counts.observe(y, f.has_activity && self.model.score_without(&f, Some(ablation.feature)) >= SCORE_CUTOFF);
            }
        }
        Ok(report)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ReviewCandidate<'a> { pub session: &'a str, pub start: i64, pub uncertainty_milli: u16, tie: u64 }

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Counts { pub labeled: usize, pub engaged: usize, pub selected: usize, pub false_selected: usize }

impl Counts {
    fn observe(&mut self, engaged: bool, selected: bool) {
        self.labeled += 1;
        self.engaged += usize::from(engaged);
        self.selected += usize::from(selected);
        self.false_selected += usize::from(selected && !engaged);
    }
    pub fn selection_rate_milli(&self) -> Option<u16> { rate(self.selected, self.labeled) }
    pub fn conditional_risk_milli(&self) -> Option<u16> { rate(self.false_selected, self.selected) }
    pub fn conditional_coverage_milli(&self) -> Option<u16> { rate(self.selected - self.false_selected, self.selected) }
    /// Fraction of all engaged windows that received non-abstaining credit.
    pub fn coverage_milli(&self) -> Option<u16> { rate(self.selected - self.false_selected, self.engaged) }
}

// Include both rates and their denominators in exported reports; null distinguishes
// an undefined conditional rate from zero observed false selections.
impl Serialize for Counts {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut s = serializer.serialize_struct("Counts", 9)?;
        s.serialize_field("labeled", &self.labeled)?;
        s.serialize_field("engaged", &self.engaged)?;
        s.serialize_field("selected", &self.selected)?;
        s.serialize_field("false_selected", &self.false_selected)?;
        s.serialize_field("empty_selection", &(self.selected == 0))?;
        s.serialize_field("selection_rate_milli", &self.selection_rate_milli())?;
        s.serialize_field("conditional_risk_milli", &self.conditional_risk_milli())?;
        s.serialize_field("conditional_coverage_milli", &self.conditional_coverage_milli())?;
        s.serialize_field("coverage_milli", &self.coverage_milli())?;
        s.end()
    }
}

fn rate(n: usize, d: usize) -> Option<u16> { (d != 0).then(|| ratio(n as u128, d as u128)) }

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Ablation { pub feature: Feature, pub counts: Counts }

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SyntheticReport {
    pub evidence_class: &'static str,
    pub model_version: String,
    pub training_labels: usize,
    pub sampling_seed: Option<u64>,
    pub training_seed: u64,
    pub review_pool_windows: usize,
    pub alpha_milli: u16,
    pub delta_milli: u16,
    pub evaluation_windows: usize,
    pub unseen_labels: usize,
    pub calibration: BTreeMap<Stratum, Cell>,
    pub empty_calibration_cells: usize,
    pub empty_cell_rate_milli: u16,
    pub calibrated: Counts,
    pub uncalibrated: Counts,
    pub prevalence_control: Counts,
    pub accessibility: BTreeMap<Stratum, Counts>,
    pub ablations: Vec<Ablation>,
}

/// Paired synthetic T2 fixture: declared origin changes, observed counters and negative
/// human-engagement truth do not. This is not a measured attacker or recovery rate.
pub fn t2_agent_window(start: i64) -> Result<Window, CalibrationError> {
    let end = start.checked_add(60).ok_or(ModelError::Arithmetic)?;
    let window = Window::new(start, end, "synthetic/t2", Origin::Agent)
        .with_count(Metric::AgentChars, 160).with_count(Metric::TestRuns, 3)
        .with_count(Metric::TestFailures, 2).with_count(Metric::TestPasses, 1)
        .with_count(Metric::HarnessEvents, 4).with_flag(Flag::AgentRunActive, true)
        .with_family(SignalFamily::Run).with_family(SignalFamily::Harness);
    window.validate()?;
    Ok(window)
}

pub fn t2_agent_relabel(start: i64) -> Result<SyntheticRow, CalibrationError> {
    let mut window = t2_agent_window(start)?;
    window.origin = Origin::Human;
    for span in &mut window.origin_spans { span.origin = Origin::Human; }
    Ok(SyntheticRow { participant: "synthetic-t2".into(), session: "synthetic-t2-relabel".into(),
        stratum: Stratum::Standard, window, label: SyntheticLabel::NotEngaged })
}
