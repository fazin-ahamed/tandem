// SPDX-License-Identifier: AGPL-3.0-only
//! A bounded hidden semi-Markov model over per-tick observations (PRD v4 6.3, 6.5, 11.2).
//!
//! An HMM forces a state to change every tick, which gives every state a geometric duration and makes
//! "read for forty minutes" and "glanced for forty seconds" the same kind of event. An HSMM draws a
//! duration instead, which is what 6.3 asks for: quiet that lasts, an agent wait that ends when output
//! arrives, and no invented time inside a gap nobody observed.
//!
//! # The bound, before the math
//!
//! - `K <= 12` states, `D <= 64` ticks maximum duration, `T <= 50_000` ticks per decode.
//! - Forward and backward are `O(T K D)`; the state joins, the marginals and the transition counts are
//!   `O(T K^2)`; emission sums are precomputed in `O(T K)`. [`Hsmm::complexity`] returns those counts for
//!   a request, and the timing test holds the bound.
//! - Memory is eight `f64` tables of `(T+1) K` plus three `u32` tables: roughly 0.9 MB per 1_000 ticks at
//!   `K = 12`. The tick cap exists because of that, not because a longer window is illegal.
//! - Everything runs in the log domain, so a long chain of transitions cannot underflow into a zero.
//!
//! # Masks are walls, not penalties
//!
//! Every [`Tick`] carries an admissibility mask. A state masked out of a tick cannot cover that tick at
//! all, so a known lock or an unrelated-focus interval *splits* the sequence instead of nudging a
//! posterior, and a tick with no bit set cannot be covered by any state: the path leaves a boundary on
//! each side of it and that time stays unassigned. Quiet is not away, and a gap nobody watched is not
//! quiet either.
//!
//! # What this is not
//!
//! Every state list, duration table and emission table in these tests is invented, and every sequence is
//! simulated. Nothing here is evidence that an HSMM describes real builders; that question belongs to a
//! labeled dataset and to [`crate::calibrate`].

use serde::{Deserialize, Serialize};

use rand_chacha::ChaCha8Rng;
use rand_core::{RngCore as _, SeedableRng};

use crate::digest::Digest;
use crate::estimate::{MassBreakdown, StateClass};
use crate::interval::Interval;
use crate::model::{InferenceError, InferenceModel};
use crate::release::{ArtifactKind, ReleaseId, VerifiedArtifact, engine_digest};
use crate::segment::{Feature, SegmentInput};
use crate::strict_json;

/// The artifact schema name.
pub const HSMM_SCHEMA: &str = "tandem.hsmm.v1";

pub const MIN_STATES: usize = 2;
pub const MAX_STATES: usize = 12;
pub const MAX_DURATION: usize = 64;
pub const MAX_SEQUENCE_TICKS: usize = 50_000;
pub const MAX_BUCKETS: usize = 16;
pub const MAX_EDGES: usize = MAX_STATES * MAX_STATES;
pub const MAX_EM_ROUNDS: usize = 200;
pub const MAX_STREAM_TICKS: usize = 1_000_000;
/// The floor a fitted count is smoothed by. It is not zero, because a state the labels never happened to
/// use must not be erased from a frozen model.
pub const MIN_SMOOTHING: f64 = 1e-6;

const NEG: f64 = f64::NEG_INFINITY;
const NONE: u32 = u32::MAX;

/// The hidden states. A closed vocabulary, because a state name is a claim about behaviour that a report
/// has to be able to say out loud.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HiddenState {
    /// Editing, terminal work, building.
    DeepBuild,
    /// Reading code or documents with little output.
    Reading,
    /// Thinking with no input: quiet, but present.
    Reflecting,
    /// Reviewing output or a diff.
    Reviewing,
    /// Present, waiting on a running agent.
    AgentWait,
    /// Present, waiting on a build or a test.
    OutputWait,
    /// Observed machine activity with no person in it.
    MachineOnly,
    /// The person is known to be away.
    Away,
    /// Attention is on something else.
    Unrelated,
}

impl HiddenState {
    pub const ALL: [HiddenState; 9] = [
        HiddenState::DeepBuild,
        HiddenState::Reading,
        HiddenState::Reflecting,
        HiddenState::Reviewing,
        HiddenState::AgentWait,
        HiddenState::OutputWait,
        HiddenState::MachineOnly,
        HiddenState::Away,
        HiddenState::Unrelated,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            HiddenState::DeepBuild => "deep_build",
            HiddenState::Reading => "reading",
            HiddenState::Reflecting => "reflecting",
            HiddenState::Reviewing => "reviewing",
            HiddenState::AgentWait => "agent_wait",
            HiddenState::OutputWait => "output_wait",
            HiddenState::MachineOnly => "machine_only",
            HiddenState::Away => "away",
            HiddenState::Unrelated => "unrelated",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        HiddenState::ALL.into_iter().find(|s| s.as_str() == name)
    }

    pub fn index(self) -> usize {
        HiddenState::ALL
            .into_iter()
            .position(|s| s == self)
            .expect("closed vocabulary")
    }

    /// Which ledger class a moment in this state reports into.
    pub fn class(self) -> StateClass {
        match self {
            HiddenState::DeepBuild
            | HiddenState::Reading
            | HiddenState::Reflecting
            | HiddenState::Reviewing => StateClass::EligibleHuman,
            HiddenState::AgentWait | HiddenState::OutputWait => StateClass::EligibleDelegated,
            HiddenState::MachineOnly => StateClass::Routine,
            HiddenState::Away => StateClass::Absence,
            HiddenState::Unrelated => StateClass::Unrelated,
        }
    }
}

/// The observation alphabet: derived context, never content. A tick's bucket says what the records looked
/// like, not what was typed, read or run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Observation {
    /// Nothing happened.
    Idle,
    /// Occasional input.
    Light,
    /// Steady input.
    Active,
    /// High-rate input.
    Intense,
    /// An agent is running.
    Agent,
    /// A build or test is running.
    OutputPending,
    /// The only evidence is remote or non-local.
    Remote,
    /// This tick was not observed.
    Unobserved,
}

impl Observation {
    pub const ALL: [Observation; 8] = [
        Observation::Idle,
        Observation::Light,
        Observation::Active,
        Observation::Intense,
        Observation::Agent,
        Observation::OutputPending,
        Observation::Remote,
        Observation::Unobserved,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Observation::Idle => "idle",
            Observation::Light => "light",
            Observation::Active => "active",
            Observation::Intense => "intense",
            Observation::Agent => "agent",
            Observation::OutputPending => "output_pending",
            Observation::Remote => "remote",
            Observation::Unobserved => "unobserved",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Observation::ALL.into_iter().find(|o| o.as_str() == name)
    }

    pub fn index(self) -> usize {
        Observation::ALL
            .into_iter()
            .position(|o| o == self)
            .expect("closed vocabulary")
    }
}

/// The mask bit for one state.
pub fn state_bit(state: HiddenState) -> u16 {
    1u16 << state.index()
}

/// The mask bit for a set of states.
pub fn state_bits(states: &[HiddenState]) -> u16 {
    states.iter().fold(0u16, |bits, state| bits | state_bit(*state))
}

/// Every state may cover the tick.
pub fn mask_all() -> u16 {
    state_bits(&HiddenState::ALL)
}

/// A mask that forbids the listed states, which is how a known lock or an unrelated-focus interval enters
/// the model: the states that would claim presence there are simply not admissible.
pub fn mask_without(blocked: &[HiddenState]) -> u16 {
    mask_all() & !state_bits(blocked)
}

/// A tick: what was seen, and which states may cover it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tick {
    pub observation: Observation,
    /// Bit `k` set means state `k` may cover this tick. Zero means nothing may: the tick is a gap.
    pub allowed: u16,
}

impl Tick {
    pub fn observed(observation: Observation) -> Self {
        Tick { observation, allowed: mask_all() }
    }

    /// A tick with a bucket but with some states ruled out.
    pub fn masked(observation: Observation, blocked: &[HiddenState]) -> Self {
        Tick { observation, allowed: mask_without(blocked) }
    }

    /// A tick with no records at all. No state may cover it, so no time is invented inside it.
    pub fn unobserved() -> Self {
        Tick { observation: Observation::Unobserved, allowed: 0 }
    }

    pub fn allows(&self, state: HiddenState) -> bool {
        self.allowed & state_bit(state) != 0
    }

    pub fn assignable(&self) -> bool {
        self.allowed != 0
    }
}

/// One duration distribution: mass over `[min_ticks, min_ticks + len - 1]` only.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DurationModel {
    pub min_ticks: usize,
    pub probabilities: Vec<f64>,
}

impl DurationModel {
    pub fn new(min_ticks: usize, probabilities: Vec<f64>) -> Self {
        DurationModel { min_ticks: min_ticks.max(1), probabilities }
    }

    pub fn uniform(min_ticks: usize, max_ticks: usize) -> Self {
        let count = max_ticks.max(min_ticks) - min_ticks + 1;
        DurationModel::new(min_ticks, vec![1.0; count])
    }

    pub fn max_ticks(&self) -> usize {
        self.min_ticks.max(1) + self.probabilities.len().saturating_sub(1)
    }

    /// The expected length: the number a reader wants next to a state name.
    pub fn mean(&self) -> f64 {
        let total: f64 = self.probabilities.iter().sum();
        if !(total > 0.0) {
            return 0.0;
        }
        self.probabilities
            .iter()
            .enumerate()
            .map(|(offset, p)| (self.min_ticks.max(1) + offset) as f64 * p)
            .sum::<f64>()
            / total
    }
}

/// One admissible transition. The table is sparse: an edge that is not listed cannot be taken, which is
/// how a release forbids `away -> deep_build` with no evidence between them. A row is renormalized over
/// the edges it lists, so listed values read as relative weights.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transition {
    pub from: usize,
    pub to: usize,
    pub probability: f64,
}

/// The parameter set, exactly as an artifact holds it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub struct HsmmParams {
    pub schema_version: u32,
    /// The feature schema the adapter reads when an HSMM stands in for a segment model.
    pub feature_schema_version: u32,
    pub states: Vec<HiddenState>,
    /// The ledger class each state reports into, index aligned with `states`.
    pub classes: Vec<StateClass>,
    pub start: Vec<f64>,
    pub transitions: Vec<Transition>,
    pub durations: Vec<DurationModel>,
    /// `emissions[state][observation]`, in `Observation::ALL` order.
    pub emissions: Vec<Vec<f64>>,
}

impl HsmmParams {
    pub const SCHEMA_VERSION: u32 = 1;

    /// A coherent skeleton over a state set: the listed edges, flat duration support over `1..=max_ticks`,
    /// and emissions that favour the observation each state is named for. Fitting turns this into a model;
    /// on its own it is only a starting point.
    pub fn skeleton(
        states: &[HiddenState],
        edges: &[(HiddenState, HiddenState)],
        max_ticks: usize,
    ) -> Self {
        let k = states.len();
        let uniform = 1.0 / k.max(1) as f64;
        let mut listed: Vec<(usize, usize)> = Vec::new();
        // Edge endpoints are positions in `states`, which is the numbering the artifact and the dynamic
        // program use, not the vocabulary index of the state.
        let at = |state: HiddenState| states.iter().position(|s| *s == state);
        for (from, to) in edges {
            if let (Some(from), Some(to)) = (at(*from), at(*to)) {
                let pair = (from, to);
                if !listed.contains(&pair) {
                    listed.push(pair);
                }
            }
        }
        // A state with no listed way out keeps itself, so a skeleton is always decodable.
        for (index, state) in states.iter().enumerate() {
            if !listed.iter().any(|(from, _)| *from == index) {
                listed.push((index, index));
            }
            let _ = state;
        }
        let weight = 1.0 / listed.len().max(1) as f64;
        HsmmParams {
            schema_version: Self::SCHEMA_VERSION,
            feature_schema_version: crate::segment::FEATURE_SCHEMA_VERSION,
            states: states.to_vec(),
            classes: states.iter().map(|s| s.class()).collect(),
            start: vec![uniform; k],
            transitions: listed
                .iter()
                .map(|(from, to)| Transition { from: *from, to: *to, probability: weight })
                .collect(),
            durations: states
                .iter()
                .map(|_| DurationModel::uniform(1, max_ticks.max(1)))
                .collect(),
            emissions: states
                .iter()
                .map(|state| {
                    let row: Vec<f64> = Observation::ALL
                        .iter()
                        .map(|obs| emission_prior(*state, *obs))
                        .collect();
                    normalize_row(&row)
                })
                .collect(),
        }
    }

    /// Canonical bytes of the artifact document for these parameters, schema name included. A model the
    /// runtime fitted and a model a release points at get their digest the same way: over these bytes.
    pub fn artifact_bytes(&self) -> Vec<u8> {
        strict_json::canonical(&RawHsmmOut::from(self))
    }

    pub fn artifact_digest(&self) -> Digest {
        Digest::sha256(&self.artifact_bytes())
    }
}

/// The document form of a parameter set: the schema name, then every field of the set.
#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
struct RawHsmmOut<'p> {
    schema: &'static str,
    schema_version: u32,
    feature_schema_version: u32,
    states: &'p Vec<HiddenState>,
    classes: &'p Vec<StateClass>,
    start: &'p Vec<f64>,
    transitions: &'p Vec<Transition>,
    durations: &'p Vec<DurationModel>,
    emissions: &'p Vec<Vec<f64>>,
}

impl<'p> From<&'p HsmmParams> for RawHsmmOut<'p> {
    fn from(params: &'p HsmmParams) -> Self {
        RawHsmmOut {
            schema: HSMM_SCHEMA,
            schema_version: params.schema_version,
            feature_schema_version: params.feature_schema_version,
            states: &params.states,
            classes: &params.classes,
            start: &params.start,
            transitions: &params.transitions,
            durations: &params.durations,
            emissions: &params.emissions,
        }
    }
}

/// A starting guess so an untrained model is at least coherent: a state prefers the observation it is
/// named for, and the rest share what is left.
fn emission_prior(state: HiddenState, observation: Observation) -> f64 {
    let preferred = match state {
        HiddenState::DeepBuild => Observation::Intense,
        HiddenState::Reading => Observation::Light,
        HiddenState::Reflecting => Observation::Idle,
        HiddenState::Reviewing => Observation::Light,
        HiddenState::AgentWait => Observation::Agent,
        HiddenState::OutputWait => Observation::OutputPending,
        HiddenState::MachineOnly => Observation::Agent,
        HiddenState::Away => Observation::Unobserved,
        HiddenState::Unrelated => Observation::Remote,
    };
    if observation == preferred {
        0.4
    } else if observation == Observation::Unobserved {
        0.02
    } else {
        0.08
    }
}

fn normalize_row(row: &[f64]) -> Vec<f64> {
    let total: f64 = row.iter().sum();
    if !(total > 0.0) {
        return vec![1.0 / row.len() as f64; row.len()];
    }
    row.iter().map(|v| v / total).collect()
}

/// Why a model could not be built, or a sequence could not be decoded.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum HsmmError {
    #[error("the hsmm document is not valid JSON: {0}")]
    Json(#[from] crate::strict_json::JsonError),
    #[error("the hsmm document is not a \"{HSMM_SCHEMA}\" artifact")]
    WrongSchema,
    #[error("the artifact must be declared as an hsmm to load it as one")]
    WrongKind,
    #[error("the release names a different hsmm artifact")]
    ReleaseMismatch,
    #[error("the hsmm parameter set is invalid: {0}")]
    Invalid(&'static str),
    #[error("a decode is bounded to {limit} ticks and this sequence has {found}")]
    TooLong { limit: usize, found: usize },
    #[error("there is nothing to decode")]
    Empty,
    #[error("no state can cover these observations under these masks")]
    NoAdmissiblePath,
    #[error("the stream passed more ticks than its bound")]
    Overflow,
}

/// The cost report from [`Hsmm::complexity`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HsmmComplexity {
    pub ticks: usize,
    pub states: usize,
    pub max_duration: usize,
    pub emission_terms: usize,
    pub forward_terms: usize,
    pub backward_terms: usize,
    pub join_terms: usize,
    pub marginal_terms: usize,
}

impl HsmmComplexity {
    pub fn total_terms(&self) -> usize {
        self.emission_terms
            + self.forward_terms
            + self.backward_terms
            + self.join_terms
            + self.marginal_terms
    }
}

/// One segment of a decoded path, in tick coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HsmmSegment {
    pub state: usize,
    /// Half-open: this segment covers `[from_tick, to_tick)`.
    pub from_tick: usize,
    pub to_tick: usize,
}

impl HsmmSegment {
    pub fn ticks(&self) -> usize {
        self.to_tick.saturating_sub(self.from_tick)
    }

    pub fn interval(&self, origin_ms: i64, tick_ms: i64) -> Option<Interval> {
        Interval::new(
            origin_ms.saturating_add(self.from_tick as i64 * tick_ms),
            origin_ms.saturating_add(self.to_tick as i64 * tick_ms),
        )
    }
}

/// What one decode produced.
#[derive(Clone, Debug)]
pub struct HsmmDecode {
    /// The Viterbi segmentation.
    pub path: Vec<HsmmSegment>,
    /// The class each state reports into, so a caller can read a path without holding the model.
    pub classes: Vec<StateClass>,
    /// The log probability of the observations.
    pub log_likelihood: f64,
    /// `occupancy[tick][state]`: the smoothed probability that the tick was in that state.
    pub occupancy: Vec<Vec<f64>>,
    pub ticks: usize,
}

impl HsmmDecode {
    /// Class masses from the smoothed occupancy rather than the hard path. A posterior averages over the
    /// states the evidence could not separate, and that average is the figure that belongs in a ledger;
    /// the Viterbi path is for reading one interval at a time.
    ///
    /// A tick no state could cover keeps its mass in `Unknown`, so an unobserved gap widens uncertainty
    /// instead of turning into credit or into absence.
    pub fn masses(&self) -> MassBreakdown {
        let ticks = self.occupancy.len().max(1) as f64;
        let mut values = [0.0f64; 6];
        let mut covered = 0.0f64;
        for per_state in &self.occupancy {
            for (state, probability) in per_state.iter().enumerate() {
                values[self.classes[state].index()] += probability;
                covered += probability;
            }
        }
        for value in values.iter_mut() {
            *value /= ticks;
        }
        let rest = 1.0 - covered / ticks;
        if rest > 0.0 {
            values[StateClass::Unknown.index()] += rest;
        }
        MassBreakdown::new(values)
    }

    /// The path as intervals, for a report or a test that compares against labels.
    pub fn path_intervals(&self, origin_ms: i64, tick_ms: i64) -> Vec<(StateClass, Interval)> {
        self.path
            .iter()
            .filter_map(|segment| {
                segment
                    .interval(origin_ms, tick_ms)
                    .map(|interval| (self.classes[segment.state], interval))
            })
            .collect()
    }

    /// Ticks of path per state.
    pub fn state_ticks(&self) -> Vec<usize> {
        let mut out = vec![0usize; self.classes.len()];
        for segment in &self.path {
            out[segment.state] += segment.ticks();
        }
        out
    }

    /// Ticks the path assigned at all, which is what coverage over the window really was.
    pub fn assigned_ticks(&self) -> usize {
        self.path.iter().map(|segment| segment.ticks()).sum()
    }
}

/// A loaded, validated HSMM with its log-domain tables built once.
#[derive(Clone, Debug)]
pub struct Hsmm {
    params: HsmmParams,
    log_start: Vec<f64>,
    /// Dense `K * K` log table, from the sparse artifact form. `K <= 12`, so this is 144 numbers.
    log_trans: Vec<f64>,
    log_emit: Vec<f64>,
    /// `log_dur[state][length - min_ticks]`.
    log_dur: Vec<Vec<f64>>,
    dur_min: Vec<usize>,
    dur_len: Vec<usize>,
    buckets: usize,
    digest: Digest,
    release: ReleaseId,
}

impl Hsmm {
    /// Validate the parameters and precompute the log tables. Every number must be a finite probability,
    /// every state must have a way out, and the tables must line up with the state list.
    pub fn new(params: HsmmParams, digest: Digest) -> Result<Self, HsmmError> {
        let k = params.states.len();
        if params.schema_version != HsmmParams::SCHEMA_VERSION {
            return Err(HsmmError::Invalid("schema_version"));
        }
        if params.feature_schema_version == 0 {
            return Err(HsmmError::Invalid("feature_schema_version"));
        }
        if k < MIN_STATES || k > MAX_STATES {
            return Err(HsmmError::Invalid("state count is outside 2..=12"));
        }
        for (at, state) in params.states.iter().enumerate() {
            if params.states[at + 1..].contains(state) {
                return Err(HsmmError::Invalid("a state appears twice"));
            }
        }
        if params.classes.len() != k {
            return Err(HsmmError::Invalid("classes must align with states"));
        }
        let b = Observation::ALL.len();
        if b > MAX_BUCKETS {
            return Err(HsmmError::Invalid("observation count"));
        }
        if params.start.len() != k {
            return Err(HsmmError::Invalid("start needs one value per state"));
        }
        if !params.start.iter().all(|p| p.is_finite() && *p >= 0.0) {
            return Err(HsmmError::Invalid("a start value is not a number in [0, 1]"));
        }
        if !(params.start.iter().sum::<f64>() > 0.0) {
            return Err(HsmmError::Invalid("no state may start a sequence"));
        }
        if params.transitions.is_empty() || params.transitions.len() > MAX_EDGES {
            return Err(HsmmError::Invalid("edge count"));
        }
        if params.durations.len() != k {
            return Err(HsmmError::Invalid("durations must align with states"));
        }
        if params.emissions.len() != k {
            return Err(HsmmError::Invalid("emissions must align with states"));
        }

        let log_start: Vec<f64> = normalize_row(&params.start).iter().map(|p| p.ln()).collect();

        let mut weights = vec![vec![0.0f64; k]; k];
        for edge in &params.transitions {
            if edge.from >= k || edge.to >= k {
                return Err(HsmmError::Invalid("an edge points outside the state set"));
            }
            if !edge.probability.is_finite() || edge.probability <= 0.0 || edge.probability > 1.0 {
                return Err(HsmmError::Invalid("an edge weight is not a number in (0, 1]"));
            }
            if weights[edge.from][edge.to] > 0.0 {
                return Err(HsmmError::Invalid("an edge appears twice"));
            }
            weights[edge.from][edge.to] = edge.probability;
        }
        let mut log_trans = vec![NEG; k * k];
        for row in 0..k {
            let total: f64 = weights[row].iter().sum();
            if !(total > 0.0) {
                return Err(HsmmError::Invalid("a state has no way out"));
            }
            for to in 0..k {
                if weights[row][to] > 0.0 {
                    log_trans[row * k + to] = (weights[row][to] / total).ln();
                }
            }
        }

        let mut log_emit = Vec::with_capacity(k * b);
        for row in &params.emissions {
            if row.len() != b {
                return Err(HsmmError::Invalid("an emission row must cover every observation"));
            }
            if !row.iter().all(|p| p.is_finite() && *p >= 0.0) {
                return Err(HsmmError::Invalid("an emission value is not a number in [0, 1]"));
            }
            if !(row.iter().sum::<f64>() > 0.0) {
                return Err(HsmmError::Invalid("an emission row is all zero"));
            }
            for p in normalize_row(row) {
                log_emit.push(if p > 0.0 { p.ln() } else { NEG });
            }
        }

        let mut log_dur = Vec::with_capacity(k);
        let mut dur_min = Vec::with_capacity(k);
        let mut dur_len = Vec::with_capacity(k);
        for model in &params.durations {
            if model.probabilities.is_empty() {
                return Err(HsmmError::Invalid("a duration model needs at least one length"));
            }
            if model.min_ticks.max(1) > MAX_DURATION || model.max_ticks() > MAX_DURATION {
                return Err(HsmmError::Invalid("a duration reaches past the cap"));
            }
            if !model.probabilities.iter().all(|p| p.is_finite() && *p >= 0.0) {
                return Err(HsmmError::Invalid("a duration value is not a number in [0, 1]"));
            }
            if !(model.probabilities.iter().sum::<f64>() > 0.0) {
                return Err(HsmmError::Invalid("a duration row is all zero"));
            }
            dur_min.push(model.min_ticks.max(1));
            dur_len.push(model.probabilities.len());
            log_dur.push(
                normalize_row(&model.probabilities)
                    .into_iter()
                    .map(|p| if p > 0.0 { p.ln() } else { NEG })
                    .collect(),
            );
        }

        Ok(Hsmm {
            log_start,
            log_trans,
            log_emit,
            log_dur,
            dur_min,
            dur_len,
            buckets: b,
            digest,
            release: ReleaseId::from_parts(
                engine_digest(),
                Digest::ZERO,
                digest,
                Digest::ZERO,
                Digest::ZERO,
            ),
            params,
        })
    }

    /// The artifact document for this model's parameters, which is what a release would name.
    pub fn to_artifact(&self) -> Vec<u8> {
        self.params.artifact_bytes()
    }

    /// Parse the artifact bytes. Only the declared JSON schema loads, and the bytes become the identity.
    pub fn from_json(bytes: &[u8]) -> Result<Self, HsmmError> {
        let raw: RawHsmm = strict_json::from_slice(bytes)?;
        if raw.schema != HSMM_SCHEMA {
            return Err(HsmmError::WrongSchema);
        }
        Self::new(raw.into_params(), Digest::sha256(bytes))
    }

    /// Load through a manifest-verified artifact, which is the path a server should use.
    pub fn from_artifact(artifact: &VerifiedArtifact, release: ReleaseId) -> Result<Self, HsmmError> {
        if artifact.kind() != ArtifactKind::Hsmm {
            return Err(HsmmError::WrongKind);
        }
        let mut model = Self::from_json(artifact.as_bytes())?;
        if release.model_digest != *model.digest.as_bytes() {
            return Err(HsmmError::ReleaseMismatch);
        }
        model.release = release;
        Ok(model)
    }

    pub fn params(&self) -> &HsmmParams {
        &self.params
    }

    pub fn digest(&self) -> Digest {
        self.digest
    }

    pub fn release(&self) -> &ReleaseId {
        &self.release
    }

    pub fn state_count(&self) -> usize {
        self.params.states.len()
    }

    pub fn state(&self, index: usize) -> HiddenState {
        self.params.states[index]
    }

    pub fn class_of(&self, index: usize) -> StateClass {
        self.params.classes[index]
    }

    pub fn state_index(&self, state: HiddenState) -> Option<usize> {
        self.params.states.iter().position(|s| *s == state)
    }

    /// The longest duration any state can take, which is the lag a streaming window must carry.
    pub fn longest_duration(&self) -> usize {
        self.dur_min
            .iter()
            .zip(self.dur_len.iter())
            .map(|(min, len)| min + len - 1)
            .max()
            .unwrap_or(1)
    }

    /// The exact term counts a decode of `ticks` ticks runs, so a bound is a number and not a claim.
    pub fn complexity(&self, ticks: usize) -> HsmmComplexity {
        let k = self.state_count();
        let d = self.longest_duration();
        HsmmComplexity {
            ticks,
            states: k,
            max_duration: d,
            emission_terms: ticks * k,
            forward_terms: ticks * k * d,
            backward_terms: ticks * k * d,
            join_terms: ticks * k * k,
            marginal_terms: ticks * k * d,
        }
    }

    pub fn duration_probability(&self, state: usize, length: usize) -> f64 {
        match length.checked_sub(self.dur_min[state]) {
            Some(offset) if offset < self.dur_len[state] => self.log_dur[state][offset].exp(),
            _ => 0.0,
        }
    }

    pub fn emission_probability(&self, state: usize, observation: Observation) -> f64 {
        self.log_emit[state * self.buckets + observation.index()].exp()
    }

    pub fn transition_probability(&self, from: usize, to: usize) -> f64 {
        let value = self.log_trans[from * self.state_count() + to];
        if value == NEG {
            0.0
        } else {
            value.exp()
        }
    }

    pub fn start_probability(&self, state: usize) -> f64 {
        self.log_start[state].exp()
    }

    /// Viterbi path, sequence likelihood and smoothed occupancy, from one pass.
    pub fn decode(&self, ticks: &[Tick]) -> Result<HsmmDecode, HsmmError> {
        let dp = self.run(ticks, None)?;
        if dp.log_z == NEG {
            return Err(HsmmError::NoAdmissiblePath);
        }
        Ok(HsmmDecode {
            path: dp.viterbi(),
            classes: self.params.classes.clone(),
            log_likelihood: dp.log_z,
            occupancy: dp.occupancy(),
            ticks: ticks.len(),
        })
    }

    /// The most likely segmentation only.
    pub fn viterbi(&self, ticks: &[Tick]) -> Result<Vec<HsmmSegment>, HsmmError> {
        let dp = self.run(ticks, None)?;
        if dp.log_z == NEG {
            return Err(HsmmError::NoAdmissiblePath);
        }
        Ok(dp.viterbi())
    }

    pub fn log_likelihood(&self, ticks: &[Tick]) -> Result<f64, HsmmError> {
        let dp = self.run(ticks, None)?;
        if dp.log_z == NEG {
            return Err(HsmmError::NoAdmissiblePath);
        }
        Ok(dp.log_z)
    }

    /// Smoothed class masses for a window, including the `Unknown` share of unassignable ticks.
    pub fn masses(&self, ticks: &[Tick]) -> Result<MassBreakdown, HsmmError> {
        Ok(self.decode(ticks)?.masses())
    }

    /// The dynamic program, with an optional streaming carry.
    fn run(&self, ticks: &[Tick], carry: Option<&Carry>) -> Result<Dp, HsmmError> {
        let t = ticks.len();
        if t == 0 {
            return Err(HsmmError::Empty);
        }
        if t > MAX_SEQUENCE_TICKS {
            return Err(HsmmError::TooLong { limit: MAX_SEQUENCE_TICKS, found: t });
        }
        let k = self.state_count();
        let pre = carry.map_or(0, |carry| carry.history);
        if pre >= t {
            return Err(HsmmError::Empty);
        }
        let origin = carry.map_or(0, |carry| carry.base);
        let idx = |position: usize, state: usize| position * k + state;
        let cells = (t + 1) * k;

        let mut dp = Dp {
            k,
            t,
            origin,
            dur_min: self.dur_min.clone(),
            dur_len: self.dur_len.clone(),
            log_dur: self.log_dur.clone(),
            cum: vec![0.0f64; cells],
            bad: vec![0u32; cells],
            entry: vec![NEG; cells],
            entry_max: vec![NEG; cells],
            entry_prev: vec![NONE; cells],
            entry_src: vec![0u32; cells],
            alpha: vec![NEG; cells],
            psi: vec![NEG; cells],
            seg_start: vec![NONE; cells],
            beta: vec![NEG; cells],
            after: vec![NEG; cells],
            log_z: NEG,
            cover_end: 0,
            states: self.params.states.clone(),
            ticks: ticks.to_vec(),
        };

        // A segment's emission sum is one subtraction against a running prefix per state. A bucket the
        // state can never emit is kept out of the sum and counted instead, because subtracting two
        // minus-infinities is NaN and a zero probability is a wall, not a number.
        for (tick, observation) in ticks.iter().enumerate() {
            let bucket = observation.observation.index();
            for state in 0..k {
                let log_emit = self.log_emit[state * self.buckets + bucket];
                dp.cum[idx(tick + 1, state)] =
                    dp.cum[idx(tick, state)] + if log_emit == NEG { 0.0 } else { log_emit };
                dp.bad[idx(tick + 1, state)] =
                    dp.bad[idx(tick, state)] + u32::from(log_emit == NEG);
            }
        }

        // Ticks nothing may cover. A path has to leave them between boundaries, which is how an
        // unobserved gap keeps its time unassigned instead of becoming quiet thinking.
        let mut open_suffix = vec![false; t + 1];
        let mut any = false;
        for position in (0..=t).rev() {
            if position < t && ticks[position].assignable() {
                any = true;
            }
            open_suffix[position] = any;
        }
        dp.cover_end = (0..t)
            .rposition(|position| ticks[position].assignable())
            .map_or(0, |position| position + 1);

        match carry {
            Some(carry) => {
                for position in 0..=pre {
                    for state in 0..k {
                        let here = idx(position, state);
                        let cell = carry.cells[here];
                        dp.entry[here] = cell.entry;
                        dp.entry_max[here] = cell.entry_max;
                        dp.alpha[here] = cell.alpha;
                        dp.psi[here] = cell.psi;
                        dp.seg_start[here] = cell.seg_start;
                        dp.entry_src[here] = cell.entry_src;
                        dp.entry_prev[here] = cell.entry_prev;
                    }
                }
            }
            None => {
                for state in 0..k {
                    let here = idx(0, state);
                    dp.entry[here] = self.log_start[state];
                    dp.entry_max[here] = self.log_start[state];
                    dp.entry_src[here] = origin as u32;
                }
            }
        }

        // Forward: the best and the summed prefix whose last segment ends at `position`, then the entry
        // values for a segment that starts there.
        let mut wall = vec![0usize; k];
        for position in 1..=t {
            // A segment ending here covers `position - 1`, so that tick's mask bounds where it may start.
            for state in 0..k {
                if !ticks[position - 1].allows(self.params.states[state]) {
                    wall[state] = position;
                }
            }
            if position <= pre {
                continue;
            }
            for state in 0..k {
                let min = self.dur_min[state];
                let span = self.dur_len[state];
                let earliest = wall[state];
                let mut sum = NEG;
                let mut best = NEG;
                let mut best_from = 0usize;
                for offset in 0..span {
                    let length = min + offset;
                    let start = match position.checked_sub(length) {
                        Some(start) if start >= earliest => start,
                        // Longer segments start earlier, so past the wall none of them is admissible.
                        _ => break,
                    };
                    let duration = self.log_dur[state][offset];
                    if duration == NEG {
                        continue;
                    }
                    if dp.bad[idx(position, state)] != dp.bad[idx(start, state)] {
                        // Extending further back cannot drop the impossible tick.
                        break;
                    }
                    let emissions = dp.cum[idx(position, state)] - dp.cum[idx(start, state)];
                    let entry = dp.entry[idx(start, state)];
                    if entry != NEG {
                        sum = log_add(sum, entry + duration + emissions);
                    }
                    let entry_best = dp.entry_max[idx(start, state)];
                    if entry_best != NEG {
                        let value = entry_best + duration + emissions;
                        if value > best {
                            best = value;
                            best_from = start;
                        }
                    }
                }
                let here = idx(position, state);
                dp.alpha[here] = sum;
                dp.psi[here] = best;
                if best != NEG {
                    dp.seg_start[here] = (origin + best_from) as u32;
                }
            }

            // The segment before this one ended at `source`, or further back across a run of ticks that
            // nothing may cover.
            let mut source = position;
            while source > 0 && !ticks[source - 1].assignable() {
                source -= 1;
            }
            for state in 0..k {
                let here = idx(position, state);
                if source == 0 {
                    // No visible prefix: the sequence, or a gap the records cannot cross, starts here.
                    dp.entry[here] = self.log_start[state];
                    dp.entry_max[here] = self.log_start[state];
                    dp.entry_prev[here] = NONE;
                    dp.entry_src[here] = origin as u32;
                    continue;
                }
                let mut sum = NEG;
                let mut best = NEG;
                let mut best_previous = NONE;
                for previous in 0..k {
                    let edge = self.log_trans[previous * k + state];
                    if edge == NEG {
                        continue;
                    }
                    let reached = dp.alpha[idx(source, previous)];
                    if reached != NEG {
                        sum = log_add(sum, reached + edge);
                    }
                    let reached_best = dp.psi[idx(source, previous)];
                    if reached_best != NEG {
                        let candidate = reached_best + edge;
                        if candidate > best {
                            best = candidate;
                            best_previous = previous as u32;
                        }
                    }
                }
                dp.entry[here] = sum;
                dp.entry_max[here] = best;
                dp.entry_prev[here] = best_previous;
                dp.entry_src[here] = (origin + source) as u32;
            }
        }

        // Backward: the value of a suffix that begins with a segment of `state` at `position`, then the
        // value of leaving a segment of `state` at `position`.
        let mut next_block = vec![t; k];
        for position in (0..=t).rev() {
            if position < t {
                for state in 0..k {
                    if !ticks[position].allows(self.params.states[state]) {
                        next_block[state] = position;
                    }
                }
            }
            for state in 0..k {
                let min = self.dur_min[state];
                let span = self.dur_len[state];
                let limit = next_block[state];
                let mut total = NEG;
                for offset in 0..span {
                    let length = min + offset;
                    let end = match position.checked_add(length) {
                        Some(end) if end <= t && end <= limit => end,
                        // A longer segment would cover a tick this state may not claim.
                        _ => break,
                    };
                    let duration = self.log_dur[state][offset];
                    if duration == NEG {
                        continue;
                    }
                    let continuation = dp.after[idx(end, state)];
                    if continuation == NEG {
                        continue;
                    }
                    if dp.bad[idx(end, state)] != dp.bad[idx(position, state)] {
                        break;
                    }
                    let emissions = dp.cum[idx(end, state)] - dp.cum[idx(position, state)];
                    total = log_add(total, duration + emissions + continuation);
                }
                dp.beta[idx(position, state)] = total;
            }
            for state in 0..k {
                let here = idx(position, state);
                if !open_suffix[position] {
                    // Nothing is left to explain, so a segment may stop here.
                    dp.after[here] = 0.0;
                    continue;
                }
                let mut resume = position;
                while resume < t && !ticks[resume].assignable() {
                    resume += 1;
                }
                if resume >= t {
                    dp.after[here] = 0.0;
                    continue;
                }
                // A run of unassignable ticks is crossed without a state claim: the next segment starts
                // where the records resume.
                let mut total = NEG;
                for next in 0..k {
                    let edge = self.log_trans[state * k + next];
                    let value = dp.beta[idx(resume, next)];
                    if edge == NEG || value == NEG {
                        continue;
                    }
                    total = log_add(total, edge + value);
                }
                dp.after[here] = total;
            }
        }

        for state in 0..k {
            dp.log_z = log_add(dp.log_z, dp.alpha[idx(dp.cover_end, state)]);
        }
        if carry.is_some() {
            // A window's own likelihood is a conditional figure, and the stream does not report it.
            dp.log_z = NEG;
        }
        Ok(dp)
    }

    /// Draw a sequence from the model with a seeded generator. Tests use this to check that fitting
    /// recovers what generated it, and nothing else does.
    /// Simulate a sequence of at most `ticks` ticks. The sample ends on a state boundary, so it can come
    /// back up to one duration short: a run cut in half would be a sequence the model itself cannot
    /// generate, and a test that decoded one would be testing the tail of my sampler.
    pub fn sample(&self, rng: &mut ChaCha8Rng, ticks: usize) -> Vec<SampledTick> {
        let k = self.state_count();
        let mut out = Vec::with_capacity(ticks);
        let mut position = 0usize;
        let mut state = draw_from_log_row(&self.log_start, rng);
        while position < ticks {
            let remaining = ticks - position;
            let mut lengths: Vec<(usize, f64)> = Vec::with_capacity(self.dur_len[state]);
            for offset in 0..self.dur_len[state] {
                let log_p = self.log_dur[state][offset];
                if log_p != NEG {
                    lengths.push((self.dur_min[state] + offset, log_p));
                }
            }
            let length = draw_from_pairs(&lengths, rng);
            if length > remaining {
                break;
            }
            let row: Vec<f64> = (0..self.buckets)
                .map(|bucket| self.log_emit[state * self.buckets + bucket])
                .collect();
            for _ in 0..length {
                let bucket = draw_from_log_row(&row, rng);
                out.push(SampledTick { state, observation: Observation::ALL[bucket] });
            }
            position += length;
            if position >= ticks {
                break;
            }
            let mut edges: Vec<(usize, f64)> = Vec::with_capacity(k);
            for next in 0..k {
                let log_p = self.log_trans[state * k + next];
                if log_p != NEG {
                    edges.push((next, log_p));
                }
            }
            state = draw_from_pairs(&edges, rng);
        }
        out
    }

    /// One Baum-Welch expectation step: the likelihood of `sequences` and the sufficient counts.
    fn expectation(&self, sequences: &[Vec<Tick>]) -> Result<(f64, Counts), HsmmError> {
        let mut counts = Counts::new(self.state_count(), self.buckets, &self.dur_len, self.smoothing());
        let mut total = 0.0f64;
        for sequence in sequences {
            let dp = self.run(sequence, None)?;
            if dp.log_z == NEG {
                return Err(HsmmError::NoAdmissiblePath);
            }
            total += dp.log_z;
            counts.absorb(&dp, &self.log_start, &self.log_trans);
        }
        Ok((total, counts))
    }

    /// The smoothing floor this model was fitted with, carried in the release so a refit is reproducible.
    fn smoothing(&self) -> f64 {
        self.params
            .start
            .iter()
            .fold(f64::INFINITY, |top, value| top.min(*value))
            .max(MIN_SMOOTHING)
            .min(0.05)
    }

    /// One maximization step: renormalized parameters over exactly the edges, durations and buckets the
    /// current model admits. A fit never widens a constraint the release set.
    fn maximization(&self, counts: &Counts) -> Result<Hsmm, HsmmError> {
        let k = self.state_count();
        let smoothing = counts.smoothing;
        let mut params = self.params.clone();

        params.start = (0..k)
            .map(|state| counts.start[state] + smoothing)
            .collect::<Vec<f64>>();
        params.start = normalize_row(&params.start);

        for state in 0..k {
            params.durations[state].probabilities = normalize_row(
                &(0..self.dur_len[state])
                    .map(|offset| counts.durations[state][offset] + smoothing)
                    .collect::<Vec<f64>>(),
            );
            params.emissions[state] = normalize_row(
                &(0..self.buckets)
                    .map(|bucket| counts.emissions[state * self.buckets + bucket] + smoothing)
                    .collect::<Vec<f64>>(),
            );
        }

        let mut transitions = Vec::with_capacity(self.params.transitions.len());
        for edge in &self.params.transitions {
            let row_total: f64 = self
                .params
                .transitions
                .iter()
                .filter(|other| other.from == edge.from)
                .map(|other| counts.transitions[other.from * k + other.to] + smoothing)
                .sum();
            transitions.push(Transition {
                from: edge.from,
                to: edge.to,
                probability: (counts.transitions[edge.from * k + edge.to] + smoothing) / row_total,
            });
        }
        params.transitions = transitions;

        let digest = params.artifact_digest();
        Hsmm::new(params, digest)
    }

    /// Baum-Welch over unlabeled sequences: the refit model, and the likelihood at every round.
    pub fn fit(
        &self,
        sequences: &[Vec<Tick>],
        rounds: usize,
        tolerance: f64,
    ) -> Result<HsmmFit, HsmmError> {
        if sequences.is_empty() {
            return Err(HsmmError::Empty);
        }
        let rounds = rounds.clamp(1, MAX_EM_ROUNDS);
        let tolerance = tolerance.max(0.0);
        let mut model = self.clone();
        let mut trace: Vec<f64> = Vec::with_capacity(rounds + 1);
        let mut converged = false;
        for _ in 0..rounds {
            let (likelihood, counts) = model.expectation(sequences)?;
            trace.push(likelihood);
            if trace.len() >= 2 && trace[trace.len() - 1] - trace[trace.len() - 2] <= tolerance {
                converged = true;
                break;
            }
            model = model.maximization(&counts)?;
        }
        let (likelihood, _) = model.expectation(sequences)?;
        trace.push(likelihood);
        let rounds = trace.len().saturating_sub(1);
        Ok(HsmmFit { model, trace, converged, rounds })
    }

    /// The total likelihood of a set of sequences under this model.
    pub fn total_log_likelihood(&self, sequences: &[Vec<Tick>]) -> Result<f64, HsmmError> {
        let mut total = 0.0f64;
        for sequence in sequences {
            let dp = self.run(sequence, None)?;
            if dp.log_z == NEG {
                return Err(HsmmError::NoAdmissiblePath);
            }
            total += dp.log_z;
        }
        Ok(total)
    }

    /// A windowed decoder that carries the boundary state, so a long stretch of records need not be
    /// held in one buffer.
    ///
    /// The arithmetic across a seam is exact: a segment that starts before the edge keeps its real prefix
    /// score, so its duration is decided by the evidence and not by where the seam fell. What a window
    /// cannot do is undo a commitment, so the lag has to be chosen against the carry:
    ///
    /// - every segment a window can discover starts at or after its own base, because the chain is cut
    ///   there, and `base = edge - width + 1`;
    /// - a released segment ending at `p` is only final if no later window can discover a segment that
    ///   straddles `p`, so `p < base_next`, which with `fresh >= chunk` ticks per window means a lag of
    ///   at least `2 * longest_duration + 1` (a straddling segment starts within one duration of where
    ///   it ends, and the release point has to stay behind the reach of the next window's base);
    /// - a released segment must still be *reconstructible*, so its start, one duration further back,
    ///   has to lie inside the window: `width >= lag + chunk`.
    ///
    /// `width = lag + chunk` satisfies both, and the released bands then tile the timeline without
    /// gaps, one band of at least `chunk` ticks per window.
    pub fn stream(
        &self,
        tick_ms: i64,
        origin_ms: i64,
        chunk_ticks: usize,
    ) -> Result<HsmmStream, HsmmError> {
        if tick_ms <= 0 {
            return Err(HsmmError::Invalid("tick_ms must be positive"));
        }
        let dmax = self.longest_duration();
        let chunk = chunk_ticks.max(dmax + 1);
        let lag = 2 * dmax;
        Ok(HsmmStream {
            hsmm: self.clone(),
            tick_ms,
            origin_ms,
            chunk,
            dmax,
            lag,
            width: lag + chunk,
            pending: Vec::new(),
            history: Vec::new(),
            carry: None,
            fed: 0,
            decoded: 0,
            committed: 0,
            segments: Vec::new(),
            tail: None,
            windows: 0,
        })
    }
}

/// One tick of a simulated sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SampledTick {
    pub state: usize,
    pub observation: Observation,
}

/// The result of [`Hsmm::fit`].
#[derive(Clone, Debug)]
pub struct HsmmFit {
    pub model: Hsmm,
    /// The likelihood before each round, with the final model's likelihood last.
    pub trace: Vec<f64>,
    pub converged: bool,
    pub rounds: usize,
}

/// Sufficient statistics for one maximization step.
struct Counts {
    k: usize,
    buckets: usize,
    smoothing: f64,
    start: Vec<f64>,
    transitions: Vec<f64>,
    durations: Vec<Vec<f64>>,
    emissions: Vec<f64>,
}

impl Counts {
    fn new(k: usize, buckets: usize, dur_len: &[usize], smoothing: f64) -> Self {
        Counts {
            k,
            buckets,
            smoothing,
            start: vec![0.0; k],
            transitions: vec![0.0; k * k],
            durations: (0..k).map(|state| vec![0.0; dur_len[state]]).collect(),
            emissions: vec![0.0; k * buckets],
        }
    }

    /// Add one sequence's expected counts. Each term is read as a probability by dividing by the
    /// likelihood at once, so nothing can exceed one and no table needs a second pass.
    fn absorb(&mut self, dp: &Dp, log_start: &[f64], log_trans: &[f64]) {
        let k = self.k;
        let shift = -dp.log_z;
        let idx = |position: usize, state: usize| position * k + state;

        // The prior: only the first assignable position can have started the sequence.
        let mut resume = 0usize;
        while resume < dp.t && !dp.ticks[resume].assignable() {
            resume += 1;
        }
        for state in 0..k {
            let suffix = if resume >= dp.t { 0.0 } else { dp.beta[idx(resume, state)] };
            if suffix == NEG {
                continue;
            }
            self.start[state] += (log_start[state] + suffix + shift).exp();
        }

        // Transitions: a boundary pair joined by a listed edge, across any run of unassignable ticks.
        for position in 1..=dp.cover_end {
            let mut source = position;
            while source > 0 && !dp.ticks[source - 1].assignable() {
                source -= 1;
            }
            if source == 0 {
                continue;
            }
            for to in 0..k {
                let suffix = dp.beta[idx(position, to)];
                if suffix == NEG {
                    continue;
                }
                for from in 0..k {
                    let edge = log_trans[from * k + to];
                    let prefix = dp.alpha[idx(source, from)];
                    if edge == NEG || prefix == NEG {
                        continue;
                    }
                    self.transitions[from * k + to] += (prefix + edge + suffix + shift).exp();
                }
            }
        }

        // Durations and tick occupancy share one sweep: a segment contributes its length count and,
        // through a difference array, every tick it covered.
        for state in 0..k {
            let mut diff = vec![0.0f64; dp.t + 1];
            let mut next_block = dp.t;
            let min = dp.dur_min[state];
            let span = dp.dur_len[state];
            for position in (0..dp.t).rev() {
                if !dp.ticks[position].allows(dp.states[state]) {
                    next_block = position;
                }
                let entry = dp.entry[idx(position, state)];
                if entry != NEG {
                    for offset in 0..span {
                        let length = min + offset;
                        if position + length > next_block {
                            break;
                        }
                        if dp.bad[idx(position + length, state)] != dp.bad[idx(position, state)] {
                            break;
                        }
                        let duration = dp.log_dur[state][offset];
                        if duration == NEG {
                            continue;
                        }
                        let end = position + length;
                        let continuation = dp.after[idx(end, state)];
                        if continuation == NEG {
                            continue;
                        }
                        let weight = entry
                            + duration
                            + dp.cum[idx(end, state)]
                            - dp.cum[idx(position, state)]
                            + continuation
                            + shift;
                        if weight >= -745.0 {
                            let value = weight.exp();
                            self.durations[state][offset] += value;
                            diff[position] += value;
                            diff[end] -= value;
                        }
                    }
                }
            }
            let mut running = 0.0f64;
            for tick in 0..dp.t {
                running += diff[tick];
                let probability = running.clamp(0.0, 1.0);
                if probability > 0.0 {
                    self.emissions[state * self.buckets + dp.ticks[tick].observation.index()] +=
                        probability;
                }
            }
        }
    }
}

/// The dynamic program from one [`Hsmm::run`] call.
struct Dp {
    k: usize,
    t: usize,
    /// Absolute tick index of relative position 0.
    origin: usize,
    dur_min: Vec<usize>,
    dur_len: Vec<usize>,
    log_dur: Vec<Vec<f64>>,
    cum: Vec<f64>,
    /// `bad[t][k]`: how many ticks before `t` state `k` can never emit. A segment may not contain one.
    bad: Vec<u32>,
    /// `log P(prefix, a boundary here, the next segment is this state)`, summed over prefixes.
    entry: Vec<f64>,
    /// The same quantity under a max, which is what Viterbi walks.
    entry_max: Vec<f64>,
    entry_prev: Vec<u32>,
    entry_src: Vec<u32>,
    alpha: Vec<f64>,
    psi: Vec<f64>,
    seg_start: Vec<u32>,
    beta: Vec<f64>,
    after: Vec<f64>,
    log_z: f64,
    cover_end: usize,
    states: Vec<HiddenState>,
    ticks: Vec<Tick>,
}

impl Dp {
    fn idx(&self, position: usize, state: usize) -> usize {
        position * self.k + state
    }

    /// The end of the best chain: the window edge when a path can finish there, else the last position
    /// whose ticks something could cover.
    fn best_end(&self) -> Option<(usize, usize)> {
        for position in [self.t, self.cover_end].into_iter() {
            if let Some(state) = self.best_end_at(position) {
                return Some((position, state));
            }
        }
        None
    }

    /// The best state for a chain ending exactly at `position`.
    fn best_end_at(&self, position: usize) -> Option<usize> {
        let mut best: Option<(f64, usize)> = None;
        for state in 0..self.k {
            let value = self.psi[self.idx(position, state)];
            if value != NEG && best.map_or(true, |(top, _)| value > top) {
                best = Some((value, state));
            }
        }
        best.map(|(_, state)| state)
    }

    /// The Viterbi path: the best chain ending at the last position a path can reach.
    fn viterbi(&self) -> Vec<HsmmSegment> {
        match self.best_end() {
            Some((position, state)) => self.path_through(position, state),
            None => Vec::new(),
        }
    }

    /// The chain of segments ending at `position` in `state`. Tick coordinates are window-relative,
    /// which for a plain decode are the sequence coordinates.
    fn path_through(&self, position: usize, state: usize) -> Vec<HsmmSegment> {
        let mut path = Vec::new();
        let mut position = position;
        let mut state = state;
        loop {
            // A carried backtrace can point behind this window, which only happens for a segment the
            // commit lag has not reached. Clamping it to the window edge is enough: such a segment is
            // never released from here.
            let start = match self.seg_start[self.idx(position, state)] {
                NONE => break,
                absolute => (absolute as usize).saturating_sub(self.origin),
            };
            if start > position {
                break;
            }
            path.push(HsmmSegment { state, from_tick: start, to_tick: position });
            let previous = self.entry_prev[self.idx(start, state)];
            if previous == NONE {
                break;
            }
            position = (self.entry_src[self.idx(start, state)] as usize).saturating_sub(self.origin);
            state = previous as usize;
        }
        path.reverse();
        path
    }

    /// Smoothed occupancy, in the linear domain with the sequence likelihood divided out first, so every
    /// term is a probability and nothing can overflow. A weight under `exp(-745)` is a zero in `f64`
    /// anyway, so it is skipped rather than added.
    fn occupancy(&self) -> Vec<Vec<f64>> {
        let mut out = vec![vec![0.0f64; self.k]; self.t];
        if self.log_z == NEG {
            return out;
        }
        for state in 0..self.k {
            let mut diff = vec![0.0f64; self.t + 1];
            let mut next_block = self.t;
            let min = self.dur_min[state];
            let span = self.dur_len[state];
            for position in (0..self.t).rev() {
                if !self.ticks[position].allows(self.states[state]) {
                    next_block = position;
                }
                let entry = self.entry[self.idx(position, state)];
                if entry != NEG {
                    for offset in 0..span {
                        let length = min + offset;
                        if position + length > next_block {
                            break;
                        }
                        let duration = self.log_dur[state][offset];
                        if duration == NEG {
                            continue;
                        }
                        let end = position + length;
                        let continuation = self.after[self.idx(end, state)];
                        if continuation == NEG {
                            continue;
                        }
                        if self.bad[self.idx(end, state)] != self.bad[self.idx(position, state)] {
                            break;
                        }
                        let weight = entry
                            + duration
                            + self.cum[self.idx(end, state)]
                            - self.cum[self.idx(position, state)]
                            + continuation
                            - self.log_z;
                        if weight >= -745.0 {
                            let value = weight.exp();
                            diff[position] += value;
                            diff[end] -= value;
                        }
                    }
                }
            }
            let mut running = 0.0f64;
            for tick in 0..self.t {
                running += diff[tick];
                out[tick][state] = running.clamp(0.0, 1.0);
            }
        }
        out
    }
}

/// Divide with the quotient rounded up, for positive operands.
fn ceil_div(a: i64, b: i64) -> i64 {
    if b <= 0 || a <= 0 {
        return 0;
    }
    (a - 1) / b + 1
}

fn log_add(a: f64, b: f64) -> f64 {
    if a == NEG {
        return b;
    }
    if b == NEG {
        return a;
    }
    let top = a.max(b);
    top + ((a - top).exp() + (b - top).exp()).ln()
}

fn draw_from_log_row(row: &[f64], rng: &mut ChaCha8Rng) -> usize {
    let pairs: Vec<(usize, f64)> = row
        .iter()
        .enumerate()
        .filter(|(_, log_p)| **log_p != NEG)
        .map(|(index, log_p)| (index, *log_p))
        .collect();
    draw_from_pairs(&pairs, rng)
}

fn draw_from_pairs(items: &[(usize, f64)], rng: &mut ChaCha8Rng) -> usize {
    let total: f64 = items.iter().map(|(_, log_p)| log_p.exp()).sum();
    let target = (rng.next_u32() as f64 / u32::MAX as f64) * total;
    let mut running = 0.0f64;
    for (index, log_p) in items {
        running += log_p.exp();
        if target < running {
            return *index;
        }
    }
    items.last().map(|(index, _)| *index).unwrap_or(0)
}

/// One carried boundary cell: the value a segment has when it starts at that position, and the value of
/// the prefix that got there.
#[derive(Clone, Copy, Debug)]
struct Carried {
    entry: f64,
    entry_max: f64,
    alpha: f64,
    psi: f64,
    /// The backtrace, kept absolute so a chain can walk through the seam instead of stopping at it.
    seg_start: u32,
    entry_src: u32,
    entry_prev: u32,
}

/// The positions a window reaches back over: the DP values a later window needs to continue a segment
/// across the seam, plus the best path reconstructed so far at each of them.
#[derive(Clone, Debug)]
struct Carry {
    /// Absolute position of relative index 0.
    base: usize,
    /// How many leading ticks of the next window are history.
    history: usize,
    cells: Vec<Carried>,
}

/// A windowed decoder. Push ticks, and it returns the segments that just became final.
pub struct HsmmStream {
    hsmm: Hsmm,
    tick_ms: i64,
    origin_ms: i64,
    chunk: usize,
    dmax: usize,
    /// Ticks behind the window edge at which a segment is final.
    lag: usize,
    /// Positions the window reaches back over, including the seam itself. This is the lag plus one
    /// chunk, so the released band is exactly one chunk wide and the bands tile the timeline.
    width: usize,
    pending: Vec<Tick>,
    history: Vec<Tick>,
    carry: Option<Carry>,
    fed: usize,
    decoded: usize,
    committed: usize,
    segments: Vec<HsmmSegment>,
    /// The last window's best chain, so `finish` can release what the lag still holds.
    tail: Option<Vec<HsmmSegment>>,
    windows: usize,
}

impl HsmmStream {
    /// Feed ticks. Returns the segments that became final, in time order.
    pub fn push(&mut self, ticks: &[Tick]) -> Result<Vec<HsmmSegment>, HsmmError> {
        if self.fed + ticks.len() > MAX_STREAM_TICKS {
            return Err(HsmmError::Overflow);
        }
        self.pending.extend_from_slice(ticks);
        self.fed += ticks.len();
        let mut out = Vec::new();
        while self.pending.len() >= self.chunk {
            let fresh: Vec<Tick> = self.pending.drain(..self.chunk).collect();
            out.extend(self.commit(&fresh)?);
        }
        Ok(out)
    }

    /// End of the stream: the remaining ticks are decoded and everything they decided is released.
    pub fn finish(&mut self) -> Result<Vec<HsmmSegment>, HsmmError> {
        let fresh = std::mem::take(&mut self.pending);
        // A window needs one tick past the carry to decide anything, so an empty tail is released from
        // the last window that ran rather than from a zero-length one.
        let mut out = if fresh.is_empty() && self.carry.is_some() {
            Vec::new()
        } else {
            self.commit(&fresh)?
        };
        // Whatever the last window decided but the lag still held is final now.
        for segment in self.tail.iter().flatten() {
            if segment.from_tick >= self.committed && segment.to_tick > self.committed {
                self.committed = segment.to_tick;
                out.push(*segment);
                self.segments.push(*segment);
            }
        }
        out.sort_by_key(|segment| (segment.from_tick, segment.to_tick));
        Ok(out)
    }

    /// Decode one window and record the segments it made final.
    fn commit(&mut self, fresh: &[Tick]) -> Result<Vec<HsmmSegment>, HsmmError> {
        let released = self.decode_window(fresh)?;
        self.segments.extend(released.iter().copied());
        Ok(released)
    }

    fn decode_window(&mut self, fresh: &[Tick]) -> Result<Vec<HsmmSegment>, HsmmError> {
        if fresh.is_empty() && self.carry.is_none() {
            return Ok(Vec::new());
        }
        let mut window = self.history.clone();
        window.extend_from_slice(fresh);
        let edge = self.decoded + fresh.len();
        let base = edge - window.len();
        let carry = self.carry.as_ref().map(|carry| Carry {
            base,
            history: self.history.len(),
            cells: carry.cells.clone(),
        });
        let dp = self.hsmm.run(&window, carry.as_ref())?;
        self.windows += 1;
        self.decoded = edge;

        // The best chain this window can see, in absolute ticks. Its backtrace stops at the window base,
        // and the base always sits at or behind what is already committed, so the part beyond the
        // committed point is the whole truth about those ticks.
        let anchor = if (0..dp.k).any(|state| dp.psi[dp.idx(dp.t, state)] != NEG) {
            dp.t
        } else {
            dp.cover_end
        };
        let mut chain: Vec<HsmmSegment> = match dp.best_end_at(anchor) {
            Some(state) => dp
                .path_through(anchor, state)
                .into_iter()
                .filter(|segment| base + segment.to_tick > self.committed)
                .map(|segment| HsmmSegment {
                    state: segment.state,
                    from_tick: base + segment.from_tick,
                    to_tick: base + segment.to_tick,
                })
                .collect(),
            None => Vec::new(),
        };

        // Release every segment of that chain that the lag makes final, and keep the rest for later.
        let release_before = edge.saturating_sub(self.lag);
        let split = chain
            .iter()
            .take_while(|segment| segment.to_tick <= release_before)
            .count();
        let mut released = Vec::new();
        for segment in &chain[..split] {
            if segment.to_tick > self.committed {
                self.committed = segment.to_tick;
                self.segments.push(*segment);
                released.push(*segment);
            }
        }
        self.tail = Some(chain.split_off(split));

        // Carry the DP values for the positions a later window needs to continue a segment across the
        // seam, and the ticks that go with them.
        let from = edge.saturating_sub(self.width - 1).max(base);
        self.history = window[from - base..edge - base].to_vec();
        let mut cells = Vec::with_capacity((edge - from + 1) * dp.k);
        for position in from..=edge {
            let relative = position - base;
            for state in 0..dp.k {
                let here = relative * dp.k + state;
                cells.push(Carried {
                    entry: dp.entry[here],
                    entry_max: dp.entry_max[here],
                    alpha: dp.alpha[here],
                    psi: dp.psi[here],
                    seg_start: dp.seg_start[here],
                    entry_src: dp.entry_src[here],
                    entry_prev: dp.entry_prev[here],
                });
            }
        }
        self.carry = Some(Carry {
            base: from,
            history: edge - from,
            cells,
        });
        Ok(released)
    }

    /// Everything released so far, in absolute tick coordinates.
    pub fn segments(&self) -> &[HsmmSegment] {
        &self.segments
    }

    /// Class masses over the ticks the committed path covers, with the rest left unknown.
    pub fn masses(&self) -> MassBreakdown {
        let classes = self.hsmm.params().classes.clone();
        let mut values = [0.0f64; 6];
        let mut assigned = 0usize;
        for segment in &self.segments {
            values[classes[segment.state].index()] += segment.ticks() as f64;
            assigned += segment.ticks();
        }
        let total = self.committed.max(1) as f64;
        for value in values.iter_mut() {
            *value /= total;
        }
        let rest = 1.0 - assigned as f64 / total;
        if rest > 0.0 {
            values[StateClass::Unknown.index()] += rest;
        }
        MassBreakdown::new(values)
    }

    pub fn path_intervals(&self) -> Vec<(StateClass, Interval)> {
        let classes = self.hsmm.params().classes.clone();
        self.segments
            .iter()
            .filter_map(|segment| {
                segment
                    .interval(self.origin_ms, self.tick_ms)
                    .map(|interval| (classes[segment.state], interval))
            })
            .collect()
    }

    /// Milliseconds of released path per state.
    pub fn state_milliseconds(&self) -> Vec<i64> {
        let mut out = vec![0i64; self.hsmm.state_count()];
        for segment in &self.segments {
            out[segment.state] += segment.ticks() as i64 * self.tick_ms;
        }
        out
    }

    pub fn ticks_fed(&self) -> usize {
        self.fed
    }

    pub fn windows(&self) -> usize {
        self.windows
    }
}

/// Artifact shape, kept separate so the schema name is refused before anything else is read.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
struct RawHsmm {
    schema: String,
    schema_version: u32,
    feature_schema_version: u32,
    states: Vec<HiddenState>,
    classes: Vec<StateClass>,
    start: Vec<f64>,
    transitions: Vec<Transition>,
    durations: Vec<DurationModel>,
    emissions: Vec<Vec<f64>>,
}

impl RawHsmm {
    fn into_params(self) -> HsmmParams {
        HsmmParams {
            schema_version: self.schema_version,
            feature_schema_version: self.feature_schema_version,
            states: self.states,
            classes: self.classes,
            start: self.start,
            transitions: self.transitions,
            durations: self.durations,
            emissions: self.emissions,
        }
    }
}

/// One tick of an annotated interval, for supervised fitting. The state is named rather than numbered,
/// because a release's state list is a subset of the vocabulary and its order is its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LabeledTick {
    pub state: HiddenState,
    pub observation: Observation,
}

impl LabeledTick {
    pub fn new(state: HiddenState, observation: Observation) -> Self {
        LabeledTick { state, observation }
    }
}

/// Fit counts from annotated ticks. Adjacent ticks in one state are a single segment, so a transition is
/// counted only where a label changes: an annotated run says nothing about a boundary inside it, and a
/// self-transition the labels never showed stays at its smoothed weight rather than being invented.
///
/// Duration support widens to cover the runs the labels showed, up to [`MAX_DURATION`], so a fit cannot
/// silently lose a long state. Edge structure comes from the skeleton and never grows: a constraint the
/// release set is not the data's to lift.
pub fn fit_supervised(
    skeleton: &HsmmParams,
    sequences: &[Vec<LabeledTick>],
    smoothing: f64,
) -> Result<Hsmm, HsmmError> {
    let k = skeleton.states.len();
    if k < MIN_STATES || k > MAX_STATES {
        return Err(HsmmError::Invalid("state count is outside 2..=12"));
    }
    if sequences.is_empty() {
        return Err(HsmmError::Empty);
    }
    let buckets = Observation::ALL.len();
    let smoothing = smoothing.max(MIN_SMOOTHING);

    let mut start = vec![0.0f64; k];
    let mut transitions = vec![0.0f64; k * k];
    let mut emissions = vec![0.0f64; k * buckets];
    let mut longest: Vec<usize> = vec![1usize; k];
    let mut durations: Vec<Vec<f64>> = (0..k).map(|_| vec![0.0f64; MAX_DURATION]).collect();

    for sequence in sequences {
        if sequence.is_empty() {
            return Err(HsmmError::Empty);
        }
        let mut run_state: Option<usize> = None;
        let mut run_from = 0usize;
        for (position, tick) in sequence.iter().enumerate() {
            let Some(label) = skeleton.states.iter().position(|state| *state == tick.state) else {
                return Err(HsmmError::Invalid("a label names a state the skeleton does not have"));
            };
            emissions[label * buckets + tick.observation.index()] += 1.0;
            match run_state {
                Some(state) if state == label => {}
                Some(state) => {
                    let length = position - run_from;
                    longest[state] = longest[state].max(length);
                    durations[state][length - 1] += 1.0;
                    transitions[state * k + label] += 1.0;
                    run_from = position;
                    run_state = Some(label);
                }
                None => {
                    run_state = Some(label);
                    run_from = position;
                    start[label] += 1.0;
                }
            }
        }
        if let Some(state) = run_state {
            let length = sequence.len() - run_from;
            longest[state] = longest[state].max(length);
            durations[state][length - 1] += 1.0;
        }
    }

    let mut params = skeleton.clone();
    for state in 0..k {
        let support = skeleton.durations[state].probabilities.len().max(longest[state]);
        if support > MAX_DURATION {
            return Err(HsmmError::Invalid("a labeled run is longer than the duration cap"));
        }
        let row: Vec<f64> = (0..support)
            .map(|offset| durations[state][offset] + smoothing)
            .collect();
        params.durations[state] = DurationModel::new(
            skeleton.durations[state].min_ticks.max(1),
            normalize_row(&row),
        );
        let row: Vec<f64> = (0..buckets)
            .map(|bucket| emissions[state * buckets + bucket] + smoothing)
            .collect();
        params.emissions[state] = normalize_row(&row);
    }
    params.start = normalize_row(&start.iter().map(|c| c + smoothing).collect::<Vec<f64>>());

    let mut fitted = Vec::with_capacity(skeleton.transitions.len());
    for edge in &skeleton.transitions {
        let row_total: f64 = skeleton
            .transitions
            .iter()
            .filter(|other| other.from == edge.from)
            .map(|other| transitions[other.from * k + other.to] + smoothing)
            .sum();
        fitted.push(Transition {
            from: edge.from,
            to: edge.to,
            probability: (transitions[edge.from * k + edge.to] + smoothing) / row_total,
        });
    }
    params.transitions = fitted;

    let digest = params.artifact_digest();
    Hsmm::new(params, digest)
}

/// An HSMM standing in for a segment model, so a temporal release can go through
/// [`crate::model::Estimator`].
///
/// A segment carries aggregates rather than a tick series, so this derives one: one tick per `tick_ms`, a
/// bucket read off the feature vector, and the missing ticks spread evenly. The count of gaps is measured
/// and the placement is not, so a caller who knows where the gaps were should build [`Tick`]s and call
/// [`Hsmm::decode`] instead. The gate flags are not derived: a known absence masks every state but `away`
/// out, and an unrelated-focus interval masks every state but `unrelated` out.
pub struct HsmmSegmentModel<'h> {
    hsmm: &'h Hsmm,
    tick_ms: i64,
    required: Vec<Feature>,
}

impl<'h> HsmmSegmentModel<'h> {
    pub const DEFAULT_TICK_MS: i64 = 1_000;

    pub fn new(hsmm: &'h Hsmm) -> Self {
        Self::with_tick_ms(hsmm, Self::DEFAULT_TICK_MS)
    }

    pub fn with_tick_ms(hsmm: &'h Hsmm, tick_ms: i64) -> Self {
        HsmmSegmentModel { hsmm, tick_ms: tick_ms.max(1), required: Vec::new() }
    }

    pub fn hsmm(&self) -> &Hsmm {
        self.hsmm
    }

    /// The derived tick series, exposed because a caller may want to see what it asked the model.
    pub fn ticks_for(&self, input: &SegmentInput) -> Vec<Tick> {
        let duration = input.duration_ms().max(1);
        let tick_ms = self
            .tick_ms
            .max(ceil_div(duration, MAX_SEQUENCE_TICKS as i64).max(1));
        let count = ceil_div(duration, tick_ms).clamp(1, MAX_SEQUENCE_TICKS as i64) as usize;

        let mask = if input.gates.known_absent && !input.gates.remote_activity_linked {
            state_bit(HiddenState::Away)
        } else if input.gates.other_project_active {
            state_bit(HiddenState::Unrelated)
        } else {
            mask_all()
        };
        let bucket = observation_of(input);

        let observed_ticks = (input.observed_ms() / tick_ms).clamp(0, count as i64) as usize;
        let gap_ticks = count - observed_ticks;
        let mut ticks = vec![Tick { observation: bucket, allowed: mask }; count];
        for index in 0..gap_ticks {
            let at = (index + 1) * count / (gap_ticks + 1);
            ticks[at.min(count - 1)] = Tick::unobserved();
        }
        ticks
    }
}

/// The single bucket a segment's features describe.
fn observation_of(input: &SegmentInput) -> Observation {
    let features = &input.features;
    let active = features.value(Feature::HumanActiveMs).unwrap_or(0.0);
    if input.gates.remote_activity_linked && active <= 0.0 {
        return Observation::Remote;
    }
    if features.value(Feature::AgentRunActive).unwrap_or(0.0) >= 0.5 {
        return Observation::Agent;
    }
    if features.value(Feature::HumanActiveMs).is_none() {
        return Observation::Unobserved;
    }
    let ratio = (active / input.duration_ms().max(1) as f64).clamp(0.0, 1.0);
    let edits = features.value(Feature::HumanEditCount).unwrap_or(0.0);
    if ratio <= 0.0 && edits <= 0.0 {
        Observation::Idle
    } else if edits <= 0.0 || ratio < 0.25 {
        Observation::Light
    } else if ratio < 0.6 {
        Observation::Active
    } else {
        Observation::Intense
    }
}

impl InferenceModel for HsmmSegmentModel<'_> {
    fn release(&self) -> &ReleaseId {
        self.hsmm.release()
    }

    fn feature_schema_version(&self) -> u32 {
        self.hsmm.params().feature_schema_version
    }

    fn required_features(&self) -> &[Feature] {
        &self.required
    }

    fn predict(&self, input: &SegmentInput) -> Result<MassBreakdown, InferenceError> {
        let ticks = self.ticks_for(input);
        self.hsmm
            .decode(&ticks)
            .map(|decode| decode.masses())
            .map_err(|_| InferenceError::Unavailable)
    }
}

/// A seeded generator, so a simulation is reproducible from one number.
pub fn seeded_rng(seed: u64) -> ChaCha8Rng {
    // A u64 is shorter than a ChaCha seed, so stretch it with a fixed mixing step rather than
    // padding with zeroes, which would make nearby seeds share most of their state.
    let mut bytes = [0u8; 32];
    for (round, chunk) in bytes.chunks_mut(8).enumerate() {
        let mut x = seed
            .rotate_left(17)
            .wrapping_add((round as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
        x ^= x >> 29;
        x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x ^= x >> 32;
        chunk.copy_from_slice(&x.to_le_bytes());
    }
    ChaCha8Rng::from_seed(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::release::{ArtifactError, ReleaseManifest};
    use crate::segment::FEATURE_SCHEMA_VERSION;

    /// Emission weights over the buckets a state can produce. `Hsmm::new` renormalizes the row, so a
    /// test can write relative weights instead of computing a partition function by hand.
    fn emit(rows: &[(Observation, f64)]) -> Vec<f64> {
        let mut row = vec![0.0f64; Observation::ALL.len()];
        for (observation, weight) in rows {
            row[observation.index()] = *weight;
        }
        row
    }

    fn edge(from: usize, to: usize, probability: f64) -> Transition {
        Transition { from, to, probability }
    }

    fn seg(state: usize, from_tick: usize, to_tick: usize) -> HsmmSegment {
        HsmmSegment { state, from_tick, to_tick }
    }

    /// Two states, duration one or two, and emissions that identify the state outright, so a three tick
    /// window has exactly one admissible path and its likelihood can be written down.
    fn tiny() -> Hsmm {
        let params = HsmmParams {
            schema_version: HsmmParams::SCHEMA_VERSION,
            feature_schema_version: FEATURE_SCHEMA_VERSION,
            states: vec![HiddenState::DeepBuild, HiddenState::AgentWait],
            classes: vec![StateClass::EligibleHuman, StateClass::EligibleDelegated],
            start: vec![0.5, 0.5],
            transitions: vec![edge(0, 1, 1.0), edge(1, 1, 1.0)],
            durations: vec![
                DurationModel::new(1, vec![0.5, 0.5]),
                DurationModel::new(1, vec![0.5, 0.5]),
            ],
            emissions: vec![
                emit(&[(Observation::Intense, 1.0)]),
                emit(&[(Observation::Agent, 1.0)]),
            ],
        };
        let digest = params.artifact_digest();
        Hsmm::new(params, digest).expect("tiny model")
    }

    #[test]
    fn a_tiny_model_decodes_the_hand_computed_path() {
        let model = tiny();
        let ticks = vec![
            Tick::observed(Observation::Intense),
            Tick::observed(Observation::Agent),
            Tick::observed(Observation::Agent),
        ];
        let decode = model.decode(&ticks).unwrap();

        // The only route: one tick of deep_build, then a two tick agent_wait.
        assert_eq!(decode.path, vec![seg(0, 0, 1), seg(1, 1, 3)]);
        // Two routes cover the window: 0.5 start * 0.5 duration * 1.0 edge * 0.5 duration = 0.125 for a
        // two tick agent_wait, and 0.0625 for two one tick segments. Total 0.1875.
        assert!(
            (decode.log_likelihood - 0.1875f64.ln()).abs() < 1e-12,
            "likelihood {}",
            decode.log_likelihood
        );
        for (tick, state) in [(0usize, 0usize), (1, 1), (2, 1)] {
            assert!(
                (decode.occupancy[tick][state] - 1.0).abs() < 1e-9,
                "tick {tick} was not settled: {:?}",
                decode.occupancy[tick]
            );
        }

        let masses = decode.masses();
        assert!((masses.get(StateClass::EligibleHuman) - 1.0 / 3.0).abs() < 1e-12);
        assert!((masses.get(StateClass::EligibleDelegated) - 2.0 / 3.0).abs() < 1e-12);
        assert!(masses.get(StateClass::Unknown) < 1e-12);
        assert_eq!(model.state_count(), 2);
        assert_eq!(model.duration_probability(0, 2), 0.5);
        assert_eq!(model.duration_probability(0, 3), 0.0, "past the support");
        assert_eq!(model.transition_probability(1, 0), 0.0, "an unlisted edge");
    }

    /// Sum every segmentation and every state sequence directly. This is the definition the dynamic
    /// program computes, and at five ticks the enumeration is small enough to write out.
    fn brute_force(model: &Hsmm, ticks: &[Tick]) -> f64 {
        enumerate(model, ticks, 0, None, 1.0)
    }

    fn enumerate(
        model: &Hsmm,
        ticks: &[Tick],
        position: usize,
        previous: Option<usize>,
        running: f64,
    ) -> f64 {
        if position == ticks.len() {
            return running;
        }
        let mut total = 0.0f64;
        for state in 0..model.state_count() {
            let weight = match previous {
                None => model.start_probability(state),
                Some(from) => model.transition_probability(from, state),
            };
            if weight <= 0.0 {
                continue;
            }
            let mut emissions = 1.0f64;
            for length in 1..=model.longest_duration() {
                let end = position + length;
                if end > ticks.len() {
                    break;
                }
                let tick = ticks[end - 1];
                if !tick.allows(model.state(state)) {
                    break;
                }
                emissions *= model.emission_probability(state, tick.observation);
                let duration = model.duration_probability(state, length);
                if duration <= 0.0 || emissions <= 0.0 {
                    continue;
                }
                total += enumerate(
                    model,
                    ticks,
                    end,
                    Some(state),
                    running * weight * duration * emissions,
                );
            }
        }
        total
    }

    #[test]
    fn the_forward_sum_matches_a_brute_force_enumeration() {
        let model = {
            let params = HsmmParams {
                schema_version: HsmmParams::SCHEMA_VERSION,
                feature_schema_version: FEATURE_SCHEMA_VERSION,
                states: vec![
                    HiddenState::DeepBuild,
                    HiddenState::Reading,
                    HiddenState::AgentWait,
                ],
                classes: vec![
                    StateClass::EligibleHuman,
                    StateClass::EligibleHuman,
                    StateClass::EligibleDelegated,
                ],
                start: vec![1.0, 1.0, 1.0],
                transitions: vec![
                    edge(0, 0, 1.0),
                    edge(0, 1, 1.0),
                    edge(0, 2, 1.0),
                    edge(1, 0, 1.0),
                    edge(1, 1, 1.0),
                    edge(1, 2, 1.0),
                    edge(2, 0, 1.0),
                    edge(2, 1, 1.0),
                    edge(2, 2, 1.0),
                ],
                durations: vec![
                    DurationModel::new(1, vec![3.0, 1.0]),
                    DurationModel::new(1, vec![1.0, 1.0, 1.0]),
                    DurationModel::new(2, vec![1.0, 2.0]),
                ],
                emissions: vec![
                    emit(&[
                        (Observation::Intense, 4.0),
                        (Observation::Active, 2.0),
                        (Observation::Light, 1.0),
                    ]),
                    emit(&[
                        (Observation::Light, 3.0),
                        (Observation::Idle, 1.0),
                        (Observation::Active, 1.0),
                    ]),
                    emit(&[(Observation::Agent, 5.0), (Observation::Idle, 1.0)]),
                ],
            };
            let digest = params.artifact_digest();
            Hsmm::new(params, digest).unwrap()
        };
        let ticks = vec![
            Tick::observed(Observation::Intense),
            Tick::observed(Observation::Light),
            Tick::observed(Observation::Agent),
            Tick::observed(Observation::Agent),
            Tick::observed(Observation::Idle),
        ];
        let exact = model.log_likelihood(&ticks).unwrap().exp();
        let counted = brute_force(&model, &ticks);
        assert!(counted > 0.0, "the enumeration found no path");
        assert!(
            (exact - counted).abs() <= exact.abs() * 1e-12 + 1e-15,
            "dp {exact} vs enumeration {counted}"
        );
        // A sequence nothing can explain has no likelihood rather than a small one.
        let stuck = vec![Tick { observation: Observation::Intense, allowed: 0 }];
        assert_eq!(model.log_likelihood(&stuck).unwrap_err(), HsmmError::NoAdmissiblePath);
    }

    #[test]
    fn an_unobserved_gap_stays_unassigned_instead_of_becoming_quiet() {
        let model = tiny();
        let mut ticks = vec![Tick::observed(Observation::Intense)];
        ticks.extend(std::iter::repeat_n(Tick::unobserved(), 3));
        ticks.extend(std::iter::repeat_n(Tick::observed(Observation::Agent), 2));
        let decode = model.decode(&ticks).unwrap();

        assert_eq!(decode.ticks, 6);
        assert_eq!(decode.assigned_ticks(), 3, "the gap got invented time");
        assert!(
            decode.assigned_ticks() < 6,
            "the gap was invented time: {:?}",
            decode.path
        );
        for segment in &decode.path {
            for tick in segment.from_tick..segment.to_tick {
                assert!(ticks[tick].assignable(), "a segment covers tick {tick}");
            }
        }
        // The three unwatched ticks are neither presence nor absence.
        let masses = decode.masses();
        assert!(
            (masses.get(StateClass::Unknown) - 0.5).abs() < 1e-12,
            "half the window was unwatched: {masses:?}"
        );
        assert!(masses.get(StateClass::Absence) < 1e-12, "a gap became away");
        for tick in 1..4 {
            assert!(decode.occupancy[tick].iter().sum::<f64>() < 1e-12);
        }
        assert!((decode.log_likelihood - 0.1875f64.ln()).abs() < 1e-12);
    }

    #[test]
    fn a_hard_mask_splits_the_sequence_and_no_path_bridges_it() {
        // A known lock: only `away` may cover the middle of the window.
        let params = HsmmParams {
            schema_version: HsmmParams::SCHEMA_VERSION,
            feature_schema_version: FEATURE_SCHEMA_VERSION,
            states: vec![HiddenState::DeepBuild, HiddenState::Away],
            classes: vec![StateClass::EligibleHuman, StateClass::Absence],
            start: vec![1.0, 1.0],
            transitions: vec![edge(0, 0, 1.0), edge(0, 1, 1.0), edge(1, 0, 1.0), edge(1, 1, 1.0)],
            durations: vec![
                DurationModel::new(1, vec![1.0; 4]),
                DurationModel::new(1, vec![1.0; 4]),
            ],
            emissions: vec![
                emit(&[
                    (Observation::Intense, 6.0),
                    (Observation::Idle, 1.0),
                    (Observation::Unobserved, 1.0),
                ]),
                emit(&[
                    (Observation::Idle, 6.0),
                    (Observation::Unobserved, 6.0),
                    (Observation::Intense, 1.0),
                ]),
            ],
        };
        let digest = params.artifact_digest();
        let model = Hsmm::new(params, digest).unwrap();

        let only_away = state_bits(&[HiddenState::Away]);
        let only_build = state_bits(&[HiddenState::DeepBuild]);
        let ticks = vec![
            Tick::observed(Observation::Intense),
            Tick { observation: Observation::Intense, allowed: only_build },
            Tick { observation: Observation::Idle, allowed: only_away },
            Tick { observation: Observation::Idle, allowed: only_away },
            Tick { observation: Observation::Idle, allowed: only_away },
            Tick::observed(Observation::Intense),
        ];
        let decode = model.decode(&ticks).unwrap();
        for segment in &decode.path {
            let state = model.state(segment.state);
            for tick in segment.from_tick..segment.to_tick {
                assert!(ticks[tick].allows(state), "{state:?} covers a masked tick");
            }
        }
        // The three locked ticks are absence, and no build segment runs across them.
        assert_eq!(decode.state_ticks()[1], 3);
        let masses = decode.masses();
        assert!((masses.get(StateClass::Absence) - 0.5).abs() < 0.25, "{masses:?}");
        assert!(decode.path.iter().all(|s| s.to_tick - s.from_tick <= 4));

        // A tick that only a state this model does not have could cover leaves nothing to say.
        let blocked = vec![
            Tick::observed(Observation::Intense),
            Tick { observation: Observation::Intense, allowed: state_bits(&[HiddenState::Reading]) },
        ];
        assert_eq!(model.decode(&blocked).unwrap_err(), HsmmError::NoAdmissiblePath);
    }

    #[test]
    fn supervised_counts_are_the_fractions_you_would_count_by_hand() {
        use HiddenState::*;
        let skeleton = HsmmParams::skeleton(
            &[DeepBuild, Reading, AgentWait],
            &[
                (DeepBuild, DeepBuild),
                (DeepBuild, Reading),
                (DeepBuild, AgentWait),
                (Reading, DeepBuild),
                (Reading, AgentWait),
                (AgentWait, DeepBuild),
            ],
            4,
        );
        // Four labeled sequences, nine runs in total.
        let sequences = vec![
            vec![
                LabeledTick::new(DeepBuild, Observation::Intense),
                LabeledTick::new(DeepBuild, Observation::Intense),
                LabeledTick::new(Reading, Observation::Light),
                LabeledTick::new(DeepBuild, Observation::Active),
            ],
            vec![
                LabeledTick::new(DeepBuild, Observation::Active),
                LabeledTick::new(AgentWait, Observation::Agent),
                LabeledTick::new(AgentWait, Observation::Agent),
            ],
            vec![
                LabeledTick::new(Reading, Observation::Light),
                LabeledTick::new(Reading, Observation::Light),
                LabeledTick::new(DeepBuild, Observation::Intense),
            ],
            vec![LabeledTick::new(DeepBuild, Observation::Intense)],
        ];
        let model = fit_supervised(&skeleton, &sequences, MIN_SMOOTHING).unwrap();
        let k = model.state_count();
        let build = model.state_index(DeepBuild).unwrap();
        let reading = model.state_index(Reading).unwrap();
        let agent = model.state_index(AgentWait).unwrap();
        assert_eq!(k, 3);

        // Starts: deep_build four times, reading once, agent_wait never.
        // Three of the four sequences start in deep build, one in reading.
        assert!((model.start_probability(build) - 0.75).abs() < 1e-5, "{:?}", model.log_start);
        assert!((model.start_probability(reading) - 0.25).abs() < 1e-5);
        assert!(model.start_probability(agent) < 1e-6);

        // Deep build runs: 2, 1, 1, 1 ticks long.
        // Deep build runs are 2, 1, 1 and 1 ticks long.
        assert!((model.duration_probability(build, 1) - 0.8).abs() < 1e-5);
        assert!((model.duration_probability(build, 2) - 0.2).abs() < 1e-5);
        assert!(model.duration_probability(build, 4) < 1e-5, "a length the labels never showed");
        // Reading runs: 1 and 2. Agent wait: one run of 2.
        assert!((model.duration_probability(reading, 1) - 0.5).abs() < 1e-5);
        assert!((model.duration_probability(agent, 2) - 1.0).abs() < 1e-5);

        // Two boundaries leave deep build: one to reading, one to agent_wait.
        assert!((model.transition_probability(build, agent) - 0.5).abs() < 1e-5);
        assert!((model.transition_probability(build, reading) - 0.5).abs() < 1e-5);
        // Reading never leaves to itself in the labels, and the skeleton has no such edge anyway.
        assert_eq!(model.transition_probability(reading, reading), 0.0);
        // No label ever leaves agent wait, so that row keeps the skeleton's structure rather than
        // inventing a boundary the annotations did not show.
        assert!((model.transition_probability(agent, build) - 1.0).abs() < 1e-5);
        assert!(model.transition_probability(agent, agent) < 1e-5);

        // Deep build saw intense on four of its six ticks.
        assert!((model.emission_probability(build, Observation::Intense) - 2.0 / 3.0).abs() < 1e-5);
        assert!((model.emission_probability(build, Observation::Active) - 1.0 / 3.0).abs() < 1e-5);
        // A bucket the labels never showed still carries the Laplace floor, which is why these
        // comparisons use a tolerance rather than equality.
        assert!(model.emission_probability(build, Observation::Agent) < 1e-5);
        assert!((model.emission_probability(agent, Observation::Agent) - 1.0).abs() < 1e-5);
        assert!((model.emission_probability(reading, Observation::Light) - 1.0).abs() < 1e-5);
    }

    /// A model whose states are separable by observation and whose durations are clearly different, so
    /// that recovery of the parameters is a claim a test can check.
    fn generator() -> Hsmm {
        let params = HsmmParams {
            schema_version: HsmmParams::SCHEMA_VERSION,
            feature_schema_version: FEATURE_SCHEMA_VERSION,
            states: vec![
                HiddenState::Reflecting,
                HiddenState::DeepBuild,
                HiddenState::AgentWait,
            ],
            classes: vec![
                StateClass::EligibleHuman,
                StateClass::EligibleHuman,
                StateClass::EligibleDelegated,
            ],
            start: vec![1.0, 1.0, 1.0],
            transitions: vec![
                edge(0, 0, 1.0),
                edge(0, 1, 1.0),
                edge(1, 1, 1.0),
                edge(1, 2, 1.0),
                edge(2, 0, 1.0),
            ],
            durations: vec![
                DurationModel::new(4, vec![1.0, 1.0, 1.0, 1.0, 1.0, 1.0]),
                DurationModel::new(2, vec![1.0, 1.0, 1.0, 1.0]),
                DurationModel::new(1, vec![1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0]),
            ],
            emissions: vec![
                emit(&[(Observation::Idle, 19.0), (Observation::Light, 1.0)]),
                emit(&[(Observation::Intense, 19.0), (Observation::Active, 1.0)]),
                emit(&[(Observation::Agent, 19.0), (Observation::Idle, 1.0)]),
            ],
        };
        let digest = params.artifact_digest();
        Hsmm::new(params, digest).expect("generator")
    }

    #[test]
    fn baum_welch_recovers_parameters_from_seeded_sequences() {
        let truth = generator();
        let mut rng = seeded_rng(0x5eed_2026_1206);
        let mut sequences: Vec<Vec<Tick>> = Vec::new();
        let mut labeled: Vec<Vec<SampledTick>> = Vec::new();
        for _ in 0..12 {
            let sampled = truth.sample(&mut rng, 240);
            labeled.push(sampled.clone());
            sequences.push(
                sampled.iter().map(|tick| Tick::observed(tick.observation)).collect(),
            );
        }

        // Fitting starts from the same structure with every table flattened, so nothing is given away
        // except which states and edges exist.
        let mut flat = truth.params().clone();
        flat.start = vec![1.0; 3];
        for edge in flat.transitions.iter_mut() {
            edge.probability = 1.0;
        }
        for model in flat.durations.iter_mut() {
            model.probabilities = vec![1.0; model.probabilities.len()];
        }
        for row in flat.emissions.iter_mut() {
            *row = vec![1.0; row.len()];
        }
        let digest = flat.artifact_digest();
        let start = Hsmm::new(flat, digest).unwrap();

        let fit = start.fit(&sequences, 60, 1e-6).unwrap();
        let found = &fit.model;
        assert!(fit.trace.windows(2).all(|w| w[1] >= w[0] - 1e-9), "EM went backwards: {:?}", fit.trace);

        // Duration means: 7, 4, 4.5 for the three states.
        let means = |model: &Hsmm| -> Vec<f64> {
            (0..model.state_count())
                .map(|state| model.params().durations[state].mean())
                .collect()
        };
        let truth_means = means(&truth);
        let found_means = means(found);
        for state in 0..3 {
            assert!(
                (truth_means[state] - found_means[state]).abs() < 1.5,
                "state {state}: {:?} vs {:?}",
                truth_means,
                found_means
            );
        }

        // The emission rows are the clearest signal: each state prefers its own bucket.
        for state in 0..3 {
            let preferred = match state {
                0 => Observation::Idle,
                1 => Observation::Intense,
                _ => Observation::Agent,
            };
            assert!(
                found.emission_probability(state, preferred) > 0.7,
                "state {state} lost its own observation: {:?}",
                (0..Observation::ALL.len())
                    .map(|bucket| found.emission_probability(state, Observation::ALL[bucket]))
                    .collect::<Vec<f64>>()
            );
        }

        // Held in sequence order, the decoded path matches the labels most of the time.
        let mut hits = 0usize;
        let mut total = 0usize;
        for (sequence, truth_ticks) in sequences.iter().zip(labeled.iter()) {
            let path = found.viterbi(sequence).unwrap();
            for segment in &path {
                let expected = truth_ticks[segment.from_tick].state;
                if expected == segment.state {
                    hits += segment.ticks();
                }
                total += segment.ticks();
            }
        }
        let accuracy = hits as f64 / total as f64;
        assert!(accuracy > 0.8, "path accuracy {accuracy}");

        // The likelihood of the training set improves, which is all EM promises.
        assert!(
            fit.trace[fit.trace.len() - 1] > start.total_log_likelihood(&sequences).unwrap(),
            "EM did not improve the likelihood"
        );
    }

    #[test]
    fn a_fixed_input_and_a_fixed_seed_give_byte_identical_results() {
        let truth = generator();
        let mut rng = seeded_rng(7);
        let ticks: Vec<Tick> = truth
            .sample(&mut rng, 400)
            .into_iter()
            .map(|tick| Tick::observed(tick.observation))
            .collect();

        let first = truth.decode(&ticks).unwrap();
        let second = truth.decode(&ticks).unwrap();
        assert_eq!(first.path, second.path);
        assert_eq!(first.log_likelihood.to_bits(), second.log_likelihood.to_bits());
        assert_eq!(first.occupancy, second.occupancy);
        assert_eq!(first.masses().quantized(), second.masses().quantized());

        // A reseeded simulation is the same simulation, and a refit of it is the same model.
        let mut again = seeded_rng(7);
        let resampled = truth.sample(&mut again, 400);
        assert_eq!(resampled, truth.sample(&mut seeded_rng(7), 400));

        let sequences = vec![ticks.clone(), ticks[..200].to_vec()];
        let one = truth.fit(&sequences, 8, 1e-9).unwrap();
        let two = truth.fit(&sequences, 8, 1e-9).unwrap();
        assert_eq!(one.model.digest(), two.model.digest(), "a refit drifted");
        assert_eq!(one.trace, two.trace);
        assert_eq!(
            one.model.to_artifact(),
            two.model.to_artifact(),
            "the artifact bytes are the model"
        );

        // Two copies of one sequence double the likelihood, because sequences are independent.
        let single = truth.log_likelihood(&ticks).unwrap();
        let twice = truth.total_log_likelihood(&[ticks.clone(), ticks]).unwrap();
        assert!((twice - 2.0 * single).abs() < 1e-9);
    }

    #[test]
    fn a_long_window_decodes_inside_its_bound() {
        let model = generator();
        let mut rng = seeded_rng(20_261_206);
        let ticks: Vec<Tick> = model
            .sample(&mut rng, 20_000)
            .into_iter()
            .map(|tick| Tick::observed(tick.observation))
            .collect();

        let complexity = model.complexity(ticks.len());
        assert_eq!(complexity.forward_terms, ticks.len() * 3 * 9);
        assert!(
            complexity.total_terms() < 40_000_000,
            "cost report {:?}",
            complexity
        );

        let started = std::time::Instant::now();
        let decode = model.decode(&ticks).unwrap();
        let elapsed = started.elapsed();
        assert!(decode.path.len() > 1_000, "no meaningful path");
        assert_eq!(decode.assigned_ticks(), ticks.len(), "every tick was observable");
        assert!(ticks.len() > 19_900, "the sample came back short: {}", ticks.len());
        // A loose bound: the point is that the work is polynomial and bounded, not a benchmark.
        assert!(
            elapsed.as_secs() < 20,
            "20k ticks took {elapsed:?}, complexity {:?}",
            complexity
        );
    }

    #[test]
    fn a_streaming_window_agrees_with_the_whole_window_beyond_its_lag() {
        let model = generator();
        let dmax = model.longest_duration();
        let mut rng = seeded_rng(99);
        let ticks: Vec<Tick> = model
            .sample(&mut rng, 300)
            .into_iter()
            .map(|tick| Tick::observed(tick.observation))
            .collect();

        let whole: Vec<HsmmSegment> = model.viterbi(&ticks).unwrap();
        let mut stream = model.stream(1_000, 0, 7).unwrap();
        let mut released = Vec::new();
        for chunk in ticks.chunks(7) {
            released.extend(stream.push(chunk).unwrap());
        }
        released.extend(stream.finish().unwrap());

        assert_eq!(stream.ticks_fed(), ticks.len());
        println!(
            "windows {} committed {} released {} tail {:?}",
            stream.windows(),
            stream.committed,
            released.len(),
            stream.tail
        );
        // The chunk size is raised to the lag, so the sample arrives in many windows.
        assert!(stream.windows() >= 25, "the stream did not chunk: {}", stream.windows());
        // Past the lag, a window cannot change a boundary: the committed path is the whole path.
        let horizon = ticks.len() - dmax;
        let settled: Vec<HsmmSegment> =
            released.iter().filter(|s| s.to_tick <= horizon).copied().collect();
        let agreed: Vec<HsmmSegment> =
            whole.iter().filter(|s| s.to_tick <= horizon).copied().collect();
        assert!(!agreed.is_empty());
        assert_eq!(
            settled, agreed,
            "streaming diverged from the whole window beyond the {} tick lag",
            dmax
        );

        // The stream's masses cover the same committed time, and its intervals line up.
        let intervals = stream.path_intervals();
        assert_eq!(intervals.len(), stream.segments().len());
        let millis = stream.state_milliseconds();
        assert_eq!(millis.iter().sum::<i64>(), stream.committed as i64 * 1_000);
    }

    #[test]
    fn invalid_parameter_sets_are_refused_rather_than_load_ed() {
        let base = generator().params().clone();
        let mut case = base.clone();
        case.states = vec![HiddenState::DeepBuild];
        case.classes = vec![StateClass::EligibleHuman];
        case.start = vec![1.0];
        case.transitions = vec![edge(0, 0, 1.0)];
        case.durations = vec![DurationModel::new(1, vec![1.0])];
        case.emissions = vec![emit(&[(Observation::Idle, 1.0)])];
        assert!(Hsmm::new(case, Digest::ZERO).is_err(), "one hidden state is not a sequence model");

        let mut case = base.clone();
        case.transitions.push(edge(0, 1, 0.5));
        assert!(Hsmm::new(case, Digest::ZERO).is_err(), "a repeated edge");

        let mut case = base.clone();
        case.transitions.push(edge(0, 9, 0.5));
        assert!(Hsmm::new(case, Digest::ZERO).is_err(), "an edge outside the state set");

        let mut case = base.clone();
        case.transitions.retain(|edge| edge.from != 1);
        assert!(Hsmm::new(case, Digest::ZERO).is_err(), "a state with no way out");

        let mut case = base.clone();
        case.emissions[1] = vec![0.0; Observation::ALL.len()];
        assert!(Hsmm::new(case, Digest::ZERO).is_err(), "an emission row of zeroes");

        let mut case = base.clone();
        case.emissions[2].truncate(4);
        assert!(Hsmm::new(case, Digest::ZERO).is_err(), "a short emission row");

        let mut case = base.clone();
        case.durations[0] = DurationModel::new(1, vec![1.0; MAX_DURATION + 1]);
        assert!(Hsmm::new(case, Digest::ZERO).is_err(), "a duration past the cap");

        let mut case = base.clone();
        case.durations[1] = DurationModel::new(MAX_DURATION + 1, vec![1.0]);
        assert!(Hsmm::new(case, Digest::ZERO).is_err(), "a minimum length past the cap");

        let mut case = base.clone();
        case.start = vec![f64::NAN, 1.0, 1.0];
        assert!(Hsmm::new(case, Digest::ZERO).is_err(), "NaN is not a probability");

        let mut case = base.clone();
        case.states.push(HiddenState::DeepBuild);
        case.classes.push(StateClass::EligibleHuman);
        case.start.push(1.0);
        case.durations.push(DurationModel::new(1, vec![1.0]));
        case.emissions.push(emit(&[(Observation::Idle, 1.0)]));
        assert!(Hsmm::new(case, Digest::ZERO).is_err(), "a state listed twice");

        let model = generator();
        let too_long = vec![Tick::observed(Observation::Idle); MAX_SEQUENCE_TICKS + 1];
        assert_eq!(
            model.log_likelihood(&too_long).unwrap_err(),
            HsmmError::TooLong { limit: MAX_SEQUENCE_TICKS, found: too_long.len() }
        );
        assert_eq!(model.log_likelihood(&[]).unwrap_err(), HsmmError::Empty);
    }

    #[test]
    fn an_artifact_document_round_trips_and_the_bytes_are_the_identity() {
        let model = generator();
        let bytes = model.to_artifact();
        let reloaded = Hsmm::from_json(&bytes).unwrap();
        assert_eq!(reloaded.digest(), model.digest());
        assert_eq!(reloaded.params(), model.params());
        assert_eq!(reloaded.state_count(), model.state_count());
        assert_eq!(released(&reloaded), released(&model));

        // The digest is over these exact bytes.
        assert_eq!(model.digest(), Digest::sha256(&bytes));

        // A different spelling of the same numbers is a different release, which is the honest answer.
        let mut shifted = model.params().clone();
        shifted.emissions[0][Observation::Idle.index()] *= 1.000_000_1;
        let shifted_digest = shifted.artifact_digest();
        assert_ne!(shifted_digest, model.digest());

        // A tree document is not an hsmm document, and neither is a pickle.
        let tree = br#"{"schema":"tandem.tree-ensemble.v1","trees":[]}"#;
        assert!(Hsmm::from_json(tree).is_err(), "the wrong schema is refused");
        let pickle = b"\x80\x04\x95\x00\x00\x00\x00\x00\x00\x00";
        assert!(matches!(Hsmm::from_json(pickle), Err(HsmmError::Json(_))));
        let missing = br#"{"schema":"tandem.hsmm.v1"}"#;
        assert!(matches!(Hsmm::from_json(missing), Err(HsmmError::Json(_))));
        let extra = format!("{}extra", String::from_utf8_lossy(&bytes));
        assert!(matches!(Hsmm::from_json(extra.as_bytes()), Err(HsmmError::Json(_))));
        let duplicated = String::from_utf8_lossy(&bytes).replacen(
            "\"schema_version\"",
            "\"schema_version\": 1, \"schema_version\"",
            1,
        );
        assert!(matches!(Hsmm::from_json(duplicated.as_bytes()), Err(HsmmError::Json(_))));

        // Only a document that names this schema loads.
        let wrong = String::from_utf8_lossy(&bytes).replacen(HSMM_SCHEMA, "tandem.hsmm.v2", 1);
        assert_eq!(Hsmm::from_json(wrong.as_bytes()).unwrap_err(), HsmmError::WrongSchema);
    }

    fn released(model: &Hsmm) -> [u8; 32] {
        model.release().model_digest
    }

    /// A manifest that names one artifact, written the way a training export writes it.
    fn manifest(model_digest: Digest, size_bytes: usize) -> ReleaseManifest {
        let part = Digest::sha256(b"release-part").to_hex();
        let text = format!(
            "{{\"schema_version\":1,\"release\":\"r-hsmm-test\",\"state\":\"approved\",\
             \"policy_id\":\"strict-v1\",\"engine_digest\":\"{engine}\",\
             \"feature_digest\":\"{part}\",\"model_digest\":\"{model}\",\
             \"calibration_digest\":\"{part}\",\"policy_digest\":\"{part}\",\
             \"feature_schema_version\":1,\"exporter\":\"rust-test-1\",\
             \"trained_on\":\"synthetic-seed-7\",\"created_at_ms\":1764000000000,\
             \"artifacts\":[{{\"name\":\"temporal\",\"kind\":\"hsmm\",\"digest\":\"{model}\",\
             \"size_bytes\":{size},\"format\":\"json_v1\"}}]}}",
            engine = engine_digest().to_hex(),
            part = part,
            model = model_digest.to_hex(),
            size = size_bytes,
        );
        ReleaseManifest::parse(text.as_bytes())
            .unwrap_or_else(|error| panic!("the test manifest did not parse: {error}"))
    }

    #[test]
    fn a_verified_artifact_loads_and_a_release_that_names_another_does_not() {
        let model = generator();
        let bytes = model.to_artifact();
        let named = manifest(model.digest(), bytes.len());
        let artifact = named
            .verify(ArtifactKind::Hsmm, &bytes)
            .expect("the manifest names these bytes");
        let loaded = Hsmm::from_artifact(&artifact, named.release_id()).unwrap();
        assert_eq!(loaded.digest(), model.digest());
        assert_eq!(loaded.release(), &named.release_id());
        assert_eq!(
            loaded.log_likelihood(&vec![Tick::observed(Observation::Idle); 12]).unwrap(),
            model.log_likelihood(&vec![Tick::observed(Observation::Idle); 12]).unwrap()
        );

        // A release that names a different model digest cannot adopt these bytes, even though the
        // artifact itself is well formed: M43 fails closed at the model boundary too.
        let other = manifest(Digest::sha256(b"a different model"), bytes.len());
        let artifact = other.verify(ArtifactKind::Hsmm, &bytes).unwrap_err();
        assert!(
            matches!(artifact, ArtifactError::DigestMismatch { .. }),
            "verify let a foreign artifact through: {artifact:?}"
        );
        let mismatched = Hsmm::from_artifact(
            &named.verify(ArtifactKind::Hsmm, &bytes).unwrap(),
            other.release_id(),
        )
        .unwrap_err();
        assert_eq!(mismatched, HsmmError::ReleaseMismatch);

        // A file declared as any format but JSON cannot even be written into a manifest.
        let declared = String::from_utf8(named.to_json())
            .unwrap()
            .replace("json_v1", "joblib");
        assert!(
            matches!(
                ReleaseManifest::parse(declared.as_bytes()),
                Err(ArtifactError::Json(_))
            ),
            "a pickle format is not expressible here"
        );
    }

    #[test]
    fn the_segment_adapter_turns_gate_flags_into_walls() {
        use crate::segment::{Coverage, SourceCoverage, SourceKind};
        let model = generator();
        let project = uuid::Uuid::from_u128(7);
        let adapter = HsmmSegmentModel::new(&model);
        let sources = || SourceCoverage::from_kinds([SourceKind::Editor, SourceKind::Terminal].into_iter());

        let mut input = SegmentInput::new(0, 60_000, project).with_full_coverage(&[
            SourceKind::Editor,
            SourceKind::Terminal,
        ]);
        input.features = input
            .features
            .observed(Feature::HumanActiveMs, 45_000.0)
            .observed(Feature::HumanEditCount, 30.0);
        let ticks = adapter.ticks_for(&input);
        assert_eq!(ticks.len(), 60);
        assert!(ticks.iter().all(|tick| tick.assignable()), "no gaps were recorded");
        assert_eq!(ticks[0].observation, Observation::Intense);
        let masses = adapter.predict(&input).unwrap();
        assert!(masses.get(StateClass::EligibleHuman) > 0.0);

        // A known absence leaves only the away state able to cover the window.
        let mut absent = SegmentInput::new(0, 60_000, project).with_full_coverage(&[SourceKind::Editor]);
        absent.gates.known_absent = true;
        let ticks = adapter.ticks_for(&absent);
        assert!(ticks.iter().all(|tick| tick.allows(HiddenState::Away)));
        assert!(!ticks.iter().any(|tick| tick.allows(HiddenState::DeepBuild)));
        // This model has no away state, so it has nothing to say rather than guessing presence.
        assert_eq!(adapter.predict(&absent).unwrap_err(), InferenceError::Unavailable);

        let mut unrelated = SegmentInput::new(0, 60_000, project).with_full_coverage(&[SourceKind::Editor]);
        unrelated.gates.other_project_active = true;
        let ticks = adapter.ticks_for(&unrelated);
        assert!(ticks.iter().all(|tick| tick.allows(HiddenState::Unrelated)));

        // Unobserved time becomes gaps, and gaps keep their mass unknown rather than becoming credit.
        let mut quiet = SegmentInput::new(0, 120_000, project);
        quiet.coverage = Coverage::from_milliseconds(110_000, 120_000, sources(), 2);
        quiet.features = quiet
            .features
            .observed(Feature::HumanActiveMs, 110_000.0)
            .observed(Feature::QuietGapMs, 10_000.0);
        let ticks = adapter.ticks_for(&quiet);
        let gaps = ticks.iter().filter(|tick| !tick.assignable()).count();
        assert!(gaps >= 9 && gaps <= 11, "a twelfth of the window was unwatched: {gaps}");
        let decode = model.decode(&ticks).unwrap();
        assert!(decode.masses().get(StateClass::Unknown) > 0.0, "gaps were invented as time");

        // A tick series longer than the cap is refused, not truncated in silence.
        let mut wide = SegmentInput::new(0, 90_000_000, project).with_full_coverage(&[SourceKind::Editor]);
        wide.features = wide.features.observed(Feature::HumanActiveMs, 1_000.0);
        let ticks = adapter.ticks_for(&wide);
        assert!(ticks.len() <= MAX_SEQUENCE_TICKS, "the adapter overshot the cap");
        assert_eq!(ticks[0].observation, Observation::Light);
        assert!(model.decode(&ticks).is_ok(), "the adapter stays inside the bound");
    }

    #[test]
    fn complexity_and_caps_are_part_of_the_contract() {
        let model = generator();
        assert_eq!(model.state_count(), 3);
        assert_eq!(model.longest_duration(), 9);
        let report = model.complexity(1_000);
        assert_eq!(report.emission_terms, 1_000 * 3);
        assert_eq!(report.forward_terms, 1_000 * 3 * 9);
        assert_eq!(report.join_terms, 1_000 * 3 * 3);
        assert!(report.total_terms() > report.forward_terms);

        // The caps are what keep a hostile artifact from asking for unbounded work.
        assert_eq!(MAX_STATES, 12);
        assert_eq!(MAX_DURATION, 64);
        assert!(MAX_SEQUENCE_TICKS * MAX_STATES * MAX_DURATION < 40_000_000);
        let oversized = MAX_SEQUENCE_TICKS + 1;
        assert!(Hsmm::new(generator().params().clone(), Digest::ZERO).is_ok());
        assert!(model.decode(&vec![Tick::observed(Observation::Idle); oversized]).is_err());
    }

    #[test]
    fn a_viterbi_path_is_a_partition_of_the_window_it_covers() {
        let model = generator();
        for seed in 0..12u64 {
            let mut rng = seeded_rng(seed);
            let ticks: Vec<Tick> = model
                .sample(&mut rng, 60)
                .into_iter()
                .map(|tick| Tick::observed(tick.observation))
                .collect();
            let path = model.viterbi(&ticks).unwrap();
            let mut cursor = 0usize;
            for segment in &path {
                assert_eq!(segment.from_tick, cursor, "segments must touch: {path:?}");
                assert!(segment.to_tick > segment.from_tick, "empty segment: {segment:?}");
                let length = segment.to_tick - segment.from_tick;
                assert!(
                    model.duration_probability(segment.state, length) > 0.0,
                    "a length outside the duration table: {segment:?}"
                );
                cursor = segment.to_tick;
            }
            assert_eq!(cursor, ticks.len(), "the path did not cover the window");
        }
    }
}
