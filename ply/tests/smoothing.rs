// SPDX-License-Identifier: AGPL-3.0-only
use ply::model::Origin;
use ply::smoothing::*;

fn emission(start: i64, end: i64, state: State, score: i32) -> Emission {
    let mut emission = Emission::new(start, end, Origin::Human, &[(state, score)]);
    for other in State::ALL {
        if other != state {
            emission.scores.insert(other, 0);
        }
    }
    emission
}

#[test]
fn deterministic_bytes_and_tie_break_are_explicit() {
    let input = vec![emission(0, 60, State::Typing, 1000), emission(60, 120, State::Thinking, 1000), emission(120, 180, State::Typing, 1000)];
    let first = smooth(&input, &HsmmConfig::default()).unwrap();
    let second = smooth(&input, &HsmmConfig::default()).unwrap();
    assert_eq!(serde_json::to_vec(&first).unwrap(), serde_json::to_vec(&second).unwrap());
    assert_eq!(first.model_version, "hsmm-synthetic-v1");

    let tied = Emission::new(0, 60, Origin::Human, &State::ALL.map(|state| (state, 100)));
    let config = HsmmConfig { duration_strength: 0, transition_strength: 0, ..HsmmConfig::default() };
    let output = smooth(&[tied], &config).unwrap();
    assert_eq!(output.runs[0].state, State::Typing);
    assert!(output.runs[0].unseen);
    assert!(!output.runs[0].credit_eligible);
}

#[test]
fn duration_model_groups_related_states_instead_of_chasing_every_emission() {
    let input = vec![
        emission(0, 60, State::Thinking, 1000),
        emission(60, 120, State::Typing, 900),
        emission(120, 180, State::Thinking, 1000),
        emission(180, 240, State::Thinking, 1000),
    ];
    let comparison = compare_control(&input, &HsmmConfig::default()).unwrap();
    assert!(comparison.changed_windows > 0);
    assert!(comparison.smoothing.runs.iter().any(|run| run.state == State::Thinking && run.duration_seconds > 60));
}

#[test]
fn zero_state_intervention_changes_downstream_credit_eligibility() {
    let input = vec![emission(0, 60, State::Typing, 1000), emission(60, 120, State::Thinking, 900), emission(120, 180, State::Typing, 1000)];
    let intervention = intervene_zero_state(&input, State::Thinking, &HsmmConfig::default()).unwrap();
    assert!(intervention.changed_runs > 0);
    assert!(intervention.baseline.runs.iter().any(|run| run.state == State::Thinking));
    assert!(intervention.intervened.runs.iter().any(|run| run.state == State::Typing));
}

#[test]
fn accessibility_can_support_thinking_without_typing() {
    let mut input = emission(0, 60, State::Thinking, 1000);
    input.accessibility = true;
    let output = smooth(&[input], &HsmmConfig::default()).unwrap();
    assert_eq!(output.runs[0].state, State::Thinking);
    assert!(output.runs[0].credit_eligible);
}

#[test]
fn agent_contradiction_and_ambiguity_never_become_human_verified() {
    let agent = emission(0, 60, State::AgentOnly, 1000).clone();
    let mut agent = agent;
    agent.origin = Origin::Agent;
    let mut contradiction = emission(60, 120, State::Contradiction, 1000);
    contradiction.origin = Origin::Human;
    let output = smooth(&[agent, contradiction], &HsmmConfig::default()).unwrap();
    assert!(output.runs.iter().all(|run| !run.credit_eligible));
    assert!(output.runs.iter().any(|run| run.state == State::Contradiction));

    let mut ambiguous = emission(0, 60, State::Typing, 1000);
    ambiguous.scores.insert(State::Thinking, 990);
    let output = smooth(&[ambiguous], &HsmmConfig::default()).unwrap();
    assert!(output.runs[0].unseen);
    assert!(!output.runs[0].credit_eligible);
}

#[test]
fn invalid_time_and_empty_inputs_fail_closed() {
    assert!(smooth(&[], &HsmmConfig::default()).is_err());
    let invalid = Emission::new(60, 0, Origin::Human, &[(State::Typing, 100)]);
    assert!(smooth(&[invalid], &HsmmConfig::default()).is_err());
}
