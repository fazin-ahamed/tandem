// SPDX-License-Identifier: AGPL-3.0-only
//! PRD v3 acceptance cases (section 21) and addendum cases (section 12), run on real event envelopes.

use proptest::prelude::*;
use serde_json::{Value, json};
use tandem_engine::{DAY_MS, Kind, Ledger, Policy, Reason, Span, Status, compute};
use tandem_events::Event;
use uuid::Uuid;

const T0: i64 = 20_700 * DAY_MS + 36_000_000; // 10:00 UTC on a fixed day
const S: i64 = 1000;
const M: i64 = 60 * S;

fn a() -> Uuid {
    Uuid::from_u128(0xA)
}
fn b() -> Uuid {
    Uuid::from_u128(0xB)
}

#[derive(Default)]
struct Trace {
    events: Vec<Event>,
    sequence: u64,
}

impl Trace {
    fn push(
        &mut self,
        device: u128,
        at: i64,
        kind: &str,
        actor: &str,
        project: Option<Uuid>,
        payload: Value,
    ) {
        self.sequence += 1;
        let mut envelope = json!({
            "schema_version": 1, "event_id": Uuid::from_u128(u128::from(self.sequence) << 8), "device_id": Uuid::from_u128(device),
            "boot_id": Uuid::from_u128(device + 1), "source_id": "test", "source_version": "1", "sequence": self.sequence,
            "event_type": kind, "actor": actor, "actor_basis": "observed_interaction", "project_basis": "workspace",
            "occurred_at_ms": at, "payload": payload,
        });
        if let Some(p) = project {
            envelope["project_id"] = json!(p);
        }
        if kind == "human.activity.span" {
            envelope["duration_ms"] = json!(1);
        }
        self.events
            .push(Event::parse(&envelope).unwrap_or_else(|e| panic!("{e}: {envelope}")));
    }

    fn with(&mut self, extra: &[(&str, Value)]) {
        let last = self.events.pop().unwrap();
        let mut envelope = serde_json::to_value(&last.envelope).unwrap();
        for (key, value) in extra {
            envelope[*key] = value.clone();
        }
        self.events.push(Event::parse(&envelope).unwrap());
    }

    /// A direct edit observation.
    fn edit(&mut self, at: i64, project: Uuid) {
        self.push(
            1,
            at,
            "artifact.change",
            "human",
            Some(project),
            json!({"category": "source"}),
        );
    }

    fn typing(&mut self, at: i64, ms: i64, project: Uuid) {
        self.push(
            1,
            at,
            "human.activity.span",
            "human",
            Some(project),
            json!({"surface": "editor", "activity": "edit"}),
        );
        let mut envelope = serde_json::to_value(&self.events.pop().unwrap().envelope).unwrap();
        envelope["duration_ms"] = json!(ms);
        self.events.push(Event::parse(&envelope).unwrap());
    }

    fn heartbeat(&mut self, at: i64, project: Uuid, actor: &str) {
        self.push(
            1,
            at,
            "editor.heartbeat",
            actor,
            Some(project),
            json!({"write": false}),
        );
    }

    fn agent(&mut self, at: i64, kind: &str, run: &str, payload: Value, project: Uuid) {
        self.push(1, at, kind, "agent", Some(project), payload);
        self.with(&[("run_id", json!(run))]);
    }

    fn run(&mut self, from: i64, to: i64, run: &str, project: Uuid) {
        self.agent(
            from,
            "agent.run.start",
            run,
            json!({"harness": "claude-code"}),
            project,
        );
        self.agent(
            to,
            "agent.run.end",
            run,
            json!({"status": "completed"}),
            project,
        );
    }

    fn compute(&self) -> Ledger {
        compute(&self.events, &Policy::strict(), T0 + 3 * DAY_MS)
    }

    fn ms(&self, project: Uuid) -> i64 {
        self.compute().totals(Some(project), everything()).credit_ms
    }
}

fn everything() -> Span {
    Span::new(T0 - 10 * DAY_MS, T0 + 10 * DAY_MS)
}

fn disjoint(ledger: &Ledger) {
    for pair in ledger.spans.windows(2) {
        assert!(
            pair[0].span.end <= pair[1].span.start,
            "two credited moments overlap: {pair:?}"
        );
    }
}

#[test]
fn a09_interleaved_projects_never_share_a_moment() {
    let mut t = Trace::default();
    for i in 0..30 {
        let project = [a(), b()][i % 2];
        t.edit(T0 + i as i64 * 10 * S, project);
    }
    let ledger = t.compute();
    disjoint(&ledger);
    let total = ledger.totals(None, everything()).credit_ms;
    // Each edit is held for at most 20 s, and the next edit elsewhere cuts the hold at 10 s.
    assert_eq!(total, 29 * 10 * S + 20 * S);
}

#[test]
fn a10_a11_devices_union_one_project_and_conflict_across_two() {
    let mut same = Trace::default();
    same.typing(T0, 10 * M, a());
    same.push(
        2,
        T0,
        "human.activity.span",
        "human",
        Some(a()),
        json!({"surface": "design", "activity": "design"}),
    );
    same.with(&[("duration_ms", json!(10 * M))]);
    assert_eq!(same.ms(a()), 10 * M);

    let mut split = Trace::default();
    split.typing(T0, 10 * M, a());
    split.push(
        2,
        T0,
        "human.activity.span",
        "human",
        Some(b()),
        json!({"surface": "design", "activity": "design"}),
    );
    split.with(&[("duration_ms", json!(10 * M))]);
    let ledger = split.compute();
    assert_eq!(ledger.totals(None, everything()).credit_ms, 0);
    assert_eq!(ledger.conflicts.len(), 1);
    assert_eq!(ledger.projects[&a()].status, Status::Limited);
}

#[test]
fn a18_agent_writes_are_not_human_time() {
    let mut t = Trace::default();
    for i in 0..20 {
        t.heartbeat(T0 + i * 60 * S, a(), "agent");
        t.push(
            1,
            T0 + i * 60 * S + S,
            "artifact.change",
            "agent",
            Some(a()),
            json!({"category": "source"}),
        );
    }
    assert_eq!(t.ms(a()), 0);
}

#[test]
fn a19_i11_human_work_during_an_agent_run_counts_in_full() {
    let mut t = Trace::default();
    t.run(T0, T0 + 30 * M, "r1", a());
    t.typing(T0 + 5 * M, 20 * M, a());
    let totals = t.compute().totals(Some(a()), everything());
    assert_eq!(
        (
            totals.credit_ms,
            totals.agent_wall_ms,
            totals.agent_alongside_ms
        ),
        (20 * M, 30 * M, 20 * M)
    );
}

#[test]
fn a22_a23_waits_are_not_execution_and_a_lost_run_has_a_finite_tail() {
    let mut t = Trace::default();
    t.agent(
        T0,
        "agent.run.start",
        "r1",
        json!({"harness": "codex"}),
        a(),
    );
    t.agent(
        T0 + 2 * M,
        "agent.wait.start",
        "r1",
        json!({"reason": "approval"}),
        a(),
    );
    t.agent(T0 + 12 * M, "agent.wait.end", "r1", json!({}), a());
    t.agent(
        T0 + 13 * M,
        "agent.run.end",
        "r1",
        json!({"status": "completed"}),
        a(),
    );
    assert_eq!(
        t.compute().totals(Some(a()), everything()).agent_wall_ms,
        3 * M
    );

    let mut lost = Trace::default();
    lost.agent(
        T0,
        "agent.run.start",
        "r2",
        json!({"harness": "codex"}),
        a(),
    );
    lost.agent(
        T0 + 5 * M,
        "agent.tool.start",
        "r2",
        json!({"tool": "shell", "operation_id": "o1"}),
        a(),
    );
    let ledger = lost.compute();
    assert_eq!(
        ledger.totals(Some(a()), everything()).agent_wall_ms,
        5 * M + 60 * S
    );
    assert!(ledger.runs[0].uncertain_tail);
}

#[test]
fn a24_i10_an_overnight_run_is_recorded_and_earns_nothing() {
    let mut t = Trace::default();
    t.edit(T0, a());
    t.run(T0 + M, T0 + 8 * 3_600 * S, "night", a());
    let totals = t.compute().totals(Some(a()), everything());
    assert_eq!(totals.credit_ms, 20 * S);
    assert_eq!(totals.agent_wall_ms, 8 * 3_600 * S - M);
}

#[test]
fn a25_a41_no_evaluation_means_no_allowance_even_in_the_shadow_policy() {
    let mut t = Trace::default();
    t.push(
        1,
        T0,
        "human.prompt.submit",
        "human",
        Some(a()),
        json!({"turn_id": "t1", "composition_ms": 60_000}),
    );
    t.with(&[("root_task_id", json!("task1"))]);
    t.agent(
        T0 + S,
        "agent.run.start",
        "r1",
        json!({"harness": "claude-code"}),
        a(),
    );
    t.with(&[("root_task_id", json!("task1"))]);
    t.agent(
        T0 + 30 * M,
        "agent.run.end",
        "r1",
        json!({"status": "completed"}),
        a(),
    );
    let delegated = compute(&t.events, &Policy::delegated(), T0 + DAY_MS);
    assert_eq!(delegated.totals(Some(a()), everything()).allowance_ms, 0);
    t.push(
        1,
        T0 + 40 * M,
        "human.intervention",
        "human",
        Some(a()),
        json!({"kind": "review"}),
    );
    t.with(&[("root_task_id", json!("task1"))]);
    let evaluated = compute(&t.events, &Policy::delegated(), T0 + DAY_MS);
    let totals = evaluated.totals(Some(a()), everything());
    assert!(
        totals.allowance_ms > 0 && totals.allowance_ms <= totals.direct_ms / 4 + 1,
        "{totals:?}"
    );
    assert!(
        evaluated
            .spans
            .iter()
            .any(|s| s.kind == Kind::DelegationAllowance && s.reason == Reason::PolicyDelegation)
    );
    // The canonical policy never adds it.
    assert_eq!(t.compute().totals(Some(a()), everything()).allowance_ms, 0);
}

#[test]
fn a26_quiet_reading_needs_focus_and_a_following_action() {
    let read = |focus: bool, reply_words: u32, next: Option<i64>| {
        let mut t = Trace::default();
        t.run(T0, T0 + M, "r1", a());
        let last = t.events.pop().unwrap();
        let mut envelope = serde_json::to_value(&last.envelope).unwrap();
        envelope["payload"]["visible_words"] = json!(reply_words);
        t.events.push(Event::parse(&envelope).unwrap());
        if focus {
            t.push(
                1,
                T0 + M + 5 * S,
                "focus.sample",
                "unknown",
                Some(a()),
                json!({"surface": "ai_chat", "focused": true}),
            );
        }
        if let Some(at) = next {
            t.edit(at, a());
        }
        t.ms(a())
    };
    // 230 words: up to 60 s + 10 s of reading, ending at the next action.
    assert_eq!(read(true, 230, Some(T0 + M + 60 * S)), 60 * S + 20 * S);
    assert_eq!(
        read(false, 230, Some(T0 + M + 60 * S)),
        20 * S,
        "without focus there's no reading credit"
    );
    assert_eq!(
        read(true, 230, None),
        0,
        "nothing after it, so nothing counts"
    );
    assert_eq!(
        read(true, 20, Some(T0 + M + 60 * S)),
        20 * S,
        "a short reply can't explain a long gap"
    );
}

#[test]
fn a27_a28_a_long_silence_is_never_filled_by_a_later_commit() {
    let mut t = Trace::default();
    t.edit(T0, a());
    t.push(
        1,
        T0 + 40 * M,
        "git.commit",
        "human",
        Some(a()),
        json!({"reference": "abc123"}),
    );
    t.edit(T0 + 40 * M, a());
    assert_eq!(t.ms(a()), 40 * S);
}

#[test]
fn short_two_sided_gaps_bridge_and_sleep_or_another_project_stop_them() {
    let mut t = Trace::default();
    t.edit(T0, a());
    t.edit(T0 + 100 * S, a());
    assert_eq!(t.ms(a()), 120 * S);
    let mut slept = Trace::default();
    slept.edit(T0, a());
    slept.push(
        1,
        T0 + 10 * S,
        "presence.change",
        "unknown",
        None,
        json!({"state": "suspend"}),
    );
    slept.push(
        1,
        T0 + 90 * S,
        "presence.change",
        "unknown",
        None,
        json!({"state": "resume"}),
    );
    slept.edit(T0 + 100 * S, a());
    assert_eq!(slept.ms(a()), 10 * S + 20 * S);
    let mut away = Trace::default();
    away.edit(T0, a());
    away.push(
        1,
        T0 + 40 * S,
        "focus.sample",
        "unknown",
        Some(b()),
        json!({"surface": "editor", "focused": true}),
    );
    away.edit(T0 + 100 * S, a());
    assert_eq!(away.ms(a()), 40 * S);
}

#[test]
fn a_bare_approval_never_closes_a_quiet_gap_and_never_breaks_one() {
    let click = |t: &mut Trace, at: i64| {
        t.push(
            1,
            at,
            "human.intervention",
            "human",
            Some(a()),
            json!({"kind": "approve"}),
        );
    };
    let strict = |t: &Trace| {
        compute(&t.events, &Policy::strict(), T0 + 60 * M)
            .totals(None, everything())
            .credit_ms
    };
    // An edit, then an approval 100 s later: each counts for its own 20 s. The wait between them doesn't.
    let mut waited = Trace::default();
    waited.edit(T0, a());
    click(&mut waited, T0 + 100 * S);
    assert_eq!(strict(&waited), 40 * S);
    // The same before an edit.
    let mut after = Trace::default();
    click(&mut after, T0);
    after.edit(T0 + 100 * S, a());
    assert_eq!(strict(&after), 40 * S);
    // Two edits that would bridge still do, with an approval between them: from the first to the end of the second.
    let mut between = Trace::default();
    between.edit(T0, a());
    click(&mut between, T0 + 50 * S);
    between.edit(T0 + 100 * S, a());
    assert_eq!(strict(&between), 120 * S);
}

#[test]
fn wakatime_heartbeats_bridge_two_minutes_at_most_and_stay_labelled() {
    let mut t = Trace::default();
    t.heartbeat(T0, a(), "unknown");
    t.heartbeat(T0 + 100 * S, a(), "unknown");
    t.heartbeat(T0 + 300 * S, a(), "unknown");
    let ledger = t.compute();
    assert_eq!(ledger.totals(Some(a()), everything()).credit_ms, 100 * S);
    assert_eq!(ledger.spans[0].reason, Reason::LegacyHeartbeat);
    assert!(
        ledger.projects[&a()]
            .reasons
            .contains(&Reason::LegacyHeartbeat)
    );
}

#[test]
fn a43_i01_i02_duplicates_count_once_and_conflicts_never() {
    let mut t = Trace::default();
    t.typing(T0, 5 * M, a());
    let once = t.compute();
    let mut twice = t.events.clone();
    twice.extend(t.events.clone());
    let again = compute(&twice, &Policy::strict(), T0 + 3 * DAY_MS);
    assert_eq!(
        (once.digest.clone(), once.spans.clone()),
        (again.digest.clone(), again.spans.clone())
    );
    assert!(again.findings.iter().any(|f| f.reason == Reason::Duplicate));
    let mut envelope = serde_json::to_value(&t.events[0].envelope).unwrap();
    envelope["duration_ms"] = json!(50 * M);
    let mut conflicted = t.events.clone();
    conflicted.push(Event::parse(&envelope).unwrap());
    let ledger = compute(&conflicted, &Policy::strict(), T0 + 3 * DAY_MS);
    assert_eq!(
        ledger.totals(None, everything()).credit_ms,
        0,
        "neither version is trusted"
    );
    assert_eq!(ledger.projects.get(&a()).map(|p| p.status), None);
    assert!(
        ledger
            .findings
            .iter()
            .any(|f| f.reason == Reason::ConflictingEventPayload)
    );
}

#[test]
fn input_fingerprints_include_conflicts_but_not_delivery_order_or_retries() {
    use tandem_engine::input_digest;

    let mut t = Trace::default();
    t.typing(T0, 5 * M, a());
    let original = input_digest(&t.events, T0);
    assert_ne!(original, input_digest(&[], T0));
    let mut conflicting = serde_json::to_value(&t.events[0].envelope).unwrap();
    conflicting["project_id"] = json!(b());
    t.events.push(Event::parse(&conflicting).unwrap());
    let conflicted = input_digest(&t.events, T0);
    assert_ne!(original, conflicted);
    assert_ne!(conflicted, input_digest(&[], T0));
    t.events.reverse();
    t.events.extend(t.events.clone());
    assert_eq!(conflicted, input_digest(&t.events, T0));
    assert_eq!(input_digest(&t.events, T0 - 1), input_digest(&[], T0 - 1));
    t.typing(T0 + M, M, a());
    assert_eq!(conflicted, input_digest(&t.events, T0));
    assert_ne!(conflicted, input_digest(&t.events, T0 + M));

    let mut other_device = conflicting.clone();
    other_device["device_id"] = json!(Uuid::from_u128(42));
    assert_ne!(
        input_digest(&[Event::parse(&conflicting).unwrap()], T0),
        input_digest(&[Event::parse(&other_device).unwrap()], T0)
    );
}

#[test]
fn i02_i13_conflicting_projects_are_independent_of_arrival_order() {
    let mut t = Trace::default();
    t.typing(T0, 5 * M, a());
    let mut envelope = serde_json::to_value(&t.events[0].envelope).unwrap();
    envelope["project_id"] = json!(b());
    t.events.push(Event::parse(&envelope).unwrap());
    let forward = t.compute();
    t.events.reverse();
    let reversed = t.compute();

    assert_eq!(forward, reversed);
    assert_eq!(forward.totals(None, everything()).credit_ms, 0);
    let projects: Vec<_> = forward
        .findings
        .iter()
        .filter(|finding| finding.reason == Reason::ConflictingEventPayload)
        .map(|finding| finding.project)
        .collect();
    assert_eq!(projects, vec![Some(a()), Some(b())]);
}

#[test]
fn a40_i14_day_slices_add_up_without_resetting_anything() {
    let midnight = (T0.div_euclid(DAY_MS) + 1) * DAY_MS;
    let mut t = Trace::default();
    t.typing(midnight - 90 * M - 500, 3 * 3_600 * S, a());
    let ledger = t.compute();
    let whole = ledger.totals(Some(a()), everything()).credit_ms;
    let days = ledger.daily(Some(a()), everything());
    assert_eq!(days.len(), 2);
    assert_eq!(days.values().map(|d| d.credit_ms).sum::<i64>(), whole);
}

#[test]
fn a07_a_clock_that_goes_backwards_is_flagged() {
    let mut t = Trace::default();
    t.edit(T0, a());
    t.with(&[("monotonic_ms", json!(1_000))]);
    t.edit(T0 - 10 * M, a());
    t.with(&[("monotonic_ms", json!(2_000))]);
    let ledger = t.compute();
    assert_eq!(ledger.projects[&a()].status, Status::Inconsistent);
}

/// A random mix of what devices report.
fn random_events() -> impl Strategy<Value = Vec<(u8, u8, u8, i64)>> {
    prop::collection::vec((0u8..9, 0u8..2, 0u8..2, 0i64..1_800), 0..60)
}

fn build(rows: &[(u8, u8, u8, i64)]) -> Vec<Event> {
    let mut t = Trace::default();
    for &(kind, project, device, second) in rows {
        let (project, device, at) = (
            [a(), b()][project as usize],
            1 + u128::from(device),
            T0 + second * S,
        );
        match kind {
            0 => t.push(
                device,
                at,
                "artifact.change",
                "human",
                Some(project),
                json!({"category": "source"}),
            ),
            1 => t.push(
                device,
                at,
                "editor.heartbeat",
                "unknown",
                Some(project),
                json!({"write": true}),
            ),
            2 => t.push(
                device,
                at,
                "focus.sample",
                "unknown",
                Some(project),
                json!({"surface": "editor", "focused": true}),
            ),
            3 => t.push(
                device,
                at,
                "human.prompt.submit",
                "human",
                Some(project),
                json!({"turn_id": "t", "composition_ms": 20_000}),
            ),
            4 => t.push(
                device,
                at,
                "presence.change",
                "unknown",
                None,
                json!({"state": if second % 2 == 0 { "lock" } else { "unlock" }}),
            ),
            5 | 6 => {
                let run = format!("r{}", second % 3);
                let (name, payload) = if kind == 5 {
                    ("agent.run.start", json!({"harness": "claude-code"}))
                } else {
                    (
                        "agent.run.end",
                        json!({"status": "completed", "visible_words": 200}),
                    )
                };
                t.push(device, at, name, "agent", Some(project), payload);
                t.with(&[("run_id", json!(run)), ("root_task_id", json!(run))]);
                continue;
            }
            7 => t.push(
                device,
                at,
                "human.intervention",
                "human",
                Some(project),
                json!({"kind": "review"}),
            ),
            _ => t.push(
                device,
                at,
                "artifact.change",
                "agent",
                Some(project),
                json!({"category": "source"}),
            ),
        };
        t.with(&[("root_task_id", json!(format!("r{}", second % 3)))]);
    }
    t.events
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]

    #[test]
    fn invariants_hold_on_random_traces(rows in random_events(), seed in any::<u64>()) {
        let events = build(&rows);
        let cutoff = T0 + DAY_MS;
        let strict = compute(&events, &Policy::strict(), cutoff);
        let delegated = compute(&events, &Policy::delegated(), cutoff);
        disjoint(&strict);
        disjoint(&delegated);
        // Never more than the wall clock, and strict credit stays credited under the shadow policy.
        let total = strict.totals(None, everything()).credit_ms;
        prop_assert!(total <= 1_820 * S);
        for span in &strict.spans {
            let kept: i64 = delegated.spans.iter().filter(|d| d.project == span.project && d.kind.is_human())
                .filter_map(|d| d.span.clip(span.span)).map(|p| p.len()).sum();
            prop_assert_eq!(kept, span.span.len());
        }
        // The allowance never passes a quarter of human time.
        let totals = delegated.totals(None, everything());
        prop_assert!(totals.allowance_ms <= (totals.direct_ms + totals.inferred_ms) / 4 + 1);
        prop_assert!(strict.totals(None, everything()).allowance_ms == 0);
        // Order and repeats change nothing (A44, I13).
        let mut shuffled = events.clone();
        let mut state = seed;
        for i in (1..shuffled.len()).rev() {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            shuffled.swap(i, (state % (i as u64 + 1)) as usize);
        }
        shuffled.extend(events.iter().take(events.len() / 2).cloned());
        let again = compute(&shuffled, &Policy::strict(), cutoff);
        prop_assert_eq!(&again.spans, &strict.spans);
        prop_assert_eq!(&again.digest, &strict.digest);
    }
}

/// M08, M09, M11: strict credit follows what you did, not how your checks went. Passing first time, failing, and
/// running the same check again and again all leave your own minutes exactly as they were.
#[test]
fn check_outcomes_never_take_your_time_away() {
    let worked = |outcomes: &[&str]| {
        let mut t = Trace::default();
        t.typing(T0, 10 * M, a());
        for (i, outcome) in outcomes.iter().enumerate() {
            let payload =
                json!({"outcome": outcome, "tool": "npm test", "target": "all", "broad": true});
            let at = T0 + 10 * M + i as i64 * 10 * S;
            t.push(1, at, "test.result", "unknown", Some(a()), payload);
        }
        t.ms(a())
    };
    let alone = worked(&[]);
    assert_eq!(alone, 10 * M);
    for outcomes in [&["pass"][..], &["fail"], &["pass"; 12], &["fail"; 12]] {
        assert!(worked(outcomes) >= alone, "{outcomes:?}");
    }
}

/// Concurrent machine work is normal. Fanning out must not change what the person earned,
/// the coverage shown for either project, or the attribution of either project's agent.
fn two_agents_one_operator(first: &str, second: &str) {
    let mut t = Trace::default();
    for p in [a(), b()] {
        t.push(
            1,
            T0 - S,
            "focus.sample",
            "unknown",
            Some(p),
            json!({"surface":"editor","focused":false}),
        );
    }
    t.typing(T0 + 7 * M, 3 * M, a());
    t.typing(T0 + 12 * M, 7 * M, b());
    let control = t.compute();
    for (p, id, from, to) in [(a(), first, 0, 30), (b(), second, 5, 20)] {
        t.run(T0 + from * M, T0 + to * M, id, p);
        t.agent(
            T0 + (from + 1) * M,
            "artifact.change",
            id,
            json!({"category":"source"}),
            p,
        );
    }
    // A queue in B does not stop A, or imply that the person was waiting.
    t.agent(
        T0 + 8 * M,
        "agent.wait.start",
        second,
        json!({"reason":"approval"}),
        b(),
    );
    t.agent(T0 + 10 * M, "agent.wait.end", second, json!({}), b());
    let ledger = t.compute();
    assert_eq!(
        ledger.runs.len(),
        2,
        "both explicitly scoped runs must remain visible"
    );
    assert!(ledger.conflicts.is_empty());
    assert_eq!(ledger.findings, control.findings);
    assert_eq!(ledger.projects, control.projects);
    assert_eq!(ledger.spans, control.spans);
    assert_eq!(ledger.totals(None, everything()).direct_ms, 10 * M);
    for (p, human, machine) in [(a(), 3 * M, 30 * M), (b(), 7 * M, 13 * M)] {
        let totals = ledger.totals(Some(p), everything());
        assert_eq!(ledger.projects[&p].status, Status::Supported);
        assert_eq!((totals.credit_ms, totals.agent_wall_ms), (human, machine));
    }
}

#[test]
fn parallel_projects_do_not_change_human_credit_or_evidence_status() {
    two_agents_one_operator("first-run", "second-run");
}

#[test]
fn parallel_projects_with_the_same_local_run_name_remain_independent() {
    two_agents_one_operator("worker-1", "worker-1");
}

#[test]
fn parallel_children_inherit_only_their_own_projects_parent() {
    let mut t = Trace::default();
    for (p, task, shift) in [(a(), "task-a", 0), (b(), "task-b", 1)] {
        t.agent(
            T0 + shift * M,
            "agent.run.start",
            "parent",
            json!({"harness":"codex"}),
            p,
        );
        t.with(&[("root_task_id", json!(task))]);
        t.agent(
            T0 + (shift + 2) * M,
            "agent.run.start",
            "child",
            json!({"harness":"codex"}),
            p,
        );
        t.with(&[("parent_run_id", json!("parent"))]);
        t.agent(
            T0 + (shift + 3) * M,
            "agent.run.end",
            "child",
            json!({"status":"completed"}),
            p,
        );
        t.agent(
            T0 + (shift + 4) * M,
            "agent.run.end",
            "parent",
            json!({"status":"completed"}),
            p,
        );
    }
    let ledger = t.compute();
    assert_eq!(ledger.runs.len(), 4);
    for (p, task) in [(a(), "task-a"), (b(), "task-b")] {
        assert!(
            ledger
                .runs
                .iter()
                .filter(|r| r.project == p)
                .all(|r| r.task == task)
        );
        assert_eq!(ledger.runs.iter().filter(|r| r.project == p).count(), 2);
    }
    assert!(ledger.spans.is_empty() && ledger.conflicts.is_empty());
}

#[test]
fn a_stop_from_another_project_cannot_complete_a_missing_run() {
    let mut t = Trace::default();
    t.agent(
        T0,
        "agent.run.start",
        "local",
        json!({"harness":"codex"}),
        a(),
    );
    let control = t.compute();
    t.agent(
        T0 + 30 * M,
        "agent.run.end",
        "local",
        json!({"status":"completed"}),
        b(),
    );
    let ledger = t.compute();
    assert_eq!(
        ledger.runs, control.runs,
        "a stop for B does not close a run from A"
    );
    assert_eq!(ledger.agent_wall, control.agent_wall);
    assert!(ledger.spans.is_empty() && ledger.conflicts.is_empty());
}
