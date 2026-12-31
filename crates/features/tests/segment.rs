// SPDX-License-Identifier: AGPL-3.0-only
//! Elementary segmentation: PRD §6.1.
//!
//! Segments are non-overlapping, they cut at a real observation boundary rather than at a clock
//! round number, and each one is read at three trailing scales. The online path is a separate
//! function from the finalized one, and `online_cutoff_never_reads_the_future` proves the difference
//! that matters: it may not use an event that had not arrived yet.

mod common;

use common::{Ev, H, M, S, T0, project, shuffled, trace};
use proptest::prelude::*;
use serde_json::json;
use std::collections::BTreeSet;
use tandem_features::{
    Boundary, DEFAULT_MAX_STRIDE_MS, DEFAULT_SCALES_MS, Gap, Segment, SegmentOptions, Trace, Uuid,
    segment_finalized, segment_online,
};

// ─────────────────────────── fixtures ───────────────────────────

fn prompt(seq: u64, at: i64) -> Ev {
    Ev::new(seq, at, "human.prompt.submit").actor("human")
}

fn span(seq: u64, at: i64, ms: u64) -> Ev {
    Ev::new(seq, at, "human.activity.span")
        .actor("human")
        .span_ms(ms)
}

fn quiet(seq: u64, at: i64) -> Ev {
    Ev::new(seq, at, "editor.heartbeat")
}

fn options() -> SegmentOptions {
    SegmentOptions::default()
}

fn segments(list: &[Ev]) -> Vec<Segment> {
    segment_finalized(&trace(list), &options())
}

// ─────────────────────────── shape ───────────────────────────

#[test]
fn segments_are_non_overlapping_and_hold_every_event_once() {
    let list = [
        span(1, T0, 4_000),
        prompt(2, T0 + 5 * S),
        Ev::new(3, T0 + 6 * S, "presence.change").field("state", json!("lock")),
        quiet(4, T0 + 7 * S),
        Ev::new(5, T0 + 20 * S, "focus.sample").field("focused", json!(false)),
        span(6, T0 + 21 * S, 3_000),
        Ev::new(7, T0 + 40 * S, "agent.run.start").run("run-1"),
        Ev::new(8, T0 + 41 * S, "agent.run.end").run("run-1"),
    ];
    let out = segments(&list);
    assert!(out.len() > 1, "nothing was cut: {out:?}");

    let mut seen: Vec<Uuid> = Vec::new();
    for pair in out.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        assert!(
            a.end_ms <= b.start_ms,
            "segments overlap: {}..{} then {}..{}",
            a.start_ms,
            a.end_ms,
            b.start_ms,
            b.end_ms
        );
        assert!(a.start_ms <= a.end_ms);
    }
    for (index, segment) in out.iter().enumerate() {
        assert_eq!(segment.index, index as u32, "indexes are positional");
        assert!(!segment.open, "a finalized pass has no provisional tail");
        assert!(!segment.span.gaps.contains(&Gap::Tail));
        seen.extend(segment.events.iter().copied());
    }
    let unique: BTreeSet<Uuid> = seen.iter().copied().collect();
    assert_eq!(
        unique.len(),
        seen.len(),
        "one event appeared in two segments"
    );
    let expected: BTreeSet<Uuid> = list.iter().map(Ev::event_id).collect();
    assert_eq!(unique, expected, "a segment dropped an event");
}

#[test]
fn an_empty_trace_segments_to_nothing() {
    assert!(segments(&[]).is_empty());
    assert!(segment_online(&trace(&[]).observations, T0, &options()).is_empty());
}

// ─────────────────────────── cuts ───────────────────────────

#[test]
fn an_observation_boundary_ends_a_segment() {
    let cases: Vec<(&str, Ev, Boundary)> = vec![
        (
            "lock",
            Ev::new(3, T0 + 6 * S, "presence.change").field("state", json!("lock")),
            Boundary::Lock,
        ),
        (
            "suspend",
            Ev::new(3, T0 + 6 * S, "presence.change").field("state", json!("suspend")),
            Boundary::Suspend,
        ),
        (
            "idle",
            Ev::new(3, T0 + 6 * S, "presence.change").field("state", json!("idle")),
            Boundary::Idle,
        ),
        (
            "focus lost",
            Ev::new(3, T0 + 6 * S, "focus.sample").field("focused", json!(false)),
            Boundary::FocusLost,
        ),
        (
            "focus gained",
            Ev::new(3, T0 + 6 * S, "focus.sample").field("focused", json!(true)),
            Boundary::FocusGained,
        ),
        (
            "agent started",
            Ev::new(3, T0 + 6 * S, "agent.run.start").run("run-1"),
            Boundary::AgentStarted,
        ),
        (
            "agent waiting",
            Ev::new(3, T0 + 6 * S, "agent.wait.start")
                .run("run-1")
                .field("reason", json!("approval")),
            Boundary::AgentWaiting,
        ),
    ];
    for (label, cutter, boundary) in cases {
        let list = [
            span(1, T0, 2_000),
            quiet(2, T0 + 3 * S),
            cutter,
            quiet(4, T0 + 9 * S),
        ];
        let out = segments(&list);
        assert_eq!(out.len(), 2, "{label}: expected a cut, got {out:?}");
        assert_eq!(out[0].cut, boundary, "{label}: wrong cut reason");
        assert_eq!(out[1].start_ms, T0 + 6 * S, "{label}");
        assert_eq!(
            out[1].events.len(),
            2,
            "{label}: the cutter joins the new segment"
        );
    }
}

#[test]
fn an_agent_run_ending_and_resuming_cuts_too() {
    let list = [
        Ev::new(1, T0, "agent.run.start").run("run-1"),
        Ev::new(2, T0 + 3 * S, "agent.tool.start").run("run-1"),
        Ev::new(3, T0 + 6 * S, "agent.run.end").run("run-1"),
        Ev::new(4, T0 + 9 * S, "agent.wait.start")
            .run("run-2")
            .field("reason", json!("approval")),
        Ev::new(5, T0 + 12 * S, "agent.wait.end").run("run-2"),
    ];
    let out = segments(&list);
    let cuts: Vec<Boundary> = out.iter().map(|segment| segment.cut).collect();
    // `cut` names the transition that ended the segment, so the last one is None.
    assert_eq!(
        cuts,
        vec![
            Boundary::AgentEnded,
            Boundary::AgentWaiting,
            Boundary::AgentResumed,
            Boundary::None
        ],
        "one cut per agent state change"
    );
}

#[test]
fn a_quiet_gap_wider_than_the_stride_starts_a_new_segment() {
    let inside = [quiet(1, T0), quiet(2, T0 + 14 * S)];
    assert_eq!(
        segments(&inside).len(),
        1,
        "14 s of quiet stays inside the stride"
    );

    let outside = [quiet(1, T0), quiet(2, T0 + 16 * S)];
    let out = segments(&outside);
    assert_eq!(out.len(), 2);
    assert_eq!(
        out[0].cut,
        Boundary::None,
        "a stride cut is not an observation boundary"
    );
    assert_eq!(DEFAULT_MAX_STRIDE_MS, 15_000);

    // The stride is a knob, not a constant baked into the cut.
    let tight = SegmentOptions {
        max_stride_ms: 1_000,
        ..Default::default()
    };
    let list = [quiet(1, T0), quiet(2, T0 + 2 * S), quiet(3, T0 + 4 * S)];
    assert_eq!(segment_finalized(&trace(&list), &tight).len(), 3);
    assert_eq!(segment_finalized(&trace(&list), &options()).len(), 1);
}

#[test]
fn a_long_span_holds_the_stride_together() {
    // Stride measures quiet time since an observation ended, so a 40 s span bridges the gap.
    let list = [span(1, T0, 40_000), quiet(2, T0 + 30 * S)];
    let out = segments(&list);
    assert_eq!(out.len(), 1, "{out:?}");
    assert_eq!(out[0].end_ms, T0 + 40 * S);
}

#[test]
fn a_project_change_cuts_without_a_boundary_or_a_gap() {
    let list = [
        quiet(1, T0).project(Some(project(1))),
        quiet(2, T0 + 4 * S).project(Some(project(2))),
    ];
    let out = segments(&list);
    assert_eq!(out.len(), 2);
    assert_eq!(out[0].projects, vec![project(1)]);
    assert_eq!(out[1].projects, vec![project(2)]);
    assert_eq!(
        out[0].cut,
        Boundary::None,
        "the project moved, nothing else happened"
    );
}

// ─────────────────────────── multiscale ───────────────────────────

#[test]
fn every_segment_is_read_at_three_trailing_scales() {
    assert_eq!(
        DEFAULT_SCALES_MS.to_vec(),
        vec![30_000u64, 120_000, 600_000]
    );
    let list = [
        prompt(1, T0),
        prompt(2, T0 + 20 * S),
        prompt(3, T0 + 90 * S),
        prompt(4, T0 + 5 * M),
        prompt(5, T0 + 9 * M),
    ];
    let out = segments(&list);
    assert_eq!(out.len(), 5, "a prompt is not a boundary, the stride cuts");
    for segment in &out {
        assert_eq!(segment.windows.len(), 3);
        let scales: Vec<u64> = segment
            .windows
            .iter()
            .map(|window| window.scale_ms)
            .collect();
        assert_eq!(scales, DEFAULT_SCALES_MS.to_vec(), "shortest first");
        for window in &segment.windows {
            assert_eq!(
                window.end_ms, segment.end_ms,
                "windows trail the segment end"
            );
            assert_eq!(window.start_ms, segment.start_ms - window.scale_ms as i64);
        }
        // A longer window can only see more, never less.
        let prompts: Vec<u32> = segment
            .windows
            .iter()
            .map(|window| window.prompts)
            .collect();
        assert!(
            prompts[0] <= prompts[1] && prompts[1] <= prompts[2],
            "{prompts:?}"
        );
        assert!(
            prompts[2] >= segment.span.prompts,
            "a window lost its own segment"
        );
    }

    // The 10-minute window on the last segment reaches back over the earlier prompts.
    let last = out.last().expect("segments");
    assert_eq!(last.span.prompts, 1, "the segment itself holds one prompt");
    assert_eq!(
        last.windows
            .iter()
            .map(|window| window.prompts)
            .collect::<Vec<u32>>(),
        vec![1, 1, 5],
        "30 s and 2 min back see only itself, 10 min back reaches the start of the trace"
    );

    // Without the multiscale pass the cuts are still there and the windows are not.
    let plain = SegmentOptions {
        multiscale: false,
        ..Default::default()
    };
    let out = segment_finalized(&trace(&list), &plain);
    assert_eq!(out.len(), 5);
    assert!(out.iter().all(|segment| segment.windows.is_empty()));
    assert!(
        out.iter()
            .all(|segment| segment.span.scale_ms == segment.duration_ms())
    );
}

// ─────────────────────────── coverage and gaps ───────────────────────────

#[test]
fn coverage_names_sources_and_marks_a_shared_origin() {
    // vscode and cursor are two integrations over one editor origin, so neither is independent proof.
    let list = [
        prompt(1, T0).source("vscode"),
        span(2, T0 + 2 * S, 2_000).source("cursor"),
    ];
    let out = segments(&list);
    assert_eq!(out.len(), 1, "one origin is not a reason to cut");
    let coverage = &out[0].span.coverage;
    let names: Vec<&str> = coverage.iter().map(|entry| entry.source.as_str()).collect();
    assert_eq!(names, vec!["cursor", "vscode"]);
    assert!(
        coverage.iter().all(|entry| entry.shared_origin),
        "both report from one editor: {coverage:?}"
    );
    assert!(coverage.iter().all(|entry| entry.observations == 1));

    // A daemon on its own is an independent origin.
    let list = [
        prompt(1, T0).source("vscode"),
        quiet(2, T0 + 2 * S).source("wakatime"),
    ];
    let out = segments(&list);
    let coverage = &out[0].span.coverage;
    assert_eq!(coverage.len(), 2, "{coverage:?}");
    assert!(
        coverage.iter().all(|entry| !entry.shared_origin),
        "two unrelated origins: {coverage:?}"
    );
    let daemon = coverage
        .iter()
        .find(|entry| entry.source.as_str() == "wakatime")
        .expect("source");
    assert_eq!(daemon.span_ms, 0, "a single instant covers no span");
}

#[test]
fn gaps_say_what_a_window_cannot_answer() {
    // A person typing, with no agent, no artifact and no check.
    let list = [span(1, T0, 5_000)];
    let out = segments(&list);
    let gaps = &out[0].span.gaps;
    assert!(
        !gaps.contains(&Gap::HumanSignal),
        "there was a human here: {gaps:?}"
    );
    assert!(gaps.contains(&Gap::Agent), "{gaps:?}");
    assert!(gaps.contains(&Gap::Artifact), "{gaps:?}");
    assert!(gaps.contains(&Gap::Check), "{gaps:?}");
    assert!(
        gaps.contains(&Gap::Presence),
        "no focus or presence event: {gaps:?}"
    );
    assert!(!gaps.contains(&Gap::Project), "one project: {gaps:?}");
    assert!(!gaps.contains(&Gap::Clock), "measured time: {gaps:?}");
    assert_eq!(out[0].span.human_ms, 5_000);
    assert_eq!(out[0].span.human_input, 1, "typing, counted, never read");

    // An agent alone: the missing human signal is a gap, not a claim about whether anyone was there.
    let list = [
        Ev::new(1, T0, "agent.run.start").run("run-1"),
        Ev::new(2, T0 + 10 * S, "agent.run.end").run("run-1"),
    ];
    let out = segments(&list);
    // The run end cuts, and the segment that started the run keeps its ten seconds.
    assert_eq!(out[0].span.agent_runs, 1);
    assert_eq!(out[0].span.agent_ms, 10_000);
    assert_eq!(
        out[0].span.active_ms, 10_000,
        "active is a union, never a sum"
    );
    assert!(
        out[0].span.gaps.contains(&Gap::HumanSignal),
        "{:?}",
        out[0].span.gaps
    );
    assert!(!out[0].span.gaps.contains(&Gap::Agent));

    // A reported time is a clock gap, not a discarded event.
    let list = [quiet(1, T0).actor_basis("inferred_correlation")];
    let out = segments(&list);
    assert!(
        out[0].span.gaps.contains(&Gap::Clock),
        "{:?}",
        out[0].span.gaps
    );

    // A window that spans no project cannot be attributed.
    let list = [Ev::new(1, T0, "presence.change")
        .project(None)
        .field("state", json!("active"))];
    let out = segments(&list);
    assert!(out[0].projects.is_empty());
    assert!(
        out[0].span.gaps.contains(&Gap::Project),
        "{:?}",
        out[0].span.gaps
    );
}

#[test]
fn overlapping_human_and_agent_time_is_counted_once_and_as_shared() {
    // Side by side: each side keeps its own time.
    let list = [
        span(1, T0, 10_000),
        Ev::new(2, T0 + 10 * S, "agent.run.start").run("run-1"),
        Ev::new(3, T0 + 20 * S, "agent.run.end").run("run-1"),
    ];
    let out = segments(&list);
    let total = |field: fn(&Segment) -> u64| out.iter().map(field).sum::<u64>();
    assert_eq!(total(|segment| segment.span.shared_ms), 0);
    assert_eq!(total(|segment| segment.span.human_ms), 10_000);
    assert_eq!(total(|segment| segment.span.agent_ms), 10_000);
    assert_eq!(total(|segment| segment.span.active_ms), 20_000);

    // Overlapping: shared time belongs to neither side alone and is counted once.
    let list = [
        span(1, T0, 10_000),
        Ev::new(2, T0, "agent.run.start").run("run-1"),
        Ev::new(3, T0 + 20 * S, "agent.run.end").run("run-1"),
    ];
    let out = segments(&list);
    let total = |field: fn(&Segment) -> u64| out.iter().map(field).sum::<u64>();
    assert_eq!(total(|segment| segment.span.shared_ms), 10_000);
    assert_eq!(
        total(|segment| segment.span.human_ms),
        0,
        "human time inside a run is shared"
    );
    assert_eq!(total(|segment| segment.span.agent_ms), 10_000);
    assert_eq!(
        total(|segment| segment.span.active_ms),
        20_000,
        "active never exceeds the wall clock"
    );
}

#[test]
fn an_unattended_run_and_a_real_absence_are_separate_numbers() {
    let list = [
        Ev::new(1, T0, "presence.change").field("state", json!("lock")),
        Ev::new(2, T0 + 1 * S, "agent.run.start").run("run-1"),
        Ev::new(3, T0 + 30 * S, "agent.run.end").run("run-1"),
        Ev::new(4, T0 + 31 * S, "presence.change").field("state", json!("unlock")),
    ];
    let out = segments(&list);
    let run = out
        .iter()
        .find(|segment| segment.span.agent_runs == 1)
        .expect("run segment");
    assert_eq!(
        run.span.unattended_ms, 29_000,
        "the agent worked while the machine was locked"
    );
    assert_eq!(run.span.agent_ms, 29_000);
    assert!(
        !run.span.gaps.contains(&Gap::Presence),
        "the lock and unlock describe this window even though neither fell inside it"
    );
    // The lock segment keeps the away time it opened, and it is not also counted as unattended.
    assert_eq!(out[0].span.away_ms, 1_000, "away until the run began");
    assert_eq!(out[0].span.unattended_ms, 0);
}

#[test]
fn checks_and_their_verdicts_are_counted_without_text() {
    let list = [
        Ev::new(1, T0, "test.result")
            .field("outcome", json!("pass"))
            .field("broad", json!(false)),
        Ev::new(2, T0 + 2 * S, "build.result")
            .field("outcome", json!("fail"))
            .field("broad", json!(false)),
        Ev::new(3, T0 + 4 * S, "terminal.run.end"),
    ];
    let out = segments(&list);
    assert_eq!(out.len(), 1, "a check is not a boundary");
    let span = &out[0].span;
    assert_eq!(
        span.checks, 2,
        "check results only, not a bare terminal run"
    );
    assert_eq!(span.checks_passed, 1);
    assert_eq!(span.checks_failed, 1);
    assert!(!span.gaps.contains(&Gap::Check));
    assert!(span.gaps.contains(&Gap::HumanSignal));
    let serialized = serde_json::to_string(&out).unwrap();
    assert!(
        !serialized.contains("op-3"),
        "an operation id has no business in a segment"
    );
}

// ─────────────────────────── determinism ───────────────────────────

#[test]
fn arrival_order_does_not_change_the_segments() {
    let list = [
        span(1, T0, 4_000),
        prompt(2, T0 + 5 * S),
        Ev::new(3, T0 + 6 * S, "presence.change").field("state", json!("lock")),
        Ev::new(4, T0 + 8 * S, "focus.sample").field("focused", json!(false)),
        Ev::new(5, T0 + 30 * S, "agent.run.start").run("run-1"),
        Ev::new(6, T0 + 50 * S, "artifact.change").field("category", json!("source")),
        quiet(7, T0 + 70 * S).source("wakatime"),
    ];
    let events = common::events(&list);
    let baseline = segment_finalized(&Trace::new(&events), &options());
    assert!(
        baseline.len() > 2,
        "the fixture is too small to prove anything"
    );
    for seed in 1..8u64 {
        let mixed = shuffled(events.clone(), seed);
        assert_eq!(
            segment_finalized(&Trace::new(&mixed), &options()),
            baseline,
            "seed {seed} changed the segmentation"
        );
    }
}

#[test]
fn an_exact_repeat_is_one_observation_and_a_conflicting_id_is_dropped() {
    let list = [span(1, T0, 4_000), prompt(2, T0 + 5 * S)];
    let events = common::events(&list);

    let mut repeated = events.clone();
    repeated.push(events[0].clone());
    let checked = Trace::new(&repeated);
    assert_eq!(checked.duplicates, 1, "the repeat was recognised");
    assert_eq!(checked.observations.len(), 2);
    assert_eq!(
        segment_finalized(&checked, &options()),
        segment_finalized(&Trace::new(&events), &options()),
        "a replay must not double a count"
    );

    // Same event id, different contents: neither version is trusted.
    let mut conflicted = events.clone();
    conflicted.push(
        Ev::new(2, T0 + 5 * S, "human.prompt.submit")
            .actor("human")
            .field("turn_id", json!("other-turn"))
            .build(),
    );
    conflicted.push(events[1].clone());
    conflicted.reverse();
    let checked = Trace::new(&conflicted);
    assert_eq!(
        checked.duplicates, 1,
        "repeats still count inside a conflict"
    );
    assert_eq!(checked.conflicted, vec![list[1].event_id()]);
    assert_eq!(
        checked.observations.len(),
        1,
        "the conflicting id was set aside"
    );
}

// ─────────────────────────── the online path ───────────────────────────

#[test]
fn the_online_pass_marks_only_its_tail_open() {
    let list = [
        span(1, T0, 2_000),
        quiet(2, T0 + 4 * S),
        Ev::new(3, T0 + 20 * S, "presence.change").field("state", json!("lock")),
        quiet(4, T0 + 24 * S),
    ];
    let observations = trace(&list).observations;
    let out = segment_online(&observations, T0 + 30 * S, &options());
    assert!(out.iter().all(|segment| segment.start_ms <= T0 + 30 * S));
    let open: Vec<u32> = out
        .iter()
        .filter(|segment| segment.open)
        .map(|segment| segment.index)
        .collect();
    assert_eq!(
        open,
        vec![out.len() as u32 - 1],
        "only the last segment may grow"
    );
    assert!(out.last().expect("segments").span.gaps.contains(&Gap::Tail));
    assert!(!out[0].span.gaps.contains(&Gap::Tail));

    // An hour earlier, the tail is a different segment with different contents.
    let earlier = segment_online(&observations, T0 + 10 * S, &options());
    assert_eq!(earlier.len(), 1);
    assert!(earlier[0].open);
    assert_eq!(
        earlier[0].events,
        vec![list[0].event_id(), list[1].event_id()]
    );
}

#[test]
fn a_cutoff_inside_a_quiet_gap_cuts_before_the_unseen_event() {
    let list = [quiet(1, T0), quiet(2, T0 + 40 * S)];
    let observations = trace(&list).observations;
    let out = segment_online(&observations, T0 + 20 * S, &options());
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].events, vec![list[0].event_id()]);
    assert!(out[0].open);
    assert_eq!(
        segment_online(&observations, T0 + 41 * S, &options()).len(),
        2
    );
}

/// A spread-out trace whose kinds and times vary, so a leak from the future shows up.
fn scattered(seed: u64, count: usize) -> Vec<Ev> {
    let step = 4i64 + (seed % 9) as i64;
    (0..count)
        .map(|i| {
            let seq = (i + 1) as u64;
            let at = T0 + (i as i64) * step * S;
            match (i + seed as usize) % 5 {
                0 => span(seq, at, 1_000 + (seq * 700) % 9_000),
                1 => prompt(seq, at),
                2 => quiet(seq, at).source("wakatime"),
                3 => Ev::new(seq, at, "presence.change")
                    .field("state", json!(if i % 2 == 0 { "active" } else { "lock" })),
                _ => Ev::new(seq, at, "agent.tool.start").run("run-1"),
            }
        })
        .collect()
}

#[test]
fn moving_the_cutoff_forward_never_moves_the_past() {
    let list = scattered(3, 40);
    let observations = trace(&list).observations;
    let mut previous: Vec<Segment> = Vec::new();
    for step in 1..=12i64 {
        let cutoff = T0 + step * 15 * S;
        let out = segment_online(&observations, cutoff, &options());
        assert!(
            out.iter().all(|segment| segment.start_ms <= cutoff),
            "cutoff {cutoff}: a segment started after it"
        );
        assert!(
            out.iter()
                .flat_map(|segment| segment.events.iter())
                .all(|id| observations
                    .iter()
                    .any(|observation| &observation.event_id == id
                        && observation.occurred_at_ms <= cutoff)),
            "cutoff {cutoff}: a later event was used"
        );
        // Segments that are already closed cannot change. The open tail may still absorb events,
        // because the cut that would end it has not arrived yet.
        let settled = previous.len().saturating_sub(1);
        assert!(out.len() >= settled, "cutoff {cutoff}: segments vanished");
        assert_eq!(
            &out[..settled.min(out.len())],
            &previous[..settled],
            "cutoff {cutoff}: a closed segment changed"
        );
        previous = out;
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// At a cutoff past every event the online pass must agree with the finalized one exactly. For
    /// any cutoff, events from after it must be invisible and the order they arrived in irrelevant.
    #[test]
    fn online_cutoff_never_reads_the_future(seed in 0u64..1_000, gap in 1i64..200) {
        let count = 12 + (seed % 20) as usize;
        let list = scattered(seed, count);
        let checked = trace(&list);

        let horizon = checked
            .observations
            .iter()
            .map(|observation| observation.end_ms)
            .max()
            .unwrap_or(T0);
        let whole = segment_online(&checked.observations, horizon, &options());
        let mut want = segment_finalized(&checked, &options());
        prop_assert_eq!(whole.len(), want.len());
        for segment in whole.iter().take(whole.len().saturating_sub(1)) {
            prop_assert!(!segment.open, "a closed segment was marked open");
            prop_assert!(!segment.span.gaps.contains(&Gap::Tail));
        }
        if let Some(last) = want.last_mut() {
            last.open = true;
            if !last.span.gaps.contains(&Gap::Tail) {
                last.span.gaps.push(Gap::Tail);
                last.span.gaps.sort();
            }
        }
        prop_assert_eq!(whole, want, "the online pass disagreed at the horizon");

        let cutoff = T0 + gap * S;
        let online = segment_online(&checked.observations, cutoff, &options());
        let arrived: BTreeSet<Uuid> = checked
            .observations
            .iter()
            .filter(|observation| observation.occurred_at_ms <= cutoff)
            .map(|observation| observation.event_id)
            .collect();
        for segment in &online {
            let used: BTreeSet<Uuid> = segment.events.iter().copied().collect();
            prop_assert!(
                arrived.is_superset(&used),
                "cutoff {cutoff}: used events from after it: {:?}",
                used.difference(&arrived).copied().collect::<Vec<Uuid>>()
            );
            prop_assert!(segment.start_ms <= cutoff, "cutoff {cutoff}: started later");
        }

        let mut with_future = checked.observations.clone();
        with_future.extend(
            Trace::new(&common::events(&scattered(seed.wrapping_add(7), count)))
                .observations
                .into_iter()
                .map(|mut observation| {
                    observation.occurred_at_ms = cutoff + H;
                    observation.end_ms = cutoff + H;
                    observation
                }),
        );
        prop_assert_eq!(
            segment_online(&with_future, cutoff, &options()),
            online.clone(),
            "events after the cutoff were read"
        );

        prop_assert_eq!(
            segment_online(&shuffled(checked.observations.clone(), seed), cutoff, &options()),
            online,
            "the arrival order changed the segmentation"
        );
    }
}
