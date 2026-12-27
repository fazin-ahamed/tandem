// SPDX-License-Identifier: AGPL-3.0-only
//! A resumed count must equal a full replay, field for field, over many generated histories.

use serde_json::{Value, json};
use tandem_engine::checkpoint::{self, QUIET_MS};
use tandem_engine::{Policy, compute};
use tandem_events::{Envelope, Event};
use uuid::Uuid;

const S: i64 = 1_000;
const M: i64 = 60 * S;
const BASE: i64 = 1_800_000_000_000;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: i64) -> i64 {
        (self.next() % n as u64) as i64
    }
}

struct History {
    rng: Rng,
    now: i64,
    sequence: u64,
    events: Vec<Value>,
}

impl History {
    fn push(
        &mut self,
        device: u128,
        at: i64,
        kind: &str,
        actor: &str,
        payload: Value,
    ) -> &mut Value {
        self.sequence += 1;
        let mut event = json!({
            "schema_version": 1, "event_id": Uuid::from_u128(u128::from(self.sequence)),
            "device_id": Uuid::from_u128(device), "boot_id": Uuid::from_u128(7), "source_id": "vscode",
            "source_version": "1.0.0", "sequence": self.sequence, "event_type": kind, "actor": actor,
            "actor_basis": "observed_interaction", "project_basis": "workspace", "occurred_at_ms": at,
            "payload": payload,
        });
        if kind != "presence.change" {
            event["project_id"] = json!(Uuid::from_u128(100 + u128::from(self.rng.next() % 3)));
        }
        // Some sources report a monotonic clock, and now and then one runs backwards.
        if self.rng.below(4) == 0 {
            let slip = if self.rng.below(60) == 0 { 10 * M } else { 0 };
            event["monotonic_ms"] = json!(at - BASE + 3_600 * M - slip);
        }
        self.events.push(event);
        self.events.last_mut().expect("just pushed")
    }

    fn night(&mut self, device: u128) {
        let asleep = self.rng.below(2) == 0;
        let from = self.now + self.rng.below(5) * M;
        let back = from + QUIET_MS + self.rng.below(600) * M;
        let change = |history: &mut Self, at: i64, state: &str| {
            history.push(
                device,
                at,
                "presence.change",
                "unknown",
                json!({ "state": state }),
            );
        };
        change(self, from, "lock");
        if asleep {
            change(self, from + M, "suspend");
            change(self, back, "resume");
        }
        change(self, back + 5 * S, "unlock");
        self.now = back + 5 * S + self.rng.below(120) * S;
    }

    /// One thing a person or an agent might do next.
    fn step(&mut self) {
        let device = 1 + self.rng.below(2) as u128;
        let at = self.now;
        match self.rng.below(12) {
            // What the recorder says when it watches the window in front.
            10 => {
                let length = (1 + self.rng.below(290)) * S;
                let payload = json!({"surface": "other", "activity": "other"});
                let event = self.push(device, at, "human.activity.span", "human", payload);
                event["duration_ms"] = json!(length);
                event["source_id"] = json!("presence");
            }
            11 => {
                let payload = json!({"surface": "other", "focused": self.rng.below(2) == 0});
                let event = self.push(device, at, "focus.sample", "unknown", payload);
                event["source_id"] = json!("presence");
            }
            0..=2 => {
                let length = (1 + self.rng.below(200)) * S;
                let event = self.push(
                    device,
                    at,
                    "human.activity.span",
                    "human",
                    json!({"surface": "editor", "activity": "edit"}),
                );
                event["duration_ms"] = json!(length);
                if length < 60 * S {
                    event["payload"]["activity"] = json!("navigate");
                    event["payload"]["typed_ms"] = json!(if length < 15 * S { 0 } else { 20 * S });
                }
            }
            3 => {
                self.push(
                    device,
                    at,
                    "editor.heartbeat",
                    "unknown",
                    json!({"write": true, "editor": "vim"}),
                );
            }
            4 => {
                self.push(
                    device,
                    at,
                    "test.result",
                    "human",
                    json!({"outcome": "pass"}),
                );
            }
            5 => {
                let focused = self.rng.below(2) == 0;
                self.push(
                    device,
                    at,
                    "focus.sample",
                    "unknown",
                    json!({"surface": "editor", "focused": focused}),
                );
            }
            6 => {
                // Sometimes the unlock never arrives.
                self.push(
                    device,
                    at,
                    "presence.change",
                    "unknown",
                    json!({"state": "lock"}),
                );
                if self.rng.below(5) > 0 {
                    let back = at + (1 + self.rng.below(20)) * M;
                    self.push(
                        device,
                        back,
                        "presence.change",
                        "unknown",
                        json!({"state": "unlock"}),
                    );
                }
            }
            7 | 8 => {
                // Session names repeat on purpose, so some cuts have to be refused.
                let run = format!("run-{}", self.rng.below(40));
                let live = self.rng.below(2) == 0;
                let event = self.push(
                    device,
                    at,
                    "agent.run.start",
                    "agent",
                    json!({"harness": "claude"}),
                );
                event["run_id"] = json!(run);
                if live {
                    event["coverage"] = json!(["agent_liveness"]);
                }
                if self.rng.below(5) > 0 {
                    let end = at + (1 + self.rng.below(30)) * M;
                    let words = self.rng.below(400);
                    let event = self.push(
                        device,
                        end,
                        "agent.run.end",
                        "agent",
                        json!({"status": "completed", "visible_words": words}),
                    );
                    event["run_id"] = json!(run);
                }
            }
            _ => {
                let mut payload = json!({"turn_id": "t"});
                if self.rng.below(2) == 0 {
                    payload["composition_ms"] = json!(self.rng.below(15) * M);
                }
                if self.rng.below(3) == 0 {
                    payload["present_ms"] = json!(self.rng.below(15) * M);
                }
                if self.rng.below(2) == 0 {
                    payload["typed_ms"] = json!(self.rng.below(15) * M);
                }
                self.push(device, at, "human.prompt.submit", "human", payload);
            }
        }
        // A night away: locked, sometimes asleep too, and back hours later.
        if self.rng.below(25) == 0 {
            self.night(device);
        }
        self.now += match self.rng.below(20) {
            0 => QUIET_MS + self.rng.below(600) * M,
            1 => 30 * M,
            _ => self.rng.below(90) * S,
        };
    }
}

fn history(seed: u64) -> Vec<Event> {
    let mut history = History {
        rng: Rng(seed),
        now: BASE,
        sequence: 0,
        events: Vec::new(),
    };
    for _ in 0..140 {
        history.step();
    }
    let mut events: Vec<Event> = history
        .events
        .into_iter()
        .map(|value| {
            let envelope: Envelope = serde_json::from_value(value).expect("an envelope");
            Event::check(envelope).expect("a valid event")
        })
        .collect();
    events.sort_by_key(|e| (e.envelope.occurred_at_ms, e.envelope.event_id));
    events
}

#[test]
fn a_resumed_count_is_the_full_count() {
    resumes_exactly(&Policy::strict());
    resumes_exactly(&Policy::strict_v2());
    resumes_exactly(&Policy::strict_v3());
    resumes_exactly(&Policy::strict_v4());
    resumes_exactly(&Policy::strict_v5());
}

fn resumes_exactly(policy: &Policy) {
    let (mut cuts, mut credited_both_sides, mut after_absence) = (0, 0, 0);
    for seed in 0..400 {
        let events = history(seed);
        let last = events.last().expect("events").envelope.occurred_at_ms;
        let cutoff = last + 24 * 60 * M;
        let Some(point) = checkpoint::checkpoint(&events, policy, last - M) else {
            continue;
        };
        cuts += 1;
        let later: Vec<Event> = events
            .iter()
            .filter(|e| e.envelope.occurred_at_ms >= point.cut_ms)
            .cloned()
            .collect();
        assert!(point.accepts(&later), "seed {seed}");
        let full = compute(&events, policy, cutoff);
        let inputs: Vec<[u8; 32]> = events.iter().map(Event::digest).collect();
        // Stored and read back, as a server does it.
        let stored: checkpoint::Checkpoint =
            serde_json::from_str(&serde_json::to_string(&point).expect("serializes"))
                .expect("reads back");
        let resumed = stored.resume(&later, policy, cutoff, &inputs);
        assert_eq!(resumed, full, "seed {seed}, cut {}", point.cut_ms);
        after_absence += usize::from(point.floor_ms > point.cut_ms - 5 * M);
        let after = full.spans.iter().any(|s| s.span.start >= point.cut_ms);
        credited_both_sides += usize::from(after && !point.prefix.spans.is_empty());
    }
    // Or the test proves nothing.
    assert!(cuts > 100, "{cuts} histories could be cut");
    assert!(credited_both_sides > 50, "{credited_both_sides}");
    assert!(
        after_absence > 20,
        "{after_absence} cuts right after an absence"
    );
}

#[test]
fn a_locked_night_can_be_cut() {
    let mut history = History {
        rng: Rng(1),
        now: BASE,
        sequence: 0,
        events: Vec::new(),
    };
    let work = |history: &mut History| {
        let at = history.now;
        let event = history.push(
            1,
            at,
            "human.activity.span",
            "human",
            json!({"surface": "editor", "activity": "edit"}),
        );
        event["duration_ms"] = json!(5 * M);
        event
            .as_object_mut()
            .expect("object")
            .remove("monotonic_ms");
        history.now += 6 * M;
    };
    work(&mut history);
    history.night(1);
    let morning = history.now;
    work(&mut history);
    let mut events: Vec<Event> = history
        .events
        .into_iter()
        .map(|mut value| {
            value
                .as_object_mut()
                .expect("object")
                .remove("monotonic_ms");
            Event::check(serde_json::from_value(value).expect("an envelope")).expect("valid")
        })
        .collect();
    events.sort_by_key(|e| (e.envelope.occurred_at_ms, e.envelope.event_id));
    let policy = Policy::strict();
    let point = checkpoint::checkpoint(&events, &policy, i64::MAX).expect("a cut");
    assert_eq!(point.cut_ms, morning);
    assert!(point.floor_ms > BASE && point.floor_ms <= morning);
}

#[test]
fn a_checkpoint_refuses_what_reaches_back() {
    let policy = Policy::strict();
    let (events, point) = (0..400)
        .find_map(|seed| {
            let events = history(seed);
            let point = checkpoint::checkpoint(&events, &policy, i64::MAX)?;
            (!point.reach.runs.is_empty()).then_some((events, point))
        })
        .expect("some history has a run before its cut");
    let earlier = events
        .iter()
        .find(|e| e.envelope.occurred_at_ms < point.cut_ms)
        .expect("an earlier event");
    assert!(
        !point.accepts(std::slice::from_ref(earlier)),
        "a late arrival"
    );

    let (device, run) = point.reach.runs.iter().next().expect("a run").clone();
    let mut envelope = events.last().expect("events").envelope.clone();
    envelope.device_id = device;
    envelope.run_id = serde_json::from_value(json!(run)).expect("a run id");
    envelope.occurred_at_ms = point.cut_ms + M;
    let resumed = Event {
        envelope,
        payload: events.last().expect("events").payload.clone(),
    };
    assert!(!point.accepts(&[resumed]), "a run that carries on");

    // A delegation allowance looks back further than any cut, so it is never split.
    assert!(checkpoint::checkpoint(&events, &Policy::diminishing(), i64::MAX).is_none());
}

#[test]
fn a_short_session_settles_only_after_quiet_and_resumes_exactly() {
    let mut history = History {
        rng: Rng(42),
        now: BASE,
        sequence: 0,
        events: Vec::new(),
    };
    let cut = BASE + 10 * S + QUIET_MS;
    for at in [BASE, cut, cut + 24 * 60 * M] {
        let event = history.push(
            1,
            at,
            "human.activity.span",
            "human",
            json!({"surface": "editor", "activity": "edit"}),
        );
        event["duration_ms"] = json!(10 * S);
        event.as_object_mut().unwrap().remove("monotonic_ms");
    }
    let events: Vec<_> = history
        .events
        .into_iter()
        .map(|value| Event::check(serde_json::from_value(value).unwrap()).unwrap())
        .collect();
    let policy = Policy::strict_v5();
    let earlier = &events[..1];
    assert!(checkpoint::checkpoint(earlier, &policy, cut - 1).is_none());
    assert!(checkpoint::checkpoint(earlier, &Policy::diminishing(), cut).is_none());
    let point = checkpoint::checkpoint(earlier, &policy, cut).unwrap();
    assert_eq!(point.cut_ms, cut);
    assert!(!point.accepts(earlier));
    for end in 1..=events.len() {
        let later = &events[1..end];
        assert!(point.accepts(later));
        let cutoff = cut + 48 * 60 * M;
        let inputs: Vec<_> = events[..end].iter().map(Event::digest).collect();
        assert_eq!(
            point.resume(later, &policy, cutoff, &inputs),
            compute(&events[..end], &policy, cutoff)
        );
    }
}

#[test]
fn resumed_many_project_summary_matches_full_replay_including_late_suffix() {
    let policy = Policy::strict_v5();
    let mut h = History {
        rng: Rng(1),
        now: BASE,
        sequence: 0,
        events: Vec::new(),
    };
    let cut = BASE + QUIET_MS + M;
    for (start, projects) in [(BASE, 0..32), (cut, 16..48)] {
        for (i, p) in projects.enumerate() {
            let at = start + i as i64 * S;
            let edit = h.push(
                1,
                at,
                "human.activity.span",
                "human",
                json!({"surface":"editor","activity":"edit"}),
            );
            edit["project_id"] = json!(Uuid::from_u128(100 + p));
            edit["duration_ms"] = json!(500);
        }
    }
    let events: Vec<_> = h.events.iter().map(|v| Event::parse(v).unwrap()).collect();
    let checkpoint = checkpoint::checkpoint(&events[..32], &policy, cut).unwrap();
    let suffix: Vec<_> = events[32..].iter().rev().cloned().collect();
    assert!(checkpoint.accepts(&suffix));
    assert!(!checkpoint.accepts(&events[..1]));
    let inputs: Vec<_> = events.iter().map(Event::digest).collect();
    let resumed = checkpoint.resume(&suffix, &policy, cut + M, &inputs);
    let full = compute(&events, &policy, cut + M);
    assert_eq!(full.projects.len(), 48);
    assert_eq!(
        serde_json::to_vec(&resumed).unwrap(),
        serde_json::to_vec(&full).unwrap()
    );
}
