// SPDX-License-Identifier: AGPL-3.0-only
//! Compare strict policies on the same events.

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
            payload["typed_ms"] = json!(typed);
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

    /// Seconds counted inside a window, under strict-v1 and strict-v2.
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
fn a_key_held_down_in_a_file_earns_nothing() {
    let moving = |typed: Option<i64>| {
        let mut payload = json!({"surface": "editor", "activity": "navigate"});
        if let Some(typed) = typed {
            payload["typed_ms"] = json!(typed);
        }
        let mut trace = Trace::default();
        trace.prompt(0, APP, Some(20 * S));
        for i in 1..120 {
            let at = i * 5 * S;
            trace.push(
                at,
                "vscode",
                "human.activity.span",
                "human",
                APP,
                Some(S),
                payload.clone(),
            );
        }
        trace.seconds(0, 10 * M)
    };
    let (now, proposed) = moving(Some(0));
    assert_eq!(proposed, 0);
    let (before, moved) = moving(None);
    assert!(moved > 500, "{moved}");
    assert_eq!(now, before, "v1 ignores typed_ms");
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
    // Only v2 counts measured typing before submission.
    assert_eq!(before, (0, 70));
}

#[test]
fn being_there_between_two_pieces_of_work_counts_near_both() {
    let mut trace = Trace::default();
    let stay = json!({"surface": "other", "activity": "other"});
    trace.prompt(0, APP, Some(10 * S)).push(
        M,
        "presence",
        "human.activity.span",
        "human",
        APP,
        Some(20 * M),
        stay,
    );
    trace.prompt(22 * M, APP, Some(10 * S));
    assert_eq!(trace.seconds(M, 5 * M).1, 4 * 60);
    assert_eq!(trace.seconds(8 * M, 15 * M).1, 0);
    assert_eq!(trace.seconds(18 * M, 21 * M).1, 3 * 60);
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

#[test]
fn a_session_played_back_counts_once() {
    let gaps = [0, 130, 290, 370, 610, 700, 905];
    let mut trace = Trace::default();
    let day = |trace: &mut Trace, from: i64, shift: i64| {
        for (i, gap) in gaps.iter().enumerate() {
            let at = from + (gap + shift * i as i64 % 40) * S;
            trace.prompt(at, APP, Some(20 * S));
            trace.input(at + 40 * S, "navigate", 8 * S, APP);
        }
    };
    day(&mut trace, 0, 0);
    let first = trace.seconds(-M, 19 * M).1;
    for copy in 1..6 {
        day(&mut trace, copy * 20 * M, 0);
    }
    assert!(first > 300, "{first}");
    let copies = trace.seconds(19 * M, 120 * M).1;
    assert!(copies < first / 5, "{copies} of {first}");
    // The same day worked again, a few seconds off here and there, is another day's work.
    let mut again = Trace::default();
    day(&mut again, 0, 0);
    day(&mut again, 20 * M, 7);
    assert!(again.seconds(19 * M, 40 * M).1 > first * 9 / 10);
}

#[test]
fn a_prompt_on_a_timer_takes_nobodys_work_with_it() {
    let mut trace = Trace::default();
    for i in 0..12 {
        trace.prompt(i * 5 * M, SITE, Some(0));
    }
    for i in 0..60 {
        trace.input((i * 61 + (i * i * 37) % 29) * S, "navigate", 12 * S, APP);
    }
    let (_, counted) = trace.seconds(0, 60 * M);
    assert!(counted > 50 * 60, "{counted}");
}

#[test]
fn an_agent_kept_going_by_a_hook_answers_one_prompt() {
    let mut trace = Trace::default();
    trace.prompt(0, APP, Some(10 * S));
    for i in 0..6 {
        trace.run(i * 30 * M, (i * 30 + 29) * M, APP, 200);
    }
    for i in 0..1000 {
        trace.input(i * 10 * S, "navigate", S, APP);
    }
    // Clicks near the prompt and near its reply, and none of the two hours after.
    assert_eq!(trace.seconds(50 * M, 166 * M).1, 0);
    assert!(trace.seconds(0, 50 * M).1 > 30 * 60);
}

#[test]
fn input_the_recorder_cannot_place_is_not_work_on_something_else() {
    let mut trace = Trace::default();
    trace
        .prompt(0, APP, Some(10 * S))
        .run(0, 5 * M, APP, 460)
        .prompt(4 * M, SITE, Some(10 * S))
        .run(4 * M, 20 * M, SITE, 40);
    let without = trace.seconds(5 * M, 7 * M).1;
    // You read the first reply in the terminal. The recorder only knows you last wrote to the other project.
    trace.push(
        5 * M + 10 * S,
        "presence",
        "human.activity.span",
        "human",
        SITE,
        Some(100 * S),
        json!({"surface": "other", "activity": "other"}),
    );
    trace.prompt(7 * M, APP, Some(10 * S));
    let ledger = compute(&trace.0, &Policy::strict_v2(), T0 + DAY_MS);
    let app: i64 = ledger
        .spans
        .iter()
        .filter(|s| s.project == APP)
        .filter_map(|s| s.span.clip(Span::new(T0 + 5 * M, T0 + 7 * M)))
        .map(|s| s.len())
        .sum();
    assert!(app >= 100 * S, "{app} against {without} before");
}

#[test]
fn a_page_in_front_does_not_vouch_for_itself() {
    let mut trace = Trace::default();
    let slice = json!({"surface": "preview", "activity": "test"});
    for i in 0..100 {
        trace.push(
            i * 15 * S,
            "browser",
            "human.activity.span",
            "human",
            APP,
            Some(15 * S),
            slice.clone(),
        );
    }
    assert_eq!(trace.seconds(0, 25 * M).1, 0);
    trace.prompt(5 * M, APP, Some(10 * S));
    assert!(trace.seconds(0, 25 * M).1 > 20 * 60);
}

mod strict_v3 {
    use super::*;
    use tandem_engine::Reason;

    fn score(t: &Trace, from: i64, to: i64) -> i64 {
        let ledger = compute(&t.0, &Policy::strict_v3(), T0 + DAY_MS);
        ledger.totals(None, Span::new(T0 + from, T0 + to)).credit_ms
    }

    fn read(t: &Trace) -> i64 {
        compute(&t.0, &Policy::strict_v3(), T0 + DAY_MS)
            .spans
            .iter()
            .filter(|s| s.reason == Reason::BoundedRead)
            .map(|s| s.span.len())
            .sum()
    }

    fn set(t: &mut Trace, index: usize, key: &str, value: Value) {
        let mut event = serde_json::to_value(&t.0[index].envelope).unwrap();
        event[key] = value;
        t.0[index] = Event::parse(&event).unwrap();
    }

    #[test]
    fn an_unrequested_response_or_a_different_task_cannot_bill_a_followup() {
        let mut t = Trace::default();
        t.run(0, M, APP, 5000).prompt(10 * M, APP, Some(10 * S));
        assert_eq!(read(&t), 0);
        assert_eq!(score(&t, 0, 10 * M), 10 * S);
        let mut t = Trace::default();
        t.prompt(0, APP, Some(20 * S))
            .run(0, M, APP, 5000)
            .prompt(10 * M, APP, Some(2 * S));
        assert_eq!(read(&t), 36 * S);
        set(&mut t, 3, "root_task_id", json!("other"));
        assert_eq!(read(&t), 0);
        set(&mut t, 3, "root_task_id", json!(format!("t-{APP}")));
        set(&mut t, 3, "device_id", json!(Uuid::from_u128(22)));
        assert_eq!(read(&t), 0);
    }

    #[test]
    fn one_prompt_cannot_sponsor_a_chain_of_automatic_turns() {
        let mut t = Trace::default();
        t.prompt(0, APP, Some(10 * S))
            .run(0, M, APP, 1000)
            .run(M, 8 * M, APP, 1000)
            .prompt(9 * M, APP, Some(20 * S));
        for i in [3, 4] {
            set(&mut t, i, "run_id", json!("automatic"));
        }
        assert_eq!(score(&t, 0, 8 * M), 0);
        assert_eq!(read(&t), 0);
    }

    #[test]
    fn keep_parallel_measured_edits_but_never_a_click_stream_or_the_wait() {
        let mut t = Trace::default();
        t.prompt(0, APP, Some(10 * S)).run(0, 10 * M, APP, 3000);
        for i in 1..60 {
            t.input(i * 10 * S, "other", S, APP);
        }
        assert_eq!(score(&t, 0, 10 * M), 0);
        t.input(M, "edit", 10 * S, APP)
            .input(2 * M, "edit", 10 * S, APP);
        assert_eq!(score(&t, 0, 10 * M), 20 * S);
        t.input(3 * M, "edit", 15 * S, SITE);
        assert_eq!(score(&t, 0, 10 * M), 35 * S);
    }

    #[test]
    fn neither_unmeasured_prompts_nor_save_timers_sustain_credit() {
        let mut t = Trace::default();
        for i in 0..60 {
            t.prompt(i * M, APP, None).push(
                i * M + 5 * S,
                "wakatime",
                "editor.heartbeat",
                "unknown",
                APP,
                None,
                json!({"editor":"vim","write":true}),
            );
        }
        t.input(0, "edit", DAY_MS, APP);
        assert_eq!(score(&t, 0, DAY_MS), 0);
    }

    #[test]
    fn a_weak_signal_cannot_renew_its_own_reach() {
        let mut t = Trace::default();
        t.prompt(0, APP, Some(5 * S));
        for i in 1..360 {
            t.input(i * 10 * S, "navigate", S, APP);
        }
        assert_eq!(score(&t, 2 * M, 60 * M), 0);
    }

    #[test]
    fn aliases_and_reordering_do_not_multiply_evidence() {
        let mut t = Trace::default();
        t.prompt(0, APP, Some(20 * S))
            .run(0, M, APP, 400)
            .prompt(4 * M, APP, Some(30 * S));
        let first = score(&t, -M, 6 * M);
        t.0.extend(t.0.clone());
        t.0.reverse();
        assert_eq!(score(&t, -M, 6 * M), first);
        t.0.truncate(4);
        t.0.reverse();
        set(&mut t, 1, "project_id", json!(SITE));
        assert_eq!(read(&t), 0);
    }

    #[test]
    fn even_short_runs_interrupt_a_bridge_and_reading_needs_output() {
        let mut t = Trace::default();
        t.prompt(0, APP, Some(5 * S))
            .run(0, 3 * S, APP, 0)
            .prompt(10 * S, APP, Some(2 * S));
        assert_eq!(score(&t, 0, 8 * S), 0);
    }

    #[test]
    fn only_the_review_tail_after_unlock_is_eligible() {
        let mut t = Trace::default();
        t.prompt(0, APP, Some(20 * S))
            .run(0, M, APP, 400)
            .prompt(3 * M, APP, Some(20 * S));
        for (at, state) in [(M + 5 * S, "lock"), (2 * M, "unlock")] {
            t.push(
                at,
                "tandem",
                "presence.change",
                "human",
                APP,
                None,
                json!({"state":state}),
            );
        }
        assert_eq!(read(&t), 40 * S);
        assert_eq!(score(&t, 0, 2 * M), 0);
    }

    #[test]
    fn window_reports_cannot_claim_an_editor_burst() {
        let mut t = Trace::default();
        t.push(
            0,
            "presence",
            "human.activity.span",
            "human",
            APP,
            Some(3 * M),
            json!({"surface":"editor","activity":"edit"}),
        );
        assert_eq!(score(&t, 0, 4 * M), 0);
    }

    #[test]
    fn sparse_taps_do_not_fill_a_minute_or_reach_through_a_lock() {
        let mut t = Trace::default();
        t.input(0, "edit", S, APP).input(M, "edit", S, APP);
        assert_eq!(score(&t, 0, 2 * M), 2 * S);
        t.push(
            62 * S,
            "tandem",
            "presence.change",
            "human",
            APP,
            None,
            json!({"state":"lock"}),
        )
        .push(
            64 * S,
            "tandem",
            "presence.change",
            "human",
            APP,
            None,
            json!({"state":"unlock"}),
        )
        .input(65 * S, "navigate", S, APP);
        assert_eq!(score(&t, 0, 2 * M), 2 * S);
    }

    #[test]
    fn mismatched_source_and_missing_run_start_cannot_back_a_read() {
        let mut t = Trace::default();
        t.prompt(0, APP, Some(20 * S))
            .run(0, 5 * S, APP, 400)
            .prompt(30 * S, APP, Some(5 * S));
        assert_eq!(read(&t), 20 * S);
        set(&mut t, 2, "source_id", json!("codex"));
        assert_eq!(score(&t, 0, 25 * S), 0);
        t.0.remove(1);
        assert_eq!(score(&t, 0, 25 * S), 0);
    }

    #[test]
    fn a_reply_can_only_sponsor_one_review_after_focus_returns() {
        let mut t = Trace::default();
        t.prompt(0, APP, Some(15 * S))
            .run(0, M, APP, 500)
            .prompt(3 * M, APP, Some(10 * S))
            .prompt(6 * M, APP, Some(20 * S));
        t.push(
            M + 10 * S,
            "vscode",
            "focus.sample",
            "unknown",
            APP,
            None,
            json!({"surface":"editor", "focused":false}),
        );
        assert_eq!(read(&t), 0);
        t.push(
            2 * M,
            "vscode",
            "focus.sample",
            "unknown",
            APP,
            None,
            json!({"surface":"editor", "focused":true}),
        );
        assert_eq!(read(&t), 50 * S);
    }

    #[test]
    fn cross_device_overlap_counts_once_or_is_contested_across_projects() {
        let mut t = Trace::default();
        t.run(0, M, APP, 500)
            .input(10 * S, "edit", 15 * S, APP)
            .input(15 * S, "edit", 15 * S, SITE);
        set(&mut t, 3, "device_id", json!(Uuid::from_u128(22)));
        // Only the two five-second tails have an uncontested project.
        assert_eq!(score(&t, 0, M), 10 * S);
        t.input(10 * S, "edit", 15 * S, APP);
        assert_eq!(score(&t, 0, M), 10 * S);
        set(&mut t, 3, "project_id", json!(APP));
        assert_eq!(score(&t, 0, M), 20 * S);
    }
}

mod strict_v4 {
    use super::*;
    use tandem_engine::Reason;

    fn score(trace: &Trace, from: i64, to: i64) -> i64 {
        compute(&trace.0, &Policy::strict_v4(), T0 + DAY_MS)
            .totals(None, Span::new(T0 + from, T0 + to))
            .credit_ms
    }

    fn review(trace: &Trace) -> i64 {
        compute(&trace.0, &Policy::strict_v4(), T0 + DAY_MS)
            .spans
            .iter()
            .filter(|s| s.reason == Reason::BoundedRead)
            .map(|s| s.span.len())
            .sum()
    }

    #[test]
    fn keep_the_unlocked_part_of_a_typing_sample() {
        let mut t = Trace::default();
        t.push(
            0,
            "tandem",
            "presence.change",
            "human",
            APP,
            None,
            json!({"state":"lock"}),
        )
        .push(
            M,
            "tandem",
            "presence.change",
            "human",
            APP,
            None,
            json!({"state":"unlock"}),
        )
        .prompt(M + 9 * S, APP, Some(10 * S));
        assert_eq!(score(&t, 0, M), 0);
        assert_eq!(score(&t, M, 2 * M), 9 * S);
    }

    #[test]
    fn tools_and_text_need_a_matching_request_and_a_human_return() {
        let mut t = Trace::default();
        t.run(0, 5 * M, APP, 500).push(
            M,
            "claude",
            "artifact.change",
            "agent",
            APP,
            None,
            json!({"category":"source"}),
        );
        t.0[2].envelope.run_id = t.0[0].envelope.run_id.clone();
        assert_eq!(score(&t, 0, 10 * M), 0);
        t.prompt(7 * M, APP, Some(10 * S));
        assert_eq!(review(&t), 0);
        t.prompt(-S, APP, Some(10 * S));
        assert!(review(&t) > 0);
        assert_eq!(score(&t, 0, 5 * M), 0);
        t.0[3].envelope.device_id = Uuid::from_u128(99);
        assert_eq!(review(&t), 0);
        t.0[3].envelope.device_id = t.0[0].envelope.device_id;
        t.0.remove(2);
        assert_eq!(review(&t), 0);
    }

    #[test]
    fn neither_a_fast_completion_nor_a_short_wait_can_fund_the_gap() {
        let mut t = Trace::default();
        t.prompt(0, APP, Some(5 * S))
            .run(0, 3 * S, APP, 0)
            .prompt(10 * S, APP, Some(2 * S));
        assert_eq!(score(&t, 0, 8 * S), 0);
        t.0.remove(1);
        assert_eq!(score(&t, 0, 8 * S), 0);
    }

    #[test]
    fn a_named_followup_has_a_budget_and_a_late_return_shortens_it() {
        let mut t = Trace::default();
        t.prompt(0, APP, Some(10 * S)).run(0, M, APP, 230).push(
            10 * S,
            "claude",
            "artifact.change",
            "agent",
            APP,
            None,
            json!({"category":"source"}),
        );
        t.0[3].envelope.run_id = t.0[1].envelope.run_id.clone();
        t.prompt(3 * M, APP, Some(10 * S));
        assert_eq!(review(&t), 70 * S);
        t.0.pop();
        t.push(
            3 * M,
            "claude",
            "human.prompt.submit",
            "human",
            APP,
            None,
            json!({"turn_id":"t2","typed_ms":10*S,"present_ms":30*S}),
        );
        assert_eq!(review(&t), 20 * S);
        assert_eq!(score(&t, 0, M), 0);
        let first = score(&t, -M, 4 * M);
        t.0.extend(t.0.clone());
        t.0.reverse();
        assert_eq!(score(&t, -M, 4 * M), first);
    }

    #[test]
    fn a_window_can_finish_its_last_join_but_cannot_override_project_focus() {
        let stay = |ms| {
            let mut t = Trace::default();
            t.prompt(0, APP, Some(10 * S))
                .push(
                    0,
                    "presence",
                    "human.activity.span",
                    "human",
                    APP,
                    Some(ms),
                    json!({"surface":"other","activity":"other"}),
                )
                .prompt(6 * M, APP, Some(10 * S));
            t
        };
        let mut t = stay(329 * S);
        assert_eq!(score(&t, 0, 329 * S), 329 * S);
        assert_eq!(score(&stay(330 * S), 0, 329 * S), 0);
        t.push(
            M,
            "vscode",
            "focus.sample",
            "unknown",
            SITE,
            None,
            json!({"surface":"editor","focused":true}),
        );
        let window = Span::new(T0, T0 + 329 * S);
        let ledger = compute(&t.0, &Policy::strict_v4(), T0 + DAY_MS);
        assert_eq!(ledger.totals(Some(APP), window).credit_ms, M);
        assert_eq!(ledger.totals(Some(SITE), window).credit_ms, 30 * S);
        t.push(
            M + 5 * S,
            "vscode",
            "focus.sample",
            "unknown",
            SITE,
            None,
            json!({"surface":"editor","focused":false}),
        );
        assert_eq!(score(&t, 0, 329 * S), M + 5 * S);
        t.run(M, 2 * M, SITE, 100);
        assert_eq!(score(&t, 0, 329 * S), M);
    }

    #[test]
    fn even_an_unmeasured_project_switch_breaks_inferred_review() {
        let mut t = Trace::default();
        t.prompt(0, APP, Some(10 * S)).run(0, M, APP, 460).push(
            S,
            "claude",
            "artifact.change",
            "agent",
            APP,
            None,
            json!({"category":"source"}),
        );
        t.0[3].envelope.run_id = t.0[1].envelope.run_id.clone();
        t.prompt(3 * M, APP, Some(10 * S));
        assert_eq!(review(&t), 110 * S);
        t.prompt(2 * M, SITE, Some(0));
        assert_eq!(review(&t), 50 * S);
    }

    #[test]
    fn silent_interruption_on_another_task_preserves_only_the_later_review() {
        let mut t = Trace::default();
        t.prompt(0, APP, Some(15 * S)).run(0, M, APP, 69).push(
            S,
            "claude",
            "artifact.change",
            "agent",
            APP,
            None,
            json!({"category":"source"}),
        );
        t.0[3].envelope.run_id = t.0[1].envelope.run_id.clone();
        t.push(
            M + 7 * S,
            "claude",
            "agent.run.end",
            "agent",
            APP,
            None,
            json!({"status":"interrupted"}),
        );
        let other = t.0[4]
            .envelope
            .root_task_id
            .replace(tandem_events::Opaque::new("other").unwrap());
        t.0[4].envelope.run_id = tandem_events::Opaque::new("silent");
        t.push(
            20 * M,
            "claude",
            "human.prompt.submit",
            "human",
            APP,
            None,
            json!({"turn_id":"next","typed_ms":90*S,"present_ms":900*S}),
        );
        assert_eq!(review(&t), 28 * S);
        t.0[4].envelope.occurred_at_ms = T0 + 20 * M - 100 * S;
        assert_eq!(review(&t), 10 * S);
        t.0[4].envelope.root_task_id = other;
        assert_eq!(review(&t), 0);
    }

    #[test]
    fn saves_alone_never_sustain_a_session() {
        let mut t = Trace::default();
        for i in 0..12 {
            t.push(
                i * 15 * S,
                "wakatime",
                "editor.heartbeat",
                "unknown",
                APP,
                None,
                json!({"entity":"h","write":true,"editor":"vscode"}),
            );
        }
        assert_eq!(score(&t, 0, 3 * M), 0);
    }

    #[test]
    fn only_an_attended_failure_followed_by_sustained_work_supports_review() {
        let example = |source, actor, outcome: &str, delay, duration| {
            let mut t = Trace::default();
            t.push(
                0,
                source,
                "test.result",
                actor,
                APP,
                None,
                json!({"tool":"cargo test","outcome":outcome}),
            );
            t.input(delay, "edit", duration, APP);
            t
        };
        let mut t = example("shell", "unknown", "fail", 20 * S, 10 * S);
        assert_eq!(score(&t, 0, 20 * S), 20 * S);
        t.run(-S, 19 * S, APP, 0);
        assert_eq!(score(&t, 0, 20 * S), 0);
        for mut t in [
            example("shell-unclear", "unknown", "fail", 20 * S, 10 * S),
            example("shell", "agent", "fail", 20 * S, 10 * S),
            example("shell", "unknown", "ran", 20 * S, 10 * S),
            example("shell", "unknown", "fail", 20 * S, S),
            example("shell", "unknown", "fail", 31 * S, 15 * S),
        ] {
            assert_eq!(score(&t, 0, 20 * S), 0);
            t.0.pop();
            assert_eq!(score(&t, 0, M), 0);
        }
        let mut t = example("shell", "unknown", "fail", 20 * S, 10 * S);
        t.prompt(S, SITE, Some(0));
        assert_eq!(score(&t, 0, 20 * S), 0);
    }

    #[test]
    fn a_check_can_support_a_gap_but_cannot_earn_one_alone() {
        let mut t = Trace::default();
        t.push(
            M,
            "shell",
            "test.result",
            "unknown",
            APP,
            None,
            json!({"tool":"cargo test", "outcome":"fail"}),
        );
        assert_eq!(score(&t, 0, 2 * M), 0);
        t.input(0, "edit", 10 * S, APP);
        assert_eq!(score(&t, 0, 2 * M), 10 * S);
        t.input(90 * S, "edit", 10 * S, APP);
        assert_eq!(score(&t, 0, 2 * M), 100 * S);
        t.0[0].envelope.project_id = Some(SITE);
        assert_eq!(score(&t, 0, 2 * M), 20 * S);
    }

    #[test]
    fn idle_signals_during_a_run_cannot_replace_manual_work() {
        let mut t = Trace::default();
        t.prompt(0, APP, Some(10 * S)).run(0, 10 * M, APP, 200);
        for i in 1..60 {
            t.input(i * 10 * S, "other", S, APP);
        }
        assert_eq!(score(&t, 0, 10 * M), 0);
        t.input(2 * M, "edit", 10 * S, APP);
        assert!(score(&t, 0, 10 * M) >= 10 * S);
    }
}

mod strict_v5 {
    use super::*;
    use tandem_engine::Reason;
    use tandem_events::Slug;

    fn task(end: i64, checked: &str, flag: bool) -> Trace {
        let mut t = Trace::default();
        t.prompt(0, APP, Some(20 * S))
            .run(S, end, APP, 50)
            .push(
                10 * S,
                "claude",
                "artifact.change",
                "agent",
                APP,
                None,
                json!({"category":"source", "revision":"new"}),
            )
            .push(
                20 * S,
                "claude",
                "test.result",
                "agent",
                APP,
                None,
                json!({"outcome":"fail", "revisions":[checked]}),
            )
            .push(
                110 * S,
                "claude",
                "human.prompt.submit",
                "human",
                APP,
                None,
                json!({"turn_id":"second","typed_ms":20000,"present_ms":110000}),
            );
        for i in [3, 4] {
            t.0[i].envelope.run_id = t.0[1].envelope.run_id.clone();
        }
        if flag {
            t.0[5]
                .envelope
                .coverage
                .push(Slug::new("engaged_60s").unwrap());
        }
        t
    }

    fn bonus(t: &Trace) -> i64 {
        let ledger = compute(&t.0, &Policy::strict_v5(), T0 + DAY_MS);
        let old = compute(&t.0, &Policy::strict_v4(), T0 + DAY_MS);
        let addition: i64 = ledger
            .spans
            .iter()
            .filter(|s| matches!(s.reason, Reason::TaskReflection | Reason::CheckIteration))
            .map(|s| s.span.len())
            .sum();
        let day = Span::new(T0 - M, T0 + DAY_MS);
        assert_eq!(
            ledger.totals(None, day).credit_ms,
            old.totals(None, day).credit_ms + addition
        );
        addition
    }

    #[test]
    fn a_failed_check_can_explain_review_without_requiring_success() {
        let mut t = task(30 * S, "new", false);
        assert_eq!(bonus(&t), 20 * S);
        t.0.reverse();
        assert_eq!(bonus(&t), 20 * S);
        assert_eq!(bonus(&task(30 * S, "unrelated", false)), 0);
        let mut sampled = task(30 * S, "unrelated", true);
        sampled.0[5].envelope.coverage = vec![Slug::new("engaged_15s").unwrap()];
        assert_eq!(bonus(&sampled), 5 * S);
        let observed = bonus(&task(30 * S, "new", true));
        assert!(observed > 20 * S && observed < 60 * S);
    }

    #[test]
    fn supervision_during_work_needs_input_and_a_real_checked_change() {
        assert_eq!(bonus(&task(2 * M, "new", false)), 0);
        assert_eq!(bonus(&task(2 * M, "unrelated", true)), 0);
        let mut t = task(2 * M, "new", true);
        assert_eq!(bonus(&t), 60 * S);
        t.0[5]
            .envelope
            .coverage
            .push(Slug::new("engaged_90s").unwrap());
        assert_eq!(bonus(&t), 0);
        t.0.pop();
        assert_eq!(bonus(&t), 0);
    }

    #[test]
    fn activity_cannot_cross_tasks_devices_locks_or_switches() {
        for i in 0..8 {
            let mut t = task(30 * S, "new", true);
            let e = &mut t.0[5].envelope;
            match i {
                0 => e.root_task_id = None,
                1 => e.device_id = Uuid::from_u128(99),
                2 => e.project_id = Some(SITE),
                3 => e.source_id = Slug::new("codex").unwrap(),
                4 => {
                    t.prompt(50 * S, SITE, None);
                }
                5 => {
                    t.push(
                        45 * S,
                        "tandem",
                        "presence.change",
                        "human",
                        APP,
                        None,
                        json!({"state":"lock"}),
                    )
                    .push(
                        50 * S,
                        "tandem",
                        "presence.change",
                        "human",
                        APP,
                        None,
                        json!({"state":"unlock"}),
                    );
                }
                6 => {
                    t.push(
                        25 * S,
                        "vscode",
                        "focus.sample",
                        "human",
                        APP,
                        None,
                        json!({"surface":"editor","focused":false}),
                    );
                }
                _ => {
                    t.0.remove(0);
                }
            }
            assert_eq!(bonus(&t), 0, "case {i}");
        }
    }

    #[test]
    fn a_change_of_surface_needs_sustained_input_at_both_ends() {
        let score = |seconds, project| {
            let mut t = Trace::default();
            t.input(0, "edit", 10 * S, APP).push(
                79 * S,
                "browser",
                "human.activity.span",
                "human",
                project,
                Some(seconds * S),
                json!({"surface":"research","activity":"read"}),
            );
            compute(&t.0, &Policy::strict_v5(), T0 + DAY_MS)
                .totals(None, Span::new(T0 + 10 * S, T0 + 79 * S))
                .credit_ms
        };
        assert_eq!(score(10, APP), 69 * S);
        assert_eq!(score(5, APP), 0);
        assert_eq!(score(10, SITE), 0);
    }
}

#[test]
fn recovery_preserves_review_when_an_unrelated_editor_reports_later() {
    use tandem_engine::{Reason, recovery::scoped_review};
    let mut t = Trace::default();
    t.prompt(0, APP, Some(10 * S))
        .run(S, M, APP, 40)
        .push(
            10 * S,
            "claude",
            "artifact.change",
            "agent",
            APP,
            None,
            json!({"category":"source","lines_added":100}),
        )
        .prompt(3 * M, APP, Some(10 * S));
    t.0[3].envelope.run_id = t.0[1].envelope.run_id.clone();
    let read = |t: &Trace, private| {
        let rows = if private {
            scoped_review(&t.0, T0 + DAY_MS)
        } else {
            compute(&t.0, &Policy::published_strict(), T0 + DAY_MS).spans
        };
        rows.iter()
            .filter(|s| s.reason == Reason::BoundedRead && s.project == APP)
            .map(|s| s.span.len())
            .sum::<i64>()
    };
    let before = read(&t, true);
    assert!(before > 20 * S, "{before}");
    assert_eq!(before, read(&t, false));
    t.input(5 * M, "edit", 2 * S, SITE);
    t.0[5].envelope.device_id = Uuid::from_u128(99);
    assert!(
        read(&t, false) < before,
        "exercise the published V5 regression"
    );
    assert_eq!(read(&t, true), before);
    t.0[5].envelope.device_id = t.0[0].envelope.device_id;
    assert_eq!(read(&t, true), before);
    t.0[5].envelope.project_id = Some(APP);
    assert_eq!(read(&t, true), before);
    t.0.reverse();
    assert_eq!(read(&t, true), before);
}
