// SPDX-License-Identifier: AGPL-3.0-only
//! What the events say about each other: repetition read from tool signatures, and checks tied to the changes of
//! their own run by revision. Nothing here reads a count a client reported about itself.

mod common;

use common::{Ev, M, S, T0, shuffled, trace};
use serde_json::json;
use tandem_features::{Segment, SegmentOptions, segment_finalized};

fn call(seq: u64, at: i64, run: &'static str, op: &str, signature: &str) -> Ev {
    Ev::new(seq, at, "agent.tool.start")
        .actor("agent")
        .run(run)
        .field("tool", json!("shell"))
        .field("operation_id", json!(op))
        .field("signature", json!(signature))
}

fn change(seq: u64, at: i64, run: &'static str, revision: &str, parent: Option<&str>) -> Ev {
    let ev = Ev::new(seq, at, "artifact.change")
        .actor("agent")
        .run(run)
        .field("category", json!("source"))
        .field("resource", json!("res-1"))
        .field("revision", json!(revision));
    match parent {
        Some(parent) => ev.field("parent_revision", json!(parent)),
        None => ev,
    }
}

fn check(seq: u64, at: i64, run: &'static str, revisions: &[&str]) -> Ev {
    Ev::new(seq, at, "test.result")
        .actor("agent")
        .run(run)
        .field("outcome", json!("pass"))
        .field("revisions", json!(revisions))
}

fn whole(list: &[Ev]) -> Vec<Segment> {
    segment_finalized(&trace(list), &SegmentOptions::default())
}

fn total(segments: &[Segment], read: impl Fn(&Segment) -> u32) -> u32 {
    segments.iter().map(read).sum()
}

fn story() -> Vec<Ev> {
    vec![
        call(1, T0, "r1", "op-1", "sig-a"),
        call(2, T0 + 2 * S, "r1", "op-2", "sig-a"),
        call(3, T0 + 4 * S, "r1", "op-3", "sig-b"),
        // The same signature in another run is a first call there, not a repeat.
        call(4, T0 + 5 * S, "r2", "op-4", "sig-a"),
        change(5, T0 + 6 * S, "r1", "rev-1", None),
        change(6, T0 + 8 * S, "r1", "rev-2", Some("rev-1")),
        check(7, T0 + 10 * S, "r1", &["rev-2"]),
        // Names a revision that run r1 produced, from run r2: another run's change is not this run's evidence.
        check(8, T0 + 12 * S, "r2", &["rev-2"]),
        // Names nothing, as an older recorder or an editor's check does.
        Ev::new(9, T0 + 14 * S, "test.result")
            .actor("agent")
            .run("r1")
            .field("outcome", json!("pass")),
    ]
}

#[test]
fn a_repeat_is_a_signature_the_same_run_already_had() {
    let out = whole(&story());
    assert_eq!(total(&out, |s| s.span.repeated_calls), 1);
}

#[test]
fn a_check_is_tied_only_to_changes_its_own_run_produced() {
    let out = whole(&story());
    assert_eq!(total(&out, |s| s.span.linked_checks), 1);
    assert_eq!(total(&out, |s| s.span.unlinked_checks), 2);
    assert_eq!(total(&out, |s| s.span.chained_changes), 1);
}

#[test]
fn arrival_order_changes_nothing() {
    let reference = whole(&story());
    for seed in 1..6 {
        let out = whole(&shuffled(story(), seed));
        assert_eq!(
            total(&out, |s| s.span.repeated_calls),
            total(&reference, |s| s.span.repeated_calls)
        );
        assert_eq!(
            total(&out, |s| s.span.linked_checks),
            total(&reference, |s| s.span.linked_checks)
        );
        assert_eq!(
            total(&out, |s| s.span.chained_changes),
            total(&reference, |s| s.span.chained_changes)
        );
    }
}

#[test]
fn a_check_after_a_long_quiet_gap_still_finds_the_change_it_names() {
    let out = whole(&[
        change(1, T0, "r1", "rev-1", None),
        check(2, T0 + 40 * M, "r1", &["rev-1"]),
    ]);
    assert_eq!(total(&out, |s| s.span.linked_checks), 1, "{out:?}");
}

#[test]
fn old_events_without_these_fields_count_as_unlinked_not_as_fraud() {
    let out = whole(&[Ev::new(1, T0, "test.result")
        .actor("agent")
        .run("r1")
        .field("outcome", json!("pass"))]);
    assert_eq!(total(&out, |s| s.span.linked_checks), 0);
    assert_eq!(total(&out, |s| s.span.unlinked_checks), 1);
    assert_eq!(
        total(&out, |s| s.span.checks_passed),
        1,
        "its pass still counts as a pass"
    );
}
