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

fn counts(out: &[Segment]) -> [u32; 5] {
    [
        total(out, |s| s.span.linked_checks),
        total(out, |s| s.span.related_checks),
        total(out, |s| s.span.unlinked_checks),
        total(out, |s| s.span.chained_changes),
        total(out, |s| s.span.truncated_checks),
    ]
}

#[test]
fn a_parent_run_that_tests_what_its_child_changed_is_related_not_unlinked() {
    let out = whole(&[
        change(1, T0, "child", "rev-1", None).parent("parent"),
        check(2, T0 + 10 * S, "parent", &["rev-1"]),
    ]);
    // Linked is for a run's own work. A relation the events report is a separate, weaker kind of link.
    assert_eq!(counts(&out), [0, 1, 0, 0, 0], "{out:?}");
}

#[test]
fn parallel_agents_under_one_root_task_may_test_each_others_changes() {
    let out = whole(&[
        change(1, T0, "a", "rev-1", None).task("root"),
        check(2, T0 + 10 * S, "b", &["rev-1"]).task("root"),
    ]);
    assert_eq!(counts(&out), [0, 1, 0, 0, 0]);
}

#[test]
fn runs_with_no_reported_relation_stay_apart_however_alike_they_look() {
    let out = whole(&[
        change(1, T0, "a", "rev-1", None).task("one"),
        check(2, T0 + 10 * S, "b", &["rev-1"]).task("two"),
        // Two runs that each claim to descend from the other: a relation as far as the events say, and one that
        // must neither loop nor panic.
        change(3, T0 + 20 * S, "c", "rev-9", None).parent("d"),
        check(4, T0 + 30 * S, "d", &["rev-9"]).parent("c"),
    ]);
    assert_eq!(counts(&out), [0, 1, 1, 0, 0], "{out:?}");
}

#[test]
fn a_human_run_check_is_unlinked_because_nothing_ties_it_to_a_run() {
    let human = Ev::new(2, T0 + 10 * S, "test.result")
        .actor("human")
        .field("outcome", json!("pass"))
        .field("revisions", json!(["rev-1"]));
    let out = whole(&[change(1, T0, "r1", "rev-1", None), human]);
    assert_eq!(counts(&out), [0, 0, 1, 0, 0]);
    assert_eq!(total(&out, |s| s.span.checks_passed), 1);
}

#[test]
fn a_check_is_tied_to_the_revision_it_named_not_to_changes_made_after_it() {
    let out = whole(&[
        change(1, T0, "r1", "rev-1", None),
        check(2, T0 + 10 * S, "r1", &["rev-1"]),
        change(3, T0 + 20 * S, "r1", "rev-2", Some("rev-1")),
        // Names the new revision before it exists, so there is nothing yet to link it to.
        check(4, T0 + 5 * S, "r1", &["rev-2"]),
        check(5, T0 + 30 * S, "r1", &["rev-2"]),
    ]);
    assert_eq!(counts(&out), [2, 0, 1, 1, 0], "{out:?}");
}

#[test]
fn a_failing_check_is_linked_like_a_passing_one() {
    let failing = Ev::new(2, T0 + 10 * S, "test.result")
        .actor("agent")
        .run("r1")
        .field("outcome", json!("fail"))
        .field("revisions", json!(["rev-1"]));
    let out = whole(&[change(1, T0, "r1", "rev-1", None), failing]);
    assert_eq!(counts(&out)[0], 1);
    assert_eq!(total(&out, |s| s.span.checks_failed), 1);
}

#[test]
fn a_reverted_change_continues_the_chain_and_comes_back_to_an_old_revision() {
    let out = whole(&[
        change(1, T0, "r1", "rev-1", None),
        change(2, T0 + 10 * S, "r1", "rev-2", Some("rev-1")),
        // The file is put back: its bytes, so its revision, are the first ones again.
        change(3, T0 + 20 * S, "r1", "rev-1", Some("rev-2")),
        check(4, T0 + 30 * S, "r1", &["rev-1"]),
    ]);
    assert_eq!(counts(&out), [1, 0, 0, 2, 0], "{out:?}");
}

#[test]
fn the_same_event_arriving_twice_is_counted_once() {
    let story = [
        change(1, T0, "r1", "rev-1", None),
        check(2, T0 + 10 * S, "r1", &["rev-1"]),
    ];
    let mut twice = story.to_vec();
    twice.extend(story.iter().cloned());
    assert_eq!(counts(&whole(&twice)), counts(&whole(&story)));
}

#[test]
fn a_check_with_a_cut_list_says_so_and_is_not_read_as_having_evaluated_nothing() {
    let named: Vec<String> = (0..8).map(|i| format!("rev-{i}")).collect();
    let refs: Vec<&str> = named.iter().map(String::as_str).collect();
    let cut = check(2, T0 + 10 * S, "r1", &refs).field("omitted_revisions", json!(5));
    // The change the run made first is one the cut list left out, so the check can name only what it kept.
    let out = whole(&[change(1, T0, "r1", "rev-0", None), cut]);
    assert_eq!(counts(&out), [1, 0, 0, 0, 1], "{out:?}");
}

#[test]
fn a_check_that_names_nothing_and_was_not_cut_is_simply_unlinked() {
    let out = whole(&[
        change(1, T0, "r1", "rev-1", None),
        Ev::new(2, T0 + 10 * S, "test.result")
            .actor("agent")
            .run("r1")
            .field("outcome", json!("pass")),
    ]);
    assert_eq!(counts(&out), [0, 0, 1, 0, 0]);
}

#[test]
fn a_replay_in_any_order_links_the_same() {
    let reference = counts(&whole(&story()));
    for seed in 10..16 {
        assert_eq!(counts(&whole(&shuffled(story(), seed))), reference);
    }
}
