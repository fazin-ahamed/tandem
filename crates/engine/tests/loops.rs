// SPDX-License-Identifier: AGPL-3.0-only
//! The loop cases from the old Python recorder's `test_struggle.py`, on envelope v1 events.

use serde_json::{Value, json};
use std::collections::BTreeMap;
use tandem_engine::Span;
use tandem_engine::loops::{By, Loop, problem_loops, struggle_ms};
use tandem_events::Event;
use tandem_events::payload::Outcome;
use uuid::Uuid;

const M: i64 = 60_000;
const A: Uuid = Uuid::from_u128(0xa);
const B: Uuid = Uuid::from_u128(0xb);

#[derive(Default)]
struct Trace(Vec<Event>);

impl Trace {
    fn push(
        &mut self,
        minute: i64,
        project: Uuid,
        source: &str,
        kind: &str,
        actor: &str,
        payload: Value,
    ) -> &mut Self {
        let n = self.0.len() as u128 + 1;
        let event = json!({
            "schema_version": 1, "event_id": Uuid::from_u128(n), "device_id": Uuid::from_u128(7),
            "boot_id": Uuid::from_u128(8), "source_id": source, "source_version": "test",
            "sequence": n, "event_type": kind, "actor": actor, "actor_basis": "unknown",
            "project_id": project, "project_basis": "local_root", "run_id": format!("run-{source}"),
            "occurred_at_ms": minute * M, "payload": payload,
        });
        self.0.push(Event::parse(&event).unwrap());
        self
    }

    /// A check of the whole "npm test" suite, run in the editor's terminal.
    fn check(&mut self, minute: i64, outcome: &str) -> &mut Self {
        self.tool(minute, outcome, "npm test", "all", true)
    }

    fn tool(
        &mut self,
        minute: i64,
        outcome: &str,
        tool: &str,
        target: &str,
        broad: bool,
    ) -> &mut Self {
        let payload = json!({"outcome": outcome, "tool": tool, "target": target, "broad": broad});
        self.push(minute, A, "vscode", "test.result", "unknown", payload)
    }

    fn agent_check(&mut self, minute: i64, outcome: &str) -> &mut Self {
        let payload =
            json!({"outcome": outcome, "tool": "npm test", "target": "all", "broad": true});
        self.push(minute, A, "claude", "test.result", "agent", payload)
    }

    fn edit(&mut self, minute: i64) -> &mut Self {
        self.push(
            minute,
            A,
            "vscode",
            "artifact.change",
            "human",
            json!({"category": "source"}),
        )
    }

    fn prompt(&mut self, minute: i64) -> &mut Self {
        self.push(
            minute,
            A,
            "claude",
            "human.prompt.submit",
            "human",
            json!({"turn_id": "t"}),
        )
    }

    fn start(&mut self, minute: i64) -> &mut Self {
        self.push(
            minute,
            A,
            "claude",
            "agent.run.start",
            "agent",
            json!({"harness": "claude-code"}),
        )
    }

    fn stop(&mut self, minute: i64) -> &mut Self {
        self.push(
            minute,
            A,
            "claude",
            "agent.run.end",
            "agent",
            json!({"status": "completed"}),
        )
    }

    fn loops(&self, credit: &[(Uuid, Span)], wall: &[(Uuid, Span)]) -> Vec<Loop> {
        let mut runtime: BTreeMap<Uuid, Vec<Span>> = BTreeMap::new();
        for (project, span) in wall {
            runtime.entry(*project).or_default().push(*span);
        }
        problem_loops(&self.0, &whole(credit), &runtime, 600 * M)
    }
}

fn whole(credit: &[(Uuid, Span)]) -> Vec<(Uuid, Span, u32)> {
    credit.iter().map(|(p, s)| (*p, *s, 1_000_000)).collect()
}

fn span(from: i64, to: i64) -> Span {
    Span::new(from * M, to * M)
}

#[test]
fn fail_change_rerun_pass_is_one_solved_loop_with_your_attempts() {
    let mut trace = Trace::default();
    trace
        .check(0, "fail")
        .edit(2)
        .check(3, "fail")
        .prompt(4)
        .start(4)
        .stop(7)
        .check(8, "pass");
    let credit = [(A, span(0, 5)), (A, span(7, 20))];
    let loops = trace.loops(&credit, &[(A, span(5, 7))]);
    let [found] = loops.as_slice() else {
        panic!("{loops:?}")
    };
    assert_eq!(
        (found.solved, found.start_ms, found.end_ms),
        (true, 0, 8 * M)
    );
    let runs: Vec<_> = found
        .runs
        .iter()
        .map(|r| (r.result, r.by, r.edits, r.prompts, r.agent))
        .collect();
    assert_eq!(
        runs,
        [
            (Outcome::Fail, By::You, 0, 0, false),
            (Outcome::Fail, By::You, 1, 0, false),
            (Outcome::Pass, By::You, 0, 1, true),
        ]
    );
    assert_eq!(
        (
            found.attempts,
            found.your_attempts,
            found.your_ms,
            found.agent_alone_ms
        ),
        (2, 2, 6 * M, 2 * M)
    );
    assert_eq!(
        struggle_ms(&loops, &whole(&credit), span(0, 600)),
        BTreeMap::from([(A, 6 * M)])
    );
}

#[test]
fn an_agent_looping_alone_is_not_your_struggle() {
    let mut trace = Trace::default();
    trace
        .prompt(0)
        .start(0)
        .agent_check(1, "fail")
        .agent_check(2, "fail")
        .agent_check(3, "pass")
        .stop(4);
    let loops = trace.loops(&[], &[(A, span(0, 4))]);
    assert!(loops[0].solved);
    assert_eq!(
        (
            loops[0].attempts,
            loops[0].your_attempts,
            loops[0].agent_alone_ms
        ),
        (2, 0, 2 * M)
    );
    assert!(struggle_ms(&loops, &[], span(0, 600)).is_empty());
}

#[test]
fn checking_what_the_agent_did_yourself_is_your_attempt() {
    let mut trace = Trace::default();
    trace.check(0, "fail").start(1).stop(2).check(3, "pass");
    let loops = trace.loops(&[], &[]);
    let last = &loops[0].runs[1];
    assert_eq!(
        (last.agent, last.by, loops[0].your_attempts),
        (true, By::You, 1)
    );
}

#[test]
fn a_rerun_with_nothing_changed_is_not_an_attempt() {
    let mut trace = Trace::default();
    trace.check(0, "fail").check(1, "fail").check(2, "fail");
    let loops = trace.loops(&[], &[]);
    assert_eq!(
        (loops[0].attempts, loops[0].your_attempts, loops[0].solved),
        (0, 0, false)
    );
}

#[test]
fn a_terminal_command_during_an_agent_turn_or_while_away_has_no_clear_author() {
    let mut trace = Trace::default();
    trace.check(0, "fail").start(1).check(2, "fail").stop(3);
    let payload = json!({"outcome": "fail", "tool": "npm test", "target": "all", "broad": true});
    for (minute, source) in [(4, "vscode-unclear"), (5, "shell"), (6, "shell-unclear")] {
        trace.push(minute, A, source, "test.result", "unknown", payload.clone());
    }
    let loops = trace.loops(&[], &[]);
    let by: Vec<By> = loops[0].runs.iter().map(|r| r.by).collect();
    let (you, unclear) = (By::You, By::Unclear);
    assert_eq!(by, [you, unclear, unclear, you, unclear]);
}

#[test]
fn a_targeted_pass_clears_only_its_target() {
    let mut trace = Trace::default();
    trace
        .check(0, "fail")
        .edit(1)
        .tool(2, "fail", "npm test", "one", false)
        .edit(3)
        .tool(4, "pass", "npm test", "one", false);
    assert!(!trace.loops(&[], &[])[0].solved);
    trace.edit(5).check(6, "pass");
    assert!(trace.loops(&[], &[])[0].solved);
}

#[test]
fn checking_something_else_does_not_drag_out_a_loop_you_gave_up_on() {
    let mut trace = Trace::default();
    trace
        .tool(0, "fail", "npm test", "one", false)
        .prompt(1)
        .tool(3, "fail", "npm test", "one", false)
        .prompt(10)
        .tool(20, "pass", "npm test", "two", false);
    let loops = trace.loops(&[], &[]);
    assert_eq!(
        (loops.len(), loops[0].end_ms, loops[0].your_attempts),
        (1, 3 * M, 1)
    );
    // Coming back to it is still the same loop, with everything in between.
    trace.tool(25, "pass", "npm test", "one", false);
    let loops = trace.loops(&[], &[]);
    assert_eq!(
        (loops.len(), loops[0].end_ms, loops[0].solved),
        (1, 25 * M, true)
    );
    assert_eq!(loops[0].your_attempts, 2);
}

#[test]
fn a_test_you_gave_up_on_does_not_swallow_the_next_one() {
    let mut trace = Trace::default();
    trace
        .tool(0, "fail", "npm test", "one", false)
        .prompt(1)
        .tool(3, "fail", "npm test", "one", false)
        .tool(10, "fail", "npm test", "two", false)
        .edit(12)
        .tool(14, "pass", "npm test", "two", false);
    let found: Vec<_> = trace
        .loops(&[], &[])
        .iter()
        .map(|l| (l.start_ms, l.end_ms, l.solved, l.your_attempts))
        .collect();
    assert_eq!(found, [(0, 3 * M, false, 1), (10 * M, 14 * M, true, 1)]);
    // A test picked out of a failing suite is still the suite's problem.
    let mut suite = Trace::default();
    suite
        .check(0, "fail")
        .edit(1)
        .tool(2, "fail", "npm test", "one", false)
        .edit(3)
        .check(4, "pass");
    let loops = suite.loops(&[], &[]);
    assert_eq!(
        (loops.len(), loops[0].solved, loops[0].your_attempts),
        (1, true, 2)
    );
}

#[test]
fn typing_between_two_runs_is_your_attempt_and_a_click_is_not() {
    for (length, attempts) in [(12_000, 1), (1_000, 0)] {
        let mut trace = Trace::default();
        trace.check(0, "fail").edit(2);
        let mut span = serde_json::to_value(&trace.0[1].envelope).unwrap();
        span["event_type"] = json!("human.activity.span");
        span["duration_ms"] = json!(length);
        span["payload"] = json!({"surface": "editor", "activity": "navigate"});
        trace.0[1] = Event::parse(&span).unwrap();
        trace.check(4, "pass");
        assert_eq!(trace.loops(&[], &[])[0].your_attempts, attempts);
    }
}

#[test]
fn a_long_break_ends_a_loop_and_other_tools_and_projects_stay_apart() {
    let mut trace = Trace::default();
    trace
        .check(0, "fail")
        .edit(1)
        .check(2, "fail")
        .tool(3, "fail", "tsc", "all", true)
        .push(
            4,
            B,
            "vscode",
            "artifact.change",
            "human",
            json!({"category": "source"}),
        )
        .tool(5, "pass", "tsc", "all", true)
        .check(40, "pass")
        .check(50, "fail")
        .edit(51)
        .check(52, "pass");
    let loops = trace.loops(&[], &[]);
    let found: Vec<_> = loops
        .iter()
        .map(|l| (l.tool.as_str(), l.solved, l.runs.len()))
        .collect();
    assert_eq!(
        found,
        [
            ("npm test", false, 2),
            ("tsc", true, 2),
            ("npm test", true, 2)
        ]
    );
    // The other project's edit changed nothing here.
    assert_eq!(loops[1].runs[1].edits, 0);
}

#[test]
fn a_single_failure_shows_only_while_it_may_still_be_worked_on() {
    let mut trace = Trace::default();
    trace.check(590, "fail");
    assert!(trace.loops(&[], &[])[0].active);
    let mut old = Trace::default();
    old.check(100, "fail");
    assert!(old.loops(&[], &[]).is_empty());
}

#[test]
fn overlapping_loops_never_count_a_second_twice_and_repeats_change_nothing() {
    let mut trace = Trace::default();
    trace
        .check(0, "fail")
        .tool(1, "fail", "tsc", "all", true)
        .edit(2)
        .check(6, "pass")
        .tool(8, "pass", "tsc", "all", true);
    let credit = [(A, span(0, 10))];
    let loops = trace.loops(&credit, &[]);
    assert_eq!(
        struggle_ms(&loops, &whole(&credit), span(0, 600))[&A],
        8 * M
    );
    // Only the part inside the window.
    assert_eq!(
        struggle_ms(&loops, &whole(&credit), span(4, 600))[&A],
        4 * M
    );
    let mut twice = Trace(trace.0.clone());
    twice.0.extend(trace.0.clone());
    twice.0.reverse();
    assert_eq!(twice.loops(&credit, &[]), loops);
}

#[test]
#[ignore = "manual release performance check"]
fn many_independent_check_loops() {
    let mut trace = Trace::default();
    let mut credit = Vec::new();
    let mut wall = Vec::new();
    for i in 0..4_000 {
        let at = i * 4;
        trace.check(at, "fail").edit(at + 1).check(at + 3, "pass");
        credit.push((A, span(at, at + 2), 500_000));
        wall.push(span(at + 1, at + 4));
    }
    let runtime = BTreeMap::from([(A, wall)]);
    let window = span(0, 16_000);
    let mut times = Vec::new();
    for _ in 0..7 {
        let start = std::time::Instant::now();
        let loops = problem_loops(&trace.0, &credit, &runtime, window.end);
        let ms = struggle_ms(&loops, &credit, window);
        times.push(start.elapsed());
        assert_eq!(loops.len(), 4_000);
        assert_eq!(ms[&A], 4_000 * M);
        assert!(
            loops
                .iter()
                .all(|l| l.your_ms == M && l.agent_alone_ms == M)
        );
    }
    times.sort();
    println!("4000 loops, median of seven: {:?}", times[3]);
}

#[test]
fn only_credible_human_typing_can_turn_an_agent_attempt_into_a_human_attempt() {
    let mut t = Trace::default();
    t.agent_check(0, "fail")
        .start(1)
        .edit(2)
        .agent_check(3, "pass");
    let mut event = serde_json::to_value(&t.0[2].envelope).unwrap();
    event["event_type"] = json!("human.activity.span");
    for (duration, typed, expected) in [(10_000, 0, 0), (60_000, 10_000, 0), (10_000, 10_000, 1)] {
        event["duration_ms"] = json!(duration);
        event["payload"] = json!({"surface":"editor","activity":"navigate","typed_ms":typed});
        t.0[2] = Event::parse(&event).unwrap();
        let found = t.loops(&[], &[]);
        assert_eq!((found[0].attempts, found[0].your_attempts), (1, expected));
    }
}

#[test]
fn unsorted_fractional_credit_and_overlapping_agents_match_a_millisecond_oracle() {
    let mut t = Trace::default();
    t.check(1, "fail")
        .edit(2)
        .tool(3, "fail", "tsc", "all", true)
        .edit(4)
        .check(5, "pass")
        .tool(6, "pass", "tsc", "all", true);
    let credit = [
        (A, Span::new(4 * M + 1, 7 * M), 333_333),
        (B, span(2, 3), 1_000_000),
        (A, Span::new(17, 2 * M), 500_000),
    ];
    let wall = BTreeMap::from([(A, vec![span(4, 7), span(1, 5)])]);
    let loops = problem_loops(&t.0, &credit, &wall, 8 * M);
    assert_eq!(loops.len(), 2);
    let counted = |window: Span| {
        (window.start..window.end)
            .filter(|&at| {
                credit.iter().any(|&(p, s, w)| {
                    let n = at - s.start;
                    let w = i64::from(w);
                    p == A && s.contains(at) && (n + 1) * w / 1_000_000 > n * w / 1_000_000
                })
            })
            .count() as i64
    };
    for l in &loops {
        assert_eq!(l.your_ms, counted(Span::new(l.start_ms, l.end_ms)));
        let alone = (l.start_ms..l.end_ms)
            .filter(|&at| !credit.iter().any(|c| c.1.contains(at)))
            .count();
        assert_eq!(l.agent_alone_ms, alone as i64);
    }
    let window = Span::new(M + 11, 6 * M - 13);
    assert_eq!(
        struggle_ms(&loops, &credit, window),
        BTreeMap::from([(A, counted(window))])
    );
}

#[test]
fn unrelated_passes_and_edits_do_not_complete_a_failed_task() {
    let mut t = Trace::default();
    t.check(0, "fail")
        .edit(1)
        .check(2, "pass")
        .check(3, "pass")
        .check(4, "fail");
    for e in &mut t.0 {
        e.envelope.root_task_id = tandem_events::Opaque::new("a");
    }
    t.0[1].envelope.root_task_id = tandem_events::Opaque::new("other");
    t.0[2].envelope.root_task_id = tandem_events::Opaque::new("other");
    t.0[3].envelope.device_id = B;
    let loops = t.loops(&[], &[]);
    assert_eq!(loops.len(), 1);
    assert!(!loops[0].solved);
    assert_eq!(loops[0].runs.len(), 2);
    assert_eq!(loops[0].attempts, 0);
}

#[test]
fn one_local_run_id_in_two_integrations_keeps_both_clocks() {
    let mut t = Trace::default();
    t.start(0).start(1).stop(2).stop(4);
    for e in &mut t.0[1..3] {
        e.envelope.source_id = serde_json::from_str("\"codex\"").unwrap();
    }
    let ledger = tandem_engine::compute(&t.0, &tandem_engine::Policy::published_strict(), 5 * M);
    assert_eq!(ledger.runs.len(), 2);
    assert_eq!(ledger.agent_wall[&A], [span(0, 4)]);
    assert_eq!(
        ledger
            .runs
            .iter()
            .find(|r| r.source == "codex")
            .unwrap()
            .active,
        [span(1, 2)]
    );
}

#[test]
fn same_named_tasks_in_two_producers_keep_independent_attempts() {
    let mut t = Trace::default();
    t.check(0, "fail")
        .agent_check(0, "fail")
        .edit(1)
        .agent_check(2, "pass")
        .check(3, "fail");
    for e in &mut t.0 {
        e.envelope.root_task_id = tandem_events::Opaque::new("same");
    }
    let loops = t.loops(&[], &[]);
    assert_eq!(loops.len(), 2);
    assert_eq!(loops.iter().filter(|l| l.solved).count(), 1);
    let agent = loops.iter().find(|l| l.solved).unwrap();
    let editor = loops.iter().find(|l| !l.solved).unwrap();
    assert_eq!((agent.your_attempts, agent.runs[1].edits), (0, 0));
    assert_eq!((editor.your_attempts, editor.runs[1].edits), (1, 1));
}
