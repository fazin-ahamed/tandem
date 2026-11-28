// SPDX-License-Identifier: AGPL-3.0-only
use crate::model::Origin;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Typing,
    Thinking,
    AttendedWait,
    SupervisingAgent,
    Away,
    AgentOnly,
    OffProject,
    Contradiction,
}

impl State {
    pub const ALL: [Self; 8] = [Self::Typing, Self::Thinking, Self::AttendedWait, Self::SupervisingAgent,
        Self::Away, Self::AgentOnly, Self::OffProject, Self::Contradiction];

    fn expected_duration(self) -> usize {
        match self {
            Self::Typing | Self::SupervisingAgent => 6,
            Self::Thinking => 4,
            Self::AttendedWait => 3,
            Self::Away | Self::OffProject => 2,
            Self::AgentOnly => 12,
            Self::Contradiction => 1,
        }
    }

    fn human_eligible(self) -> bool {
        matches!(self, Self::Typing | Self::Thinking | Self::AttendedWait | Self::SupervisingAgent)
    }
}

#[derive(Debug, Error)]
pub enum SmoothingError {
    #[error("empty emissions")]
    Empty,
    #[error("invalid semi-Markov configuration")]
    Config,
    #[error("emission times must be contiguous and positive")]
    Time,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Emission {
    pub start: i64,
    pub end: i64,
    pub origin: Origin,
    #[serde(default)]
    pub accessibility: bool,
    pub scores: BTreeMap<State, i32>,
}

impl Emission {
    pub fn new(start: i64, end: i64, origin: Origin, scores: &[(State, i32)]) -> Self {
        Self { start, end, origin, accessibility: false, scores: scores.iter().copied().collect() }
    }

    fn score(&self, state: State) -> i32 { self.scores.get(&state).copied().unwrap_or(-100_000) }

    fn ambiguous(&self) -> bool {
        let mut values = State::ALL.into_iter().map(|state| self.score(state)).collect::<Vec<_>>();
        values.sort_unstable_by(|a, b| b.cmp(a));
        values[0] - values[1] < 25
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HsmmConfig {
    pub version: String,
    pub min_duration: usize,
    pub max_duration: usize,
    pub duration_strength: i64,
    pub transition_strength: i64,
}

impl Default for HsmmConfig {
    fn default() -> Self {
        Self { version: "hsmm-synthetic-v1".into(), min_duration: 1, max_duration: 60, duration_strength: 8, transition_strength: 20 }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SmoothedWindow {
    pub start: i64,
    pub end: i64,
    pub state: State,
    pub duration_seconds: u64,
    pub credit_eligible: bool,
    pub unseen: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SmoothingReport {
    pub synthetic: bool,
    pub runs: Vec<SmoothedWindow>,
    pub model_version: String,
    pub config_hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Intervention {
    pub baseline: SmoothingReport,
    pub intervened: SmoothingReport,
    pub changed_runs: usize,
    pub changed_credit_eligible_windows: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControlComparison {
    pub smoothing: SmoothingReport,
    pub trivial_control: Vec<SmoothedWindow>,
    pub changed_windows: usize,
}

#[derive(Debug, Clone, Copy)]
struct Candidate {
    score: i64,
    previous: Option<State>,
    start: usize,
}

fn transition(from: State, to: State) -> i64 {
    if from == to { return 0; }
    match (from, to) {
        (State::Contradiction, _) => -10_000,
        (State::AgentOnly, State::Typing | State::Thinking | State::AttendedWait) => -10_000,
        (State::OffProject, State::Typing) => -500,
        (State::Away, State::Typing | State::Thinking) => -50,
        _ => -5,
    }
}

fn duration_score(state: State, duration: usize, strength: i64) -> i64 {
    -(state.expected_duration().abs_diff(duration) as i64 * strength)
}

fn best<'a>(candidates: &'a [Candidate; 8], next: State) -> (&'a Candidate, State) {
    let mut result = (&candidates[next as usize], next);
    for state in State::ALL {
        if candidates[state as usize].score > result.0.score {
            result = (&candidates[state as usize], state);
        }
    }
    result
}

pub fn smooth(emissions: &[Emission], config: &HsmmConfig) -> Result<SmoothingReport, SmoothingError> {
    if emissions.is_empty() { return Err(SmoothingError::Empty); }
    if config.min_duration == 0 || config.max_duration < config.min_duration || config.version.is_empty() || config.max_duration > 1440 {
        return Err(SmoothingError::Config);
    }
    let mut cursor = emissions[0].start;
    for emission in emissions {
        if emission.start != cursor || emission.end <= emission.start {
            return Err(SmoothingError::Time);
        }
        cursor = emission.end;
    }
    let count = emissions.len();
    let mut prefix = vec![[0_i64; 8]; count + 1];
    for (index, emission) in emissions.iter().enumerate() {
        prefix[index + 1] = prefix[index];
        for state in State::ALL {
            prefix[index + 1][state as usize] += i64::from(emission.score(state));
        }
    }
    let zero = Candidate { score: 0, previous: None, start: 0 };
    let mut dp: Vec<[Candidate; 8]> = vec![[zero; 8]];
    for end in 1..=count {
        let mut current = [Candidate { score: i64::MIN / 4, previous: None, start: 0 }; 8];
        for state in State::ALL {
            for duration in config.min_duration..=config.max_duration.min(end) {
                let start = end - duration;
                let (previous_candidate, previous_state) = if start == 0 { (&zero, state) } else { best(&dp[start], state) };
                let transition_score = if start == 0 { 0 } else { transition(previous_state, state) * config.transition_strength };
                let emissions_score = prefix[end][state as usize] - prefix[start][state as usize];
                let score = previous_candidate.score + emissions_score + duration_score(state, duration, config.duration_strength) + transition_score;
                let candidate = Candidate { score, previous: (start > 0).then_some(previous_state), start };
                if score > current[state as usize].score {
                    current[state as usize] = candidate;
                }
            }
        }
        dp.push(current);
    }
    let (_, mut state) = best(&dp[count], State::Typing);
    let mut end = count;
    let mut runs = Vec::new();
    while end > 0 {
        let candidate = dp[end][state as usize];
        let start = candidate.start;
        let unseen = emissions[start..end].iter().any(|emission| emission.ambiguous() || emission.origin == Origin::Unknown);
        let eligible = state.human_eligible() && !unseen && emissions[start..end].iter().all(|emission| emission.origin == Origin::Human);
        runs.push(SmoothedWindow {
            start: emissions[start].start,
            end: emissions[end - 1].end,
            state,
            duration_seconds: emissions[start..end].iter().map(|emission| (emission.end - emission.start) as u64).sum(),
            credit_eligible: eligible,
            unseen: unseen || !eligible,
        });
        if start == 0 { break; }
        state = candidate.previous.unwrap_or(State::Typing);
        end = start;
    }
    runs.reverse();
    Ok(SmoothingReport {
        synthetic: true,
        runs,
        model_version: config.version.clone(),
        config_hash: hex::encode(Sha256::digest(serde_json::to_vec(config).unwrap_or_default())),
    })
}

pub fn intervene_zero_state(emissions: &[Emission], state: State, config: &HsmmConfig) -> Result<Intervention, SmoothingError> {
    let baseline = smooth(emissions, config)?;
    let changed = emissions.iter().map(|emission| {
        let mut emission = emission.clone();
        emission.scores.insert(state, -1_000_000);
        emission
    }).collect::<Vec<_>>();
    let intervened = smooth(&changed, config)?;
    let changed_runs = baseline.runs.iter().zip(&intervened.runs).filter(|(left, right)| left != right).count()
        + baseline.runs.len().abs_diff(intervened.runs.len());
    let changed_credit_eligible_windows = baseline.runs.iter().map(|run| run.credit_eligible as usize).sum::<usize>()
        .abs_diff(intervened.runs.iter().map(|run| run.credit_eligible as usize).sum());
    Ok(Intervention { baseline, intervened, changed_runs, changed_credit_eligible_windows })
}

pub fn trivial_control(emissions: &[Emission]) -> Vec<SmoothedWindow> {
    emissions.iter().map(|emission| {
        let state = State::ALL.into_iter().max_by(|left, right| emission.score(*left).cmp(&emission.score(*right)).then_with(|| right.cmp(left))).unwrap_or(State::Typing);
        let eligible = state.human_eligible() && emission.origin == Origin::Human && !emission.ambiguous();
        SmoothedWindow {
            start: emission.start,
            end: emission.end,
            state,
            duration_seconds: (emission.end - emission.start) as u64,
            credit_eligible: eligible,
            unseen: !eligible,
        }
    }).collect()
}

pub fn compare_control(emissions: &[Emission], config: &HsmmConfig) -> Result<ControlComparison, SmoothingError> {
    let smoothing = smooth(emissions, config)?;
    let trivial_control = trivial_control(emissions);
    let smoothed_states = smoothing.runs.iter().flat_map(|run| std::iter::repeat_n(run.state, (run.end - run.start) as usize).collect::<Vec<_>>()).collect::<Vec<_>>();
    let changed_windows = trivial_control.iter().zip(smoothed_states).filter(|(left, right)| left.state != *right).count();
    Ok(ControlComparison { smoothing, trivial_control, changed_windows })
}
