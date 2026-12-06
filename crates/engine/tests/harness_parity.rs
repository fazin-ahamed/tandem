// SPDX-License-Identifier: AGPL-3.0-only
//! The same typed events earn the same credit whatever harness reported them (docs/v3-build.md 12.1: delegated-v2
//! keys on the events, not on the tool's name).

use serde_json::{Value, json};
use std::collections::BTreeSet;
use tandem_engine::credit::{Role, resolve};
use tandem_engine::{Ledger, Policy, Span, compute};
use tandem_events::Event;
use uuid::Uuid;

const M: i64 = 60_000;
const DAY: i64 = 24 * 60 * M;
const BASE: i64 = 20_700 * DAY;

fn project(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

/// One directed run of an agent that edited a file and tested it, then twenty minutes of your reading of that file.
fn events(harness: &str) -> Vec<Event> {
    let mut sequence = 0u128;
    let mut out = Vec::new();
    let mut push = |minute: i64, kind: &str, actor: &str, payload: Value, extra: Value| {
        sequence += 1;
        let mut envelope = json!({
            "schema_version": 1, "event_id": Uuid::from_u128(sequence), "device_id": Uuid::from_u128(9),
            "boot_id": Uuid::from_u128(8), "source_id": harness, "source_version": "1",
            "sequence": sequence as u64, "event_type": kind, "actor": actor,
            "actor_basis": "native_agent_event",
            "project_id": project(1), "project_basis": "workspace",
            "occurred_at_ms": BASE + minute * M, "root_task_id": "task-1", "payload": payload,
        });
        for (field, value) in extra.as_object().unwrap() {
            envelope[field] = value.clone();
        }
        out.push(Event::parse(&envelope).unwrap_or_else(|e| panic!("{e}: {envelope}")));
    };
    push(
        30,
        "human.prompt.submit",
        "human",
        json!({ "turn_id": "p1", "composition_ms": 600_000 }),
        json!({ "actor_basis": "observed_interaction" }),
    );
    push(
        30,
        "agent.run.start",
        "agent",
        json!({ "harness": harness }),
        json!({ "run_id": "r1" }),
    );
    for (index, (minute, tool, result)) in
        [(31, "edit", "ok"), (36, "shell", "ok"), (41, "test", "ok")]
            .into_iter()
            .enumerate()
    {
        let op = format!("op{index}");
        push(
            minute,
            "agent.tool.start",
            "agent",
            json!({ "tool": tool, "operation_id": op, "signature": format!("s{index}") }),
            json!({ "run_id": "r1" }),
        );
        push(
            minute + 1,
            "agent.tool.end",
            "agent",
            json!({ "tool": tool, "operation_id": op, "result": result }),
            json!({ "run_id": "r1" }),
        );
    }
    push(
        46,
        "artifact.change",
        "agent",
        json!({ "category": "source", "resource": "f" }),
        json!({ "run_id": "r1" }),
    );
    push(
        50,
        "agent.run.end",
        "agent",
        json!({ "status": "completed" }),
        json!({ "run_id": "r1" }),
    );
    push(
        55,
        "human.activity.span",
        "human",
        json!({ "surface": "editor", "activity": "evaluate" }),
        json!({ "duration_ms": (20 * M) as u64, "actor_basis": "observed_interaction" }),
    );
    out
}

fn ledger(harness: &str) -> Ledger {
    compute(&events(harness), &Policy::diminishing(), BASE + 10 * DAY)
}

#[test]
fn the_harness_name_changes_nothing_about_the_credit() {
    let claude = ledger("claude-code");
    for other in ["codex", "cursor", "gemini-cli", "adapter-kilo"] {
        let mine = ledger(other);
        assert_eq!(
            claude.totals(None, Span::new(0, i64::MAX / 4)),
            mine.totals(None, Span::new(0, i64::MAX / 4)),
            "{other} earned differently from Claude Code"
        );
        assert!(
            claude.totals(None, Span::new(0, i64::MAX / 4)).allowance_ms > 0,
            "the run should qualify at all"
        );
    }
}

/// The rule the credit solver applies is about roles and times, so it cannot see a harness either.
#[test]
fn resolution_does_not_depend_on_which_tool_ran() {
    let solved = || {
        resolve(
            &[
                tandem_engine::credit::Candidate {
                    span: Span::new(BASE + 20 * M, BASE + 30 * M),
                    project: project(1),
                    tier: tandem_engine::credit::Tier::Direct,
                    reason: tandem_engine::Reason::HumanActivity,
                    task: Some("task-1".into()),
                    role: Role::Direction,
                    qualified: true,
                    click: false,
                },
                tandem_engine::credit::Candidate {
                    span: Span::new(BASE + 51 * M, BASE + 61 * M),
                    project: project(1),
                    tier: tandem_engine::credit::Tier::Direct,
                    reason: tandem_engine::Reason::HumanActivity,
                    task: Some("task-1".into()),
                    role: Role::Evaluation,
                    qualified: true,
                    click: false,
                },
            ],
            &[tandem_engine::credit::Opportunity {
                span: Span::new(BASE + 30 * M, BASE + 50 * M),
                project: project(1),
                task: "task-1".into(),
                lane: tandem_engine::credit::Lane::Agent,
                run_start: BASE + 30 * M,
                run_end: BASE + 50 * M,
            }],
            &BTreeSet::new(),
            &[],
            &Policy::diminishing(),
        )
    };
    let r = solved();
    assert!(
        r.spans
            .iter()
            .any(|s| s.kind == tandem_engine::Kind::DelegationAllowance),
        "{r:?}"
    );
}
