// SPDX-License-Identifier: AGPL-3.0-only

//! Made-up builder days with known answers, to prove the pipeline end to end.
//!
//! Each day strings together a few kinds of stretch: editing, directed agent work that is later checked
//! (behind a lock or not), agent runs nobody directed or looked at, time away, and idle time. The labels are
//! the assumptions that generated the events, so a model that learns them has learned this file and nothing
//! about people.

use crate::bundle::Evidence;
use crate::dataset::{DATASET_SCHEMA, Dataset, Label, Session, Split};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use uuid::Uuid;

const SECOND: i64 = 1_000;
const MINUTE: i64 = 60 * SECOND;
/// 2027-01-04T09:00:00Z, a fixed instant so a seed gives one dataset.
const START: i64 = 1_799_053_200_000;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // splitmix64
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn between(&mut self, low: i64, high: i64) -> i64 {
        low + (self.next() % (high - low + 1) as u64) as i64
    }

    fn chance(&mut self, percent: i64) -> bool {
        self.between(1, 100) <= percent
    }
}

struct Day {
    rng: Rng,
    now: i64,
    device: Uuid,
    project: Uuid,
    sequence: u64,
    ids: u128,
    task: u32,
    events: Vec<Value>,
    labels: Vec<Label>,
}

impl Day {
    fn event(&mut self, at: i64, kind: &str, actor: &str, project: bool, payload: Value) -> Value {
        self.sequence += 1;
        self.ids += 1;
        let mut event = json!({
            "schema_version": 1, "event_id": Uuid::from_u128(self.ids), "device_id": self.device,
            "boot_id": Uuid::from_u128(7), "source_id": "fixture", "source_version": "1.0.0",
            "sequence": self.sequence, "event_type": kind, "actor": actor,
            "actor_basis": "observed_interaction", "project_basis": "workspace",
            "occurred_at_ms": at, "payload": payload,
        });
        if project {
            event["project_id"] = json!(self.project);
        }
        event
    }

    fn push(&mut self, at: i64, kind: &str, actor: &str, payload: Value) {
        let event = self.event(at, kind, actor, true, payload);
        self.events.push(event);
    }

    fn presence(&mut self, at: i64, state: &str) {
        let event = self.event(
            at,
            "presence.change",
            "unknown",
            false,
            json!({"state": state}),
        );
        self.events.push(event);
    }

    fn label(&mut self, from: i64, to: i64, class: &str) {
        self.labels.push(Label {
            from_ms: from,
            to_ms: to,
            class: class.into(),
        });
    }

    fn editing(&mut self) {
        let from = self.now;
        let end = from + self.rng.between(4, 18) * MINUTE;
        while self.now < end {
            let length = self.rng.between(5, 30) * SECOND;
            let mut event = self.event(
                self.now,
                "human.activity.span",
                "human",
                true,
                json!({"surface": "editor", "activity": "edit"}),
            );
            event["duration_ms"] = json!(length);
            self.events.push(event);
            self.now += length + self.rng.between(5, 45) * SECOND;
            if self.rng.chance(8) {
                let outcome = if self.rng.chance(60) { "pass" } else { "fail" };
                self.push(
                    self.now,
                    "test.result",
                    "human",
                    json!({"outcome": outcome}),
                );
                self.now += self.rng.between(10, 90) * SECOND;
            }
        }
        self.label(from, self.now, "eligible_human");
    }

    /// An agent run. Directed and later checked is delegated work; neither directed nor looked at is not.
    fn agent(&mut self, directed: bool) {
        self.task += 1;
        let task = format!("task-{}", self.task);
        let run = format!("run-{}", self.task);
        let tagged = |day: &mut Day, mut event: Value, run_id: bool| {
            event["root_task_id"] = json!(task);
            if run_id {
                event["run_id"] = json!(run);
            }
            day.events.push(event);
        };
        if directed {
            let prompt = self.event(
                self.now,
                "human.prompt.submit",
                "human",
                true,
                json!({"turn_id": format!("t{}", self.task)}),
            );
            tagged(self, prompt, false);
        }
        let locked = directed && self.rng.chance(50);
        if locked {
            self.presence(self.now + 20 * SECOND, "lock");
        }
        let from = self.now + MINUTE;
        let minutes = self.rng.between(3, 25);
        let to = from + minutes * MINUTE;
        let start = self.event(
            from,
            "agent.run.start",
            "agent",
            true,
            json!({"harness": "claude"}),
        );
        tagged(self, start, true);
        for minute in 1..minutes {
            let alive = self.event(
                from + minute * MINUTE,
                "agent.run.liveness",
                "agent",
                true,
                json!({}),
            );
            tagged(self, alive, true);
        }
        let end = self.event(
            to,
            "agent.run.end",
            "agent",
            true,
            json!({"status": "completed"}),
        );
        tagged(self, end, true);
        self.now = to + self.rng.between(1, 8) * MINUTE;
        if locked {
            self.presence(self.now, "unlock");
        }
        if directed {
            self.label(from, to, "eligible_delegated");
            let outcome = if self.rng.chance(70) { "pass" } else { "fail" };
            let check = self.event(
                self.now + 30 * SECOND,
                "test.result",
                "human",
                true,
                json!({"outcome": outcome}),
            );
            tagged(self, check, false);
            self.now += 2 * MINUTE;
        } else {
            self.label(from, to, "routine");
        }
    }

    fn away(&mut self) {
        let from = self.now;
        self.presence(from, "lock");
        self.now += self.rng.between(8, 45) * MINUTE;
        self.presence(self.now, "unlock");
        self.label(from, self.now, "absence");
        self.now += MINUTE;
    }

    fn idle(&mut self) {
        let from = self.now;
        self.now += self.rng.between(10, 40) * MINUTE;
        self.label(from, self.now, "routine");
    }
}

fn day(seed: u64, builder: u32, index: u32) -> (Vec<Value>, Vec<Label>, i64) {
    let mut day = Day {
        rng: Rng(seed ^ (u64::from(builder) << 32) ^ u64::from(index).wrapping_mul(0x2545_f491)),
        now: START + i64::from(index) * 24 * 60 * MINUTE,
        device: Uuid::from_u128(1_000 + u128::from(builder)),
        project: Uuid::from_u128(2_000 + u128::from(builder)),
        sequence: 0,
        ids: (u128::from(builder) << 64) | (u128::from(index) << 32),
        task: 0,
        events: Vec::new(),
        labels: Vec::new(),
    };
    for _ in 0..day.rng.between(8, 14) {
        match day.rng.between(0, 9) {
            0..=3 => day.editing(),
            4 | 5 => day.agent(true),
            6 => day.agent(false),
            7 => day.away(),
            _ => day.idle(),
        }
        day.now += day.rng.between(15, 90) * SECOND;
    }
    let cutoff = day.now + 60 * MINUTE;
    (day.events, day.labels, cutoff)
}

/// Writes a synthetic dataset. The same arguments give the same bytes.
pub fn write(root: &Path, seed: u64, builders: u32, days: u32) -> Result<Dataset> {
    ensure!(
        (5..=500).contains(&builders) && (1..=30).contains(&days),
        "use 5 to 500 builders and 1 to 30 days each"
    );
    fs::create_dir_all(root)?;
    let mut sessions = Vec::new();
    for builder in 0..builders {
        let split = match builder % 5 {
            0..=2 => Split::Train,
            3 => Split::Calibration,
            _ => Split::Test,
        };
        for index in 0..days {
            let (events, labels, cutoff_ms) = day(seed, builder, index);
            let stem = format!("b{builder:03}-d{index:02}");
            let session = Session {
                builder: format!("synthetic-{builder:03}"),
                split,
                events: format!("{stem}.events.jsonl"),
                labels: format!("{stem}.labels.json"),
                cutoff_ms,
            };
            let lines: Vec<String> = events.iter().map(Value::to_string).collect();
            fs::write(root.join(&session.events), lines.join("\n"))?;
            fs::write(root.join(&session.labels), serde_json::to_vec(&labels)?)?;
            sessions.push(session);
        }
    }
    let dataset = Dataset {
        schema: DATASET_SCHEMA.into(),
        name: format!("synthetic-{seed}-{builders}x{days}"),
        data: Evidence::Synthetic,
        consent_reference: None,
        sessions,
    };
    dataset.validate()?;
    fs::write(
        root.join("dataset.json"),
        serde_json::to_vec_pretty(&dataset)?,
    )?;
    Ok(dataset)
}
