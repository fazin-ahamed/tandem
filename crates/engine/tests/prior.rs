// SPDX-License-Identifier: AGPL-3.0-only
//! The experimental estimate. These prove its arithmetic and exclusions on made-up traces. They are no
//! evidence that its weights describe anyone's real work.

use proptest::prelude::*;
use serde_json::{Value, json};
use tandem_engine::prior::{Breakdown, estimate};
use tandem_engine::{DAY_MS, Policy, Span, compute};
use tandem_events::Event;
use uuid::Uuid;

const T0: i64 = 20_700 * DAY_MS + 36_000_000;
const M: i64 = 60_000;
const A: u128 = 0xA;
const B: u128 = 0xB;

#[derive(Default)]
struct Trace(Vec<Event>);

impl Trace {
    fn push(
        &mut self,
        at: i64,
        kind: &str,
        actor: &str,
        project: u128,
        payload: Value,
        extra: &[(&str, Value)],
    ) {
        let n = self.0.len() as u128 + 1;
        let mut envelope = json!({
            "schema_version": 1, "event_id": Uuid::from_u128(n << 8), "device_id": Uuid::from_u128(1),
            "boot_id": Uuid::from_u128(2), "source_id": "test", "source_version": "1", "sequence": n as u64,
            "event_type": kind, "actor": actor, "actor_basis": "observed_interaction",
            "project_basis": "workspace", "project_id": Uuid::from_u128(project),
            "occurred_at_ms": T0 + at, "payload": payload,
        });
        for (key, value) in extra {
            envelope[*key] = value.clone();
        }
        self.0
            .push(Event::parse(&envelope).unwrap_or_else(|e| panic!("{e}: {envelope}")));
    }

    fn edit(&mut self, at: i64, project: u128) {
        self.push(
            at,
            "artifact.change",
            "human",
            project,
            json!({"category": "source"}),
            &[],
        );
    }

    fn presence(&mut self, at: i64, state: &str) {
        self.push(
            at,
            "presence.change",
            "unknown",
            A,
            json!({ "state": state }),
            &[],
        );
    }

    fn read(&self, project: u128) -> Breakdown {
        estimate(Uuid::from_u128(9), &self.0, &Policy::strict(), T0 + 600 * M)
            .unwrap()
            .breakdown(Some(Uuid::from_u128(project)), window())
    }
}

fn window() -> Span {
    Span::new(T0 - M, T0 + 600 * M)
}

#[test]
fn counted_time_is_the_published_figure() {
    let mut t = Trace::default();
    for i in 0..10 {
        t.edit(i * M, A);
    }
    let strict = compute(&t.0, &Policy::strict(), T0 + 600 * M);
    let counted: i64 = strict.spans.iter().map(|s| s.span.len()).sum();
    assert!(counted > 0);
    assert_eq!(t.read(A).counted_ms, counted);
    assert_eq!(t.read(A).quiet_ms, 0);
}

#[test]
fn a_quiet_gap_between_your_own_work_earns_part_of_itself() {
    let mut t = Trace::default();
    t.edit(0, A);
    t.edit(4 * M, A);
    let got = t.read(A);
    // The gap is 4 minutes less the 20 second hold, at 70% halved because nothing was in front.
    assert_eq!(got.quiet_ms, (4 * M - 20_000) * 35 / 100);
    assert_eq!(got.delegated_ms, 0);
}

#[test]
fn a_gap_past_the_longest_weight_earns_nothing() {
    let mut t = Trace::default();
    t.edit(0, A);
    t.edit(16 * M, A);
    assert_eq!(t.read(A).quiet_ms, 0);
}

#[test]
fn a_lock_or_another_project_ends_the_thought() {
    let mut locked = Trace::default();
    locked.edit(0, A);
    locked.presence(M, "lock");
    locked.presence(2 * M, "unlock");
    locked.edit(4 * M, A);
    assert_eq!(locked.read(A).quiet_ms, 0);

    let mut elsewhere = Trace::default();
    elsewhere.edit(0, A);
    elsewhere.edit(2 * M, B);
    elsewhere.edit(4 * M, A);
    assert_eq!(elsewhere.read(A).quiet_ms, 0);
}

/// Prompt, a 30 minute run, then 2 minutes of looking at the result.
fn delegated(evaluate: bool) -> Trace {
    let mut t = Trace::default();
    let ids: &[(&str, Value)] = &[
        ("root_task_id", json!("task-1")),
        ("run_id", json!("run-1")),
    ];
    t.push(
        0,
        "human.prompt.submit",
        "human",
        A,
        json!({"turn_id": "t1", "composition_ms": 60_000}),
        ids,
    );
    t.push(
        1000,
        "agent.run.start",
        "agent",
        A,
        json!({"harness": "claude"}),
        ids,
    );
    for i in 1..30 {
        t.push(
            i * M,
            "agent.tool.start",
            "agent",
            A,
            json!({"tool": "edit", "operation_id": format!("op-{i}")}),
            ids,
        );
        t.push(
            i * M + 1000,
            "agent.tool.end",
            "agent",
            A,
            json!({"tool": "edit", "operation_id": format!("op-{i}"), "result": "ok"}),
            ids,
        );
    }
    t.push(
        30 * M,
        "agent.run.end",
        "agent",
        A,
        json!({"status": "completed"}),
        ids,
    );
    if evaluate {
        let task: &[(&str, Value)] = &[
            ("root_task_id", json!("task-1")),
            ("duration_ms", json!(120_000)),
        ];
        t.push(
            31 * M,
            "human.activity.span",
            "human",
            A,
            json!({"surface": "editor", "activity": "evaluate"}),
            task,
        );
    }
    t
}

#[test]
fn a_run_you_directed_and_judged_earns_its_weight_and_an_unjudged_one_waits() {
    let judged = delegated(true).read(A);
    assert!(
        judged.delegated_ms > 13 * M && judged.delegated_ms <= 15 * M,
        "{judged:?}"
    );
    assert_eq!(judged.pending_ms, 0);

    let waiting = delegated(false).read(A);
    assert_eq!(waiting.delegated_ms, 0, "{waiting:?}");
    assert!(waiting.pending_ms > 25 * M, "{waiting:?}");
}

/// The higher weight is for working on what that run produced, not on anything else in the project.
#[test]
fn only_work_on_the_runs_own_task_raises_its_weight() {
    let base = delegated(true).read(A).delegated_ms;
    for (ids, raised) in [
        (vec![("root_task_id", json!("task-1"))], true),
        (vec![("root_task_id", json!("task-2"))], false),
        (vec![], false),
    ] {
        let mut t = delegated(true);
        t.push(
            40 * M,
            "artifact.change",
            "human",
            A,
            json!({"category": "source"}),
            &ids,
        );
        let got = t.read(A).delegated_ms;
        assert_eq!(got > base, raised, "{ids:?}: {got} against {base}");
    }
}

proptest! {
    #[test]
    fn never_more_than_elapsed_and_ranges_add_up(
        steps in prop::collection::vec((1i64..20 * 60, prop::bool::ANY), 1..25),
        cut in 0i64..500 * 60,
    ) {
        let mut t = Trace::default();
        let mut at = 0;
        for (seconds, other) in steps {
            at += seconds * 1000;
            t.edit(at, if other { B } else { A });
        }
        let got = estimate(Uuid::from_u128(9), &t.0, &Policy::strict(), T0 + 600 * M).unwrap();
        let all = got.breakdown(None, window());
        prop_assert!(all.total_ms() <= at + M);
        let mid = T0 + cut * 1000;
        let left = got.breakdown(None, Span::new(window().start, mid));
        let right = got.breakdown(None, Span::new(mid, window().end));
        prop_assert_eq!(left.total_ms() + right.total_ms(), all.total_ms());
    }
}
