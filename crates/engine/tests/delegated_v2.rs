// SPDX-License-Identifier: AGPL-3.0-only
//! The diminishing delegated-execution model (policy delegated-v2, PRD v3.1 section 9.7).

use serde_json::{Value, json};
use std::collections::BTreeSet;
use tandem_engine::credit::{Candidate, Lane, Opportunity, Resolution, Role, Tier, resolve};
use tandem_engine::{DAY_MS, Kind, Ledger, Policy, Reason, Span, compute};
use tandem_events::Event;
use uuid::Uuid;

const M: i64 = 60_000;

fn project(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

fn human(from: i64, to: i64, p: u128, task: &str, role: Role) -> Candidate {
    Candidate {
        span: Span::new(from * M, to * M),
        project: project(p),
        tier: Tier::Direct,
        reason: Reason::HumanActivity,
        task: (!task.is_empty()).then(|| task.to_owned()),
        role,
        qualified: true,
        click: false,
    }
}

fn run(from: i64, to: i64, p: u128, task: &str) -> Opportunity {
    Opportunity {
        span: Span::new(from * M, to * M),
        project: project(p),
        task: task.to_owned(),
        lane: Lane::Agent,
        run_start: from * M,
        run_end: to * M,
    }
}

fn solve(human: &[Candidate], runs: &[Opportunity]) -> Resolution {
    resolve(human, runs, &BTreeSet::new(), &[], &Policy::diminishing())
}

/// (human minutes, delegated minutes)
fn minutes(r: &Resolution) -> (i64, i64) {
    let sum = |delegated: bool| {
        r.spans
            .iter()
            .filter(|s| (s.kind == Kind::DelegationAllowance) == delegated)
            .map(|s| s.span.len())
            .sum::<i64>()
            / M
    };
    (sum(false), sum(true))
}

/// One task: direct it for half the human time, let the agent work, then evaluate for the other half.
fn task(human_min: i64, agent_min: i64, evaluated: bool) -> Resolution {
    let half = human_min / 2;
    let end = half + agent_min;
    let mut people = vec![human(0, human_min - half, 1, "t", Role::Direction)];
    let start = human_min - half;
    let finish = start + agent_min;
    if evaluated {
        people.push(human(finish, finish + half, 1, "t", Role::Evaluation));
    }
    let _ = end;
    solve(&people, &[run(start, finish, 1, "t")])
}

#[test]
fn reproduces_the_proposed_table() {
    for (h, ai, total) in [
        (30, 30, 60),
        (30, 90, 105),
        (60, 120, 150),
        (120, 180, 240),
        (180, 300, 330),
        (120, 120, 210),
    ] {
        let (person, delegated) = minutes(&task(h, ai, true));
        assert_eq!(
            (person, person + delegated),
            (h, total),
            "{h}m human, {ai}m agent"
        );
    }
    // Directed for 5 minutes, then abandoned for 8 hours.
    let abandoned = solve(
        &[human(0, 5, 1, "t", Role::Direction)],
        &[run(5, 485, 1, "t")],
    );
    assert_eq!(minutes(&abandoned), (5, 0));
    assert_eq!(abandoned.pending.len(), 1, "it waits for an evaluation");
}

#[test]
fn delegated_credit_stays_within_three_times_the_tasks_human_time() {
    // 20 minutes of direction and review unlock at most an hour, however long the agent runs.
    assert_eq!(minutes(&task(20, 480, true)), (20, 60));
    // Two minutes unlock at most six.
    assert_eq!(minutes(&task(2, 480, true)), (2, 6));
    // Human time on an unrelated task funds nothing.
    let people = [
        human(0, 1, 1, "t", Role::Direction),
        human(200, 201, 1, "t", Role::Evaluation),
        human(201, 500, 1, "other", Role::Other),
    ];
    assert_eq!(minutes(&solve(&people, &[run(1, 200, 1, "t")])).1, 6);
}

#[test]
fn the_window_spans_tasks_projects_and_prompts_instead_of_resetting() {
    // Four well-supported tasks, 2 h of agent time each, across two projects, within one day.
    let mut people = Vec::new();
    let mut runs = Vec::new();
    for i in 0..4 {
        let start = i * 200;
        let (p, name) = ((i % 2) as u128 + 1, format!("t{i}"));
        people.push(human(start, start + 30, p, &name, Role::Direction));
        runs.push(run(start + 30, start + 150, p, &name));
        people.push(human(start + 150, start + 180, p, &name, Role::Evaluation));
    }
    // 8 h of agent time earns 60 + 60 + 30 = 150 min, the most one rolling day allows.
    assert_eq!(minutes(&solve(&people, &runs)).1, 150);

    // A day later the window has emptied, so the same work earns again.
    let day = 24 * 60;
    let tomorrow: Vec<Candidate> = people
        .iter()
        .map(|c| Candidate {
            span: Span::new(c.span.start + 2 * day * M, c.span.end + 2 * day * M),
            task: c.task.as_ref().map(|t| format!("{t}b")),
            ..c.clone()
        })
        .collect();
    let again: Vec<Opportunity> = runs
        .iter()
        .map(|o| Opportunity {
            span: Span::new(o.span.start + 2 * day * M, o.span.end + 2 * day * M),
            task: format!("{}b", o.task),
            run_start: o.run_start + 2 * day * M,
            run_end: o.run_end + 2 * day * M,
            ..o.clone()
        })
        .collect();
    let both = solve(&[people, tomorrow].concat(), &[runs, again].concat());
    assert_eq!(minutes(&both).1, 300);
}

#[test]
fn the_window_rolls_rather_than_resetting_at_midnight() {
    // 100% for 60 min, then a run 23 h later still sits in the same window: 30 min at half.
    let first = [
        human(0, 30, 1, "a", Role::Direction),
        human(90, 120, 1, "a", Role::Evaluation),
    ];
    let later = 23 * 60;
    let second = [
        human(later, later + 30, 1, "b", Role::Direction),
        human(later + 90, later + 120, 1, "b", Role::Evaluation),
    ];
    let got = solve(
        &[first.clone(), second.clone()].concat(),
        &[run(30, 90, 1, "a"), run(later + 30, later + 90, 1, "b")],
    );
    assert_eq!(minutes(&got).1, 90);
}

#[test]
fn parallel_agents_count_elapsed_time_once() {
    let people = [
        human(0, 30, 1, "a", Role::Direction),
        human(0, 30, 1, "a", Role::Direction),
        human(90, 120, 1, "a", Role::Evaluation),
    ];
    let single = solve(&people, &[run(30, 90, 1, "a")]);
    let swarm = solve(&people, &vec![run(30, 90, 1, "a"); 5]);
    assert_eq!(minutes(&single), minutes(&swarm));
    // Two tasks running at once: the minute goes to one of them, never both.
    let two = [
        human(0, 20, 1, "a", Role::Direction),
        human(20, 40, 2, "b", Role::Direction),
        human(100, 120, 1, "a", Role::Evaluation),
        human(120, 140, 2, "b", Role::Evaluation),
    ];
    let got = solve(&two, &[run(40, 100, 1, "a"), run(40, 100, 2, "b")]);
    assert_eq!(minutes(&got).1, 60);
}

#[test]
fn your_own_time_is_never_also_delegated() {
    // You keep working, on this or another project, while the agent runs.
    let people = [
        human(0, 10, 1, "a", Role::Direction),
        human(10, 40, 2, "", Role::Other),
        human(40, 50, 1, "a", Role::Evaluation),
    ];
    let got = solve(&people, &[run(10, 40, 1, "a")]);
    assert_eq!(minutes(&got), (50, 0));
    for pair in got.spans.windows(2) {
        assert!(pair[0].span.end <= pair[1].span.start);
    }
}

#[test]
fn direction_must_come_before_and_evaluation_after_each_run_within_a_day() {
    let direction = human(0, 10, 1, "a", Role::Direction);
    let evaluate_at = |at| human(at, at + 10, 1, "a", Role::Evaluation);
    // Evaluated in time, overnight.
    let overnight = solve(
        &[direction.clone(), evaluate_at(600)],
        &[run(10, 400, 1, "a")],
    );
    assert_eq!(minutes(&overnight).1, 60, "3 x 20 min of human time");
    // Looked at two days later: too late to speak for the run.
    let stale = solve(
        &[direction.clone(), evaluate_at(3000)],
        &[run(10, 400, 1, "a")],
    );
    assert_eq!(minutes(&stale).1, 0);
    // A run started before any direction.
    let undirected = solve(
        &[human(20, 30, 1, "a", Role::Direction), evaluate_at(100)],
        &[run(10, 90, 1, "a")],
    );
    assert_eq!(minutes(&undirected).1, 0);
    // An evaluation before the run finished says nothing about it.
    let early = solve(&[direction, evaluate_at(50)], &[run(10, 90, 1, "a")]);
    assert_eq!(minutes(&early).1, 0);
}

/// Events for one directed, evaluated run, with the given tool calls as (minute, tool, signature).
fn events(tools: &[(i64, &str, &str)], length: i64) -> Vec<Event> {
    let base = 20_700 * DAY_MS;
    let mut sequence = 0u128;
    let mut out = Vec::new();
    let mut push = |minute: i64, kind: &str, actor: &str, payload: Value, extra: Value| {
        sequence += 1;
        let mut envelope = json!({
            "schema_version": 1, "event_id": Uuid::from_u128(sequence), "device_id": Uuid::from_u128(9),
            "boot_id": Uuid::from_u128(8), "source_id": "claude-code", "source_version": "1", "sequence": sequence as u64,
            "event_type": kind, "actor": actor, "actor_basis": "native_agent_event", "project_id": project(1),
            "project_basis": "workspace", "occurred_at_ms": base + minute * M, "root_task_id": "task-1", "payload": payload,
        });
        for (k, v) in extra.as_object().unwrap() {
            envelope[k] = v.clone();
        }
        out.push(Event::parse(&envelope).unwrap_or_else(|e| panic!("{e}: {envelope}")));
    };
    push(
        30,
        "human.prompt.submit",
        "human",
        json!({"turn_id": "p1", "composition_ms": 600_000}),
        json!({}),
    );
    push(
        30,
        "agent.run.start",
        "agent",
        json!({"harness": "claude-code"}),
        json!({"run_id": "r1"}),
    );
    for (index, (minute, tool, signature)) in tools.iter().enumerate() {
        let op = format!("op{index}");
        let mut start = json!({"tool": tool, "operation_id": op});
        if !signature.is_empty() {
            start["signature"] = json!(signature);
        }
        push(
            *minute,
            "agent.tool.start",
            "agent",
            start,
            json!({"run_id": "r1"}),
        );
        push(
            *minute + 1,
            "agent.tool.end",
            "agent",
            json!({"tool": tool, "operation_id": op, "result": "error"}),
            json!({"run_id": "r1"}),
        );
    }
    push(
        30 + length,
        "agent.run.end",
        "agent",
        json!({"status": "failed"}),
        json!({"run_id": "r1"}),
    );
    push(
        40 + length,
        "human.intervention",
        "human",
        json!({"kind": "review"}),
        json!({}),
    );
    // Then two minutes checking the result: one click alone wouldn't count.
    push(
        40 + length,
        "human.activity.span",
        "human",
        json!({"surface": "terminal", "activity": "test"}),
        json!({"duration_ms": 2 * M}),
    );
    out
}

fn ledger(tools: &[(i64, &str, &str)], length: i64) -> Ledger {
    let base = 20_700 * DAY_MS;
    compute(
        &events(tools, length),
        &Policy::diminishing(),
        base + 10 * DAY_MS,
    )
}

fn delegated_ms(ledger: &Ledger) -> i64 {
    ledger.totals(None, Span::new(0, i64::MAX / 4)).allowance_ms
}

#[test]
fn a_failed_experiment_counts_but_a_run_that_did_nothing_does_not() {
    // Every tool call failed and the run failed: still delegated development, capped at 3 x (10 min + 20 s).
    let failed = ledger(&[(31, "edit", "a"), (40, "test", "t")], 20);
    assert!(delegated_ms(&failed) > 19 * M, "{}", delegated_ms(&failed));
    let silent = ledger(&[], 20);
    assert_eq!(delegated_ms(&silent), 0);
    assert!(
        silent
            .findings
            .iter()
            .any(|f| f.reason == Reason::NoProgress)
    );
}

#[test]
fn repeating_an_operation_without_changing_anything_earns_nothing() {
    // The same test over and over for 18 minutes, with nothing edited in between.
    let spinning: Vec<(i64, &str, &str)> = std::iter::once((31, "test", "same"))
        .chain((33..49).step_by(2).map(|m| (m, "test", "same")))
        .collect();
    let loop_ledger = ledger(&spinning, 20);
    // Only the start and the first call remain (30..32). Nothing new happens afterwards, so the quiet tail past
    // the 15-minute progress window earns nothing either.
    assert_eq!(
        delegated_ms(&loop_ledger),
        2 * M,
        "{:?}",
        loop_ledger.runs[0].repeated
    );
    assert!(
        loop_ledger
            .findings
            .iter()
            .any(|f| f.reason == Reason::RepeatedOperation)
    );
    // An edit between runs makes each rerun a new check.
    let iterating: Vec<(i64, &str, &str)> = (31..49)
        .step_by(2)
        .enumerate()
        .map(|(i, m)| {
            if i % 2 == 0 {
                (m, "test", "same")
            } else {
                (m, "edit", "fix")
            }
        })
        .collect();
    let progress = ledger(&iterating, 20);
    assert!(progress.runs[0].repeated.is_empty());
    // Every operation moves the work on, so the whole 20-minute run counts.
    assert_eq!(delegated_ms(&progress), 20 * M);
}

#[test]
fn one_review_click_is_not_an_evaluation() {
    let mut click_only = events(&[(31, "edit", "a")], 20);
    click_only.pop();
    let ledger = compute(
        &click_only,
        &Policy::diminishing(),
        20_700 * DAY_MS + 10 * DAY_MS,
    );
    assert_eq!(delegated_ms(&ledger), 0);
    assert!(
        ledger
            .findings
            .iter()
            .any(|f| f.reason == Reason::TaskPendingEval)
    );
}

#[test]
fn a_stalled_run_stops_earning_after_its_last_operation() {
    // One operation at minute 31, then silence for the rest of a 200-minute run. Only the 15 minutes after the
    // start and the operation count, even though the 3x cap would allow more.
    let stalled = ledger(&[(31, "edit", "a")], 200);
    assert_eq!(
        delegated_ms(&stalled),
        17 * M,
        "{:?}",
        stalled.runs[0].activity
    );
    // A long test that is still running counts for as long as it runs, up to the 3x cap.
    let mut long = events(&[(31, "test", "slow")], 200);
    let end = long
        .iter()
        .position(|e| e.envelope.event_type == "agent.tool.end")
        .unwrap();
    let mut moved = serde_json::to_value(&long[end].envelope).unwrap();
    moved["occurred_at_ms"] = json!(20_700 * DAY_MS + 90 * M);
    long[end] = Event::parse(&moved).unwrap();
    let ledger = compute(&long, &Policy::diminishing(), 20_700 * DAY_MS + 10 * DAY_MS);
    assert!(delegated_ms(&ledger) > 30 * M, "{}", delegated_ms(&ledger));
}

#[test]
fn files_the_agent_changed_count_as_progress() {
    let mut quiet = events(&[], 20);
    let mut changed = serde_json::to_value(&quiet[1].envelope).unwrap();
    changed["event_id"] = json!(Uuid::from_u128(999));
    changed["event_type"] = json!("artifact.change");
    changed["occurred_at_ms"] = json!(20_700 * DAY_MS + 35 * M);
    changed["payload"] = json!({"category": "source"});
    quiet.push(Event::parse(&changed).unwrap());
    let ledger = compute(
        &quiet,
        &Policy::diminishing(),
        20_700 * DAY_MS + 10 * DAY_MS,
    );
    assert!(delegated_ms(&ledger) > 0 && ledger.runs[0].progress);
}

#[test]
fn the_canonical_policy_still_credits_no_agent_time() {
    let base = 20_700 * DAY_MS;
    let strict = compute(
        &events(&[(31, "edit", "a")], 200),
        &Policy::strict(),
        base + 10 * DAY_MS,
    );
    assert_eq!(delegated_ms(&strict), 0);
    assert_eq!(
        strict
            .totals(None, Span::new(0, i64::MAX / 4))
            .agent_wall_ms,
        200 * M
    );
}
