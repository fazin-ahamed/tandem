// SPDX-License-Identifier: AGPL-3.0-only
//! What the proposed strict rules count, next to what today's count for the same events.

use serde_json::{Value, json};
use tandem_engine::{DAY_MS, Policy, Span, compute};
use tandem_events::Event;
use uuid::Uuid;

const T0: i64 = 20_700 * DAY_MS;
const S: i64 = 1000;
const M: i64 = 60 * S;
const APP: Uuid = Uuid::from_u128(0xA);
const SITE: Uuid = Uuid::from_u128(0xB);

#[derive(Default)]
struct Trace(Vec<Event>);

impl Trace {
    fn push(
        &mut self,
        at: i64,
        source: &str,
        kind: &str,
        actor: &str,
        project: Uuid,
        length: Option<i64>,
        payload: Value,
    ) -> &mut Self {
        let n = self.0.len() as u128 + 1;
        let mut event = json!({
            "schema_version": 1, "event_id": Uuid::from_u128(n), "device_id": Uuid::from_u128(7),
            "boot_id": Uuid::from_u128(8), "source_id": source, "source_version": "test", "sequence": n,
            "event_type": kind, "actor": actor, "actor_basis": "observed_interaction", "project_id": project,
            "project_basis": "local_root", "occurred_at_ms": T0 + at, "payload": payload,
        });
        if let Some(length) = length {
            event["duration_ms"] = json!(length);
        }
        if source == "claude" {
            event["root_task_id"] = json!(format!("t-{project}"));
        }
        if kind.starts_with("agent.run") {
            event["run_id"] = json!(format!("r-{project}"));
        }
        self.0.push(Event::parse(&event).unwrap());
        self
    }

    fn prompt(&mut self, at: i64, project: Uuid, typed: Option<i64>) -> &mut Self {
        let mut payload = json!({"turn_id": "t"});
        if let Some(typed) = typed {
            payload["composition_ms"] = json!(typed);
        }
        self.push(
            at,
            "claude",
            "human.prompt.submit",
            "human",
            project,
            None,
            payload,
        )
    }

    fn run(&mut self, from: i64, to: i64, project: Uuid, words: u32) -> &mut Self {
        self.push(
            from,
            "claude",
            "agent.run.start",
            "agent",
            project,
            None,
            json!({"harness": "claude"}),
        )
        .push(
            to,
            "claude",
            "agent.run.end",
            "agent",
            project,
            None,
            json!({"status": "completed", "visible_words": words}),
        )
    }

    fn input(&mut self, at: i64, activity: &str, length: i64, project: Uuid) -> &mut Self {
        let payload = json!({"surface": "editor", "activity": activity});
        self.push(
            at,
            "vscode",
            "human.activity.span",
            "human",
            project,
            Some(length),
            payload,
        )
    }

    /// Seconds counted inside a window, by today's rules and the proposed ones.
    fn seconds(&self, from: i64, to: i64) -> (i64, i64) {
        let count = |policy: &Policy| {
            let ledger = compute(&self.0, policy, T0 + DAY_MS);
            for pair in ledger.spans.windows(2) {
                assert!(
                    pair[0].span.end <= pair[1].span.start,
                    "a second counted twice"
                );
            }
            ledger.totals(None, Span::new(T0 + from, T0 + to)).credit_ms / S
        };
        (count(&Policy::strict()), count(&Policy::strict_v2()))
    }
}

#[test]
fn a_nudged_mouse_in_an_open_editor_earns_nothing() {
    let mut trace = Trace::default();
    for i in 0..360 {
        trace.input(i * 10 * S, "other", S, APP);
    }
    let (now, proposed) = trace.seconds(0, 60 * M);
    assert_eq!(proposed, 0);
    assert!(now > 3_500, "{now}");
}

#[test]
fn prompts_nobody_typed_earn_nothing() {
    let mut trace = Trace::default();
    for i in 0..30 {
        let at = i * 2 * M;
        trace.prompt(at, APP, Some(0)).run(at, at + M, APP, 400);
    }
    let (now, proposed) = trace.seconds(-M, 61 * M);
    assert_eq!(proposed, 0);
    assert!(now > 600, "{now}");
}

#[test]
fn writing_a_prompt_counts_for_as_long_as_it_took() {
    let mut trace = Trace::default();
    trace.prompt(5 * M, APP, Some(70 * S));
    let before = trace.seconds(0, 5 * M);
    assert_eq!(before, (70, 70));
}

#[test]
fn a_reply_is_read_right_before_you_act_on_it() {
    let mut trace = Trace::default();
    // The agent finished while you were out for lunch. 230 words take a minute.
    trace
        .prompt(0, APP, Some(20 * S))
        .run(0, 5 * M, APP, 230)
        .prompt(50 * M, APP, Some(20 * S));
    let lunch = trace.seconds(5 * M + 30 * S, 47 * M);
    assert_eq!(lunch.1, 0);
    let back = trace.seconds(47 * M, 50 * M - 20 * S);
    assert!((60..=75).contains(&back.1), "{back:?}");
}

#[test]
fn an_agent_working_is_not_you_waiting() {
    let mut trace = Trace::default();
    trace
        .prompt(0, APP, Some(10 * S))
        .run(0, 100 * S, APP, 20)
        .prompt(110 * S, APP, Some(5 * S));
    // The hold after sending, and nothing for the rest of the run.
    assert!(trace.seconds(20 * S, 95 * S).1 <= 5);
}

#[test]
fn working_in_one_project_is_not_reading_in_another() {
    let mut trace = Trace::default();
    trace
        .prompt(0, APP, Some(10 * S))
        .run(0, 10 * M, APP, 2_300);
    trace
        .prompt(11 * M, SITE, Some(10 * S))
        .run(11 * M, 14 * M, SITE, 40);
    trace.prompt(20 * M, APP, Some(10 * S));
    let ledger = compute(&trace.0, &Policy::strict_v2(), T0 + DAY_MS);
    let overlap = ledger
        .spans
        .iter()
        .filter(|s| {
            s.project == APP && s.span.start < T0 + 11 * M && s.span.end > T0 + 10 * M + 50 * S
        })
        .count();
    assert_eq!(overlap, 0, "that was a prompt to the other project");
}

#[test]
fn time_moving_through_files_needs_work_near_it() {
    let mut alone = Trace::default();
    let mut near = Trace::default();
    near.prompt(0, APP, Some(10 * S));
    for i in 1..12 {
        alone.input(i * 30 * S, "navigate", S, APP);
        near.input(i * 30 * S, "navigate", S, APP);
    }
    assert_eq!(alone.seconds(0, 10 * M).1, 0);
    assert!(
        near.seconds(0, 10 * M).1 > 300,
        "{:?}",
        near.seconds(0, 10 * M)
    );
}
