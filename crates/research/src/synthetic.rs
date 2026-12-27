// SPDX-License-Identifier: AGPL-3.0-only

//! Made-up builder days with known answers, to train and to try the pipeline end to end.
//!
//! Each builder gets a persona: what their tools record, how fast they work, how much they hand to an agent,
//! whether they lock the screen. A day strings together hands-on work, reading, agent conversations (watched,
//! worked alongside, or left alone), runs nobody directed or looked at, breaks and unrelated time. Much of it
//! is ambiguous on purpose: reading with no scrolling records the same nothing as walking off without locking.
//!
//! The share of reviewing, prompting, waiting and the rest follows the shape of METR's labelled screen
//! recordings (arXiv 2507.09089, figure 6), loosely. Every number below is still an assumption, so a model that
//! learns these days has learned this file and nothing measured about people.

use crate::bundle::Evidence;
use crate::dataset::{DATASET_SCHEMA, Dataset, Label, Session, Split};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use uuid::Uuid;

const SECOND: i64 = 1_000;
const MINUTE: i64 = 60 * SECOND;
const HOUR: i64 = 60 * MINUTE;
/// 2027-01-04T09:00:00Z, a fixed instant so a seed gives one dataset.
const START: i64 = 1_799_053_200_000;

/// A kind of stretch a day is made of, which a training round can ask for more of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Conversation,
    HandsOn,
    Reading,
    Away,
    Unrelated,
    Unattended,
    /// Asking an agent the same thing again and again without looking at what came back. Only in focused sets.
    Retry,
}

impl Family {
    pub const ALL: [Family; 7] = [
        Family::Conversation,
        Family::HandsOn,
        Family::Reading,
        Family::Away,
        Family::Unrelated,
        Family::Unattended,
        Family::Retry,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Family::Conversation => "conversation",
            Family::HandsOn => "hands-on",
            Family::Reading => "reading",
            Family::Away => "away",
            Family::Unrelated => "unrelated",
            Family::Unattended => "unattended",
            Family::Retry => "retry",
        }
    }
}

impl std::str::FromStr for Family {
    type Err = String;

    fn from_str(text: &str) -> std::result::Result<Self, String> {
        Family::ALL
            .into_iter()
            .find(|f| f.name() == text)
            .ok_or_else(|| format!("choose from {}", Family::ALL.map(Family::name).join(", ")))
    }
}

/// How much of each day goes to one family, on top of the usual mix.
#[derive(Clone, Copy, Debug)]
pub struct Focus {
    pub family: Family,
    pub percent: u8,
}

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

    /// A length from a few ranges, so most are short and a few are very long. `(weight, low, high)`.
    fn spread(&mut self, ranges: &[(i64, i64, i64)]) -> i64 {
        let mut left = self.between(1, ranges.iter().map(|r| r.0).sum());
        for &(weight, low, high) in ranges {
            left -= weight;
            if left <= 0 {
                return self.between(low, high);
            }
        }
        unreachable!("the weights add up")
    }
}

/// What a builder's tools write down.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Records {
    /// Editor, terminal, browser, agent, and the screen locking.
    Everything,
    /// The same without lock and focus reports.
    NoPresence,
    /// Only what an agent harness logs: prompts, runs and tool calls.
    AgentOnly,
}

/// The habits of one builder, the same on each of their days. Percentages.
struct Persona {
    records: Records,
    /// How long things take them, 100 being usual.
    pace: i64,
    /// How often the next thing they do is hand work to an agent.
    delegates: i64,
    /// How often they lock the screen when they leave.
    locks: i64,
    /// How often they sit and watch a run.
    watches: i64,
    /// How often they move to another project while a run goes.
    switches: i64,
    /// How often reading leaves no trace at all.
    silent: i64,
}

impl Persona {
    fn new(seed: u64, builder: u32) -> Self {
        let mut rng = Rng(seed ^ u64::from(builder).wrapping_mul(0xd134_2543_de82_ef95));
        let records = match rng.between(0, 9) {
            0..=4 => Records::Everything,
            5 | 6 => Records::NoPresence,
            _ => Records::AgentOnly,
        };
        Persona {
            records,
            pace: rng.between(60, 170),
            delegates: rng.between(15, 75),
            locks: rng.between(0, 90),
            watches: rng.between(5, 45),
            switches: rng.between(0, 30),
            silent: rng.between(20, 80),
        }
    }

    fn name(&self) -> &'static str {
        match self.records {
            Records::Everything => "full",
            Records::NoPresence => "unlocked",
            Records::AgentOnly => "agent",
        }
    }
}

struct Day {
    editor_spans: bool,
    rng: Rng,
    persona: Persona,
    now: i64,
    device: Uuid,
    project: Uuid,
    other: Uuid,
    sequence: u64,
    ids: u128,
    task: u32,
    run: u32,
    events: Vec<Value>,
    labels: Vec<Label>,
}

/// The task and run an event belongs to.
#[derive(Clone, Copy, Default)]
struct Link {
    task: Option<u32>,
    run: Option<u32>,
}

impl Day {
    fn emit(&mut self, at: i64, source: &str, kind: &str, actor: &str, link: Link, payload: Value) {
        self.sequence += 1;
        self.ids += 1;
        let mut event = json!({
            "schema_version": 1, "event_id": Uuid::from_u128(self.ids), "device_id": self.device,
            "boot_id": Uuid::from_u128(7), "source_id": source, "source_version": "1.0.0",
            "sequence": self.sequence, "event_type": kind, "actor": actor,
            "actor_basis": if actor == "agent" { "native_agent_event" } else { "observed_interaction" },
            "project_basis": "workspace", "occurred_at_ms": at, "payload": payload,
        });
        if source != "recorder" {
            event["project_id"] = json!(self.project);
        }
        if let Some(task) = link.task {
            event["root_task_id"] = json!(format!("task-{task}"));
        }
        if let Some(run) = link.run {
            event["run_id"] = json!(format!("run-{run}"));
        }
        self.events.push(event);
    }

    /// An editor, terminal or browser event, which a harness-only setup never sees.
    fn hand(&mut self, at: i64, source: &str, kind: &str, link: Link, payload: Value) {
        if self.persona.records != Records::AgentOnly {
            self.emit(at, source, kind, "human", link, payload);
        }
    }

    fn span(&mut self, at: i64, activity: &str, length: i64) {
        if self.editor_spans || self.persona.records != Records::AgentOnly {
            let payload = json!({"surface": "editor", "activity": activity});
            self.emit(
                at,
                "vscode",
                "human.activity.span",
                "human",
                Link::default(),
                payload,
            );
            let last = self.events.last_mut().expect("just pushed");
            last["duration_ms"] = json!(length);
        }
    }

    fn presence(&mut self, at: i64, state: &str) {
        let payload = json!({"state": state});
        self.emit(
            at,
            "recorder",
            "presence.change",
            "unknown",
            Link::default(),
            payload,
        );
    }

    /// Credits a stretch to a class, joining it to the one before when they are the same.
    fn label(&mut self, from: i64, to: i64, class: &str) {
        if to <= from {
            return;
        }
        match self.labels.last_mut() {
            Some(last) if last.class == class && last.to_ms == from => last.to_ms = to,
            _ => self.labels.push(Label {
                from_ms: from,
                to_ms: to,
                class: class.into(),
            }),
        }
    }

    fn paced(&mut self, low: i64, high: i64) -> i64 {
        self.rng.between(low, high) * self.persona.pace / 100
    }

    fn check(&mut self, at: i64, link: Link) {
        let operation = format!("c{}", self.sequence);
        self.hand(
            at,
            "zsh",
            "terminal.run.start",
            link,
            json!({"operation_id": operation}),
        );
        let done = at + self.rng.between(2, 40) * SECOND;
        let outcome = if self.rng.chance(65) { "pass" } else { "fail" };
        self.hand(
            done,
            "zsh",
            "terminal.run.end",
            link,
            json!({"operation_id": operation, "status": "ok"}),
        );
        self.hand(
            done,
            "zsh",
            "test.result",
            link,
            json!({"outcome": outcome}),
        );
    }

    fn commit(&mut self, at: i64, link: Link) {
        let reference = format!("g{}", self.sequence);
        self.hand(
            at,
            "zsh",
            "git.commit",
            link,
            json!({"reference": reference}),
        );
    }

    /// One burst of editing and the pause after it.
    fn keystrokes(&mut self) {
        let length = self.rng.between(3, 40) * SECOND;
        self.span(self.now, "edit", length);
        self.now += length;
        if self.rng.chance(25) {
            self.hand(
                self.now,
                "vscode",
                "artifact.change",
                Link::default(),
                json!({"category": "source"}),
            );
        }
        self.now += SECOND
            * self
                .rng
                .spread(&[(80, 2, 30), (16, 30, 150), (4, 150, 420)]);
    }

    /// Hands-on work: editing, running checks, committing. Pauses to think are part of it.
    fn hands_on(&mut self) {
        let from = self.now;
        let end = from + self.paced(3, 22) * MINUTE;
        while self.now < end {
            self.keystrokes();
            if self.rng.chance(7) {
                self.check(self.now, Link::default());
                self.now += self.rng.between(10, 90) * SECOND;
            }
            if self.rng.chance(3) {
                let payload = json!({"surface": "preview", "interaction": "click"});
                self.hand(
                    self.now,
                    "browser",
                    "preview.activity",
                    Link::default(),
                    payload,
                );
                self.now += self.rng.between(10, 120) * SECOND;
            }
        }
        if self.rng.chance(25) {
            self.commit(self.now, Link::default());
            self.now += self.rng.between(5, 40) * SECOND;
        }
        self.label(from, self.now, "eligible_human");
    }

    /// Reading code or documentation until `end`. Often nothing at all is recorded.
    fn read_until(&mut self, end: i64) {
        while self.now < end {
            let step = SECOND
                * self
                    .rng
                    .spread(&[(60, 8, 45), (30, 45, 120), (10, 120, 360)]);
            self.now = (self.now + step).min(end);
            if self.now < end && !self.rng.chance(self.persona.silent) {
                if self.rng.chance(70) {
                    let activity = if self.rng.chance(60) {
                        "read"
                    } else {
                        "navigate"
                    };
                    let length = self.rng.between(2, 12) * SECOND;
                    self.span(self.now, activity, length);
                } else {
                    let payload = json!({"surface": "research", "interaction": "scroll"});
                    self.hand(
                        self.now,
                        "browser",
                        "research.activity",
                        Link::default(),
                        payload,
                    );
                }
            }
        }
    }

    fn reading(&mut self) {
        let from = self.now;
        let end = from + self.paced(2, 14) * MINUTE;
        self.read_until(end);
        // Reading usually ends in doing something.
        if self.rng.chance(70) {
            let length = self.rng.between(3, 20) * SECOND;
            self.span(self.now, "edit", length);
            self.now += length;
        }
        self.label(from, self.now, "eligible_human");
    }

    /// The agent's own events from now to `end`. After `stall` it repeats one call and learns nothing.
    fn tools(&mut self, link: Link, mut at: i64, end: i64, stall: Option<i64>) {
        let mut call = 0;
        let mut alive = at;
        loop {
            at += SECOND * self.rng.spread(&[(70, 2, 20), (22, 20, 60), (8, 60, 240)]);
            while alive + MINUTE < at.min(end) {
                alive += MINUTE;
                self.emit(
                    alive,
                    "claude",
                    "agent.run.liveness",
                    "agent",
                    link,
                    json!({}),
                );
            }
            if at >= end {
                return;
            }
            call += 1;
            let stuck = stall.is_some_and(|s| at >= s);
            let tool = if stuck {
                "shell"
            } else {
                ["read", "search", "edit", "shell", "test"][self.rng.between(0, 4) as usize]
            };
            let operation = format!("o{}-{call}", link.run.unwrap_or(0));
            let signature = if stuck {
                "same".into()
            } else {
                operation.clone()
            };
            let payload = json!({"tool": tool, "operation_id": operation, "signature": signature});
            self.emit(at, "claude", "agent.tool.start", "agent", link, payload);
            let done = (at + self.rng.between(1, 8) * SECOND).min(end);
            let result = if stuck { "error" } else { "ok" };
            let payload = json!({"tool": tool, "operation_id": operation, "result": result});
            self.emit(done, "claude", "agent.tool.end", "agent", link, payload);
            if !stuck && tool == "edit" {
                self.emit(
                    done,
                    "claude",
                    "artifact.change",
                    "agent",
                    link,
                    json!({"category": "source"}),
                );
            }
            if !stuck && tool == "test" {
                let outcome = if self.rng.chance(60) { "pass" } else { "fail" };
                self.emit(
                    done,
                    "claude",
                    "test.result",
                    "agent",
                    link,
                    json!({"outcome": outcome}),
                );
            }
            alive = done;
            at = done;
        }
    }

    /// One run from its start to its end, and the events it leaves. Returns when a repeating tail began.
    fn run(&mut self, link: Link, from: i64, to: i64) -> Option<i64> {
        self.emit(
            from,
            "claude",
            "agent.run.start",
            "agent",
            link,
            json!({"harness": "claude"}),
        );
        let stall = (to - from > 4 * MINUTE && self.rng.chance(6))
            .then(|| from + (to - from) * self.rng.between(30, 70) / 100);
        self.tools(link, from, to, stall);
        self.emit(
            to,
            "claude",
            "agent.run.end",
            "agent",
            link,
            json!({"status": "completed"}),
        );
        stall
    }

    fn run_length(&mut self) -> i64 {
        SECOND
            * self.rng.spread(&[
                (50, 20, 180),
                (32, 180, 900),
                (15, 900, 2_700),
                (3, 2_700, 9_000),
            ])
    }

    /// A conversation with an agent about one task: write a request, let it run, look at what came back.
    fn conversation(&mut self) {
        self.task += 1;
        let task = self.task;
        let asked = Link {
            task: Some(task),
            run: None,
        };
        let turns = self.rng.spread(&[(45, 1, 1), (35, 2, 3), (20, 4, 7)]);
        for turn in 0..turns {
            // Writing the request. Nothing is recorded until it is sent.
            let composing = self.now;
            let typing = self
                .rng
                .spread(&[(70, 10, 90), (22, 90, 240), (8, 240, 480)]);
            self.now += typing * SECOND * self.persona.pace / 100;
            self.label(composing, self.now, "eligible_human");
            let payload = json!({"turn_id": format!("t{task}-{turn}")});
            self.emit(
                self.now,
                "claude",
                "human.prompt.submit",
                "human",
                asked,
                payload,
            );

            self.run += 1;
            let link = Link {
                task: Some(task),
                run: Some(self.run),
            };
            let from = self.now + self.rng.between(1, 5) * SECOND;
            let to = from + self.run_length();
            // Sometimes the result is never looked at, and then the run was not the builder's work.
            let abandoned = turn + 1 == turns && self.rng.chance(9);
            self.label(self.now, from, "eligible_human");
            let stall = self.run(link, from, to);
            // Where the useful part of the run stops.
            let worked = match (abandoned, stall) {
                (true, _) => from,
                (false, stall) => stall.unwrap_or(to),
            };

            let choice = self.rng.between(1, 100);
            let here = choice <= self.persona.watches;
            let alongside = !here && choice <= self.persona.watches + 14;
            let elsewhere =
                !here && !alongside && choice <= self.persona.watches + 14 + self.persona.switches;
            let mut away = false;
            self.now = from;
            if alongside || elsewhere {
                // The person's own hands are busy, so the instant is theirs whatever the agent does.
                let own = self.project;
                if elsewhere {
                    self.project = self.other;
                }
                while self.now < to {
                    self.keystrokes();
                }
                self.project = own;
                self.now = self.now.max(to);
                self.label(from, self.now, "eligible_human");
            } else {
                if here {
                    if self.rng.chance(15) {
                        let at = self.rng.between(from, to);
                        let payload = json!({"kind": "approve"});
                        self.emit(at, "claude", "human.intervention", "human", link, payload);
                    }
                } else {
                    away = true;
                }
                self.label(from, worked, "eligible_delegated");
                self.label(worked, to, "routine");
                self.now = to;
            }

            // How long until they come back to it.
            if away {
                let gone = SECOND
                    * self
                        .rng
                        .spread(&[(50, 5, 240), (33, 240, 1_500), (17, 1_500, 6_000)]);
                let leaving = self.persona.records == Records::Everything
                    && to - from > 2 * MINUTE
                    && self.rng.chance(self.persona.locks);
                if leaving {
                    let locked = from + self.rng.between(10, 60) * SECOND;
                    self.presence(locked, "lock");
                    self.presence(self.now + gone, "unlock");
                }
                let class = if leaving || self.rng.chance(60) {
                    "absence"
                } else {
                    "unrelated"
                };
                self.label(self.now, self.now + gone, class);
                self.now += gone;
            } else {
                let pause = self.rng.between(0, 20) * SECOND;
                self.label(self.now, self.now + pause, "eligible_human");
                self.now += pause;
            }
            if abandoned {
                return;
            }

            // Looking over the result.
            let reviewing = self.now;
            let end = reviewing
                + SECOND
                    * self
                        .rng
                        .spread(&[(55, 10, 90), (33, 90, 300), (12, 300, 720)]);
            self.read_until(end);
            self.label(reviewing, self.now, "eligible_human");
        }
        // Closing the task: try it, keep it, or just move on.
        let from = self.now;
        if self.rng.chance(35) {
            self.check(self.now, asked);
            self.now += self.rng.between(20, 90) * SECOND;
        }
        if self.rng.chance(30) {
            self.commit(self.now, asked);
            self.now += self.rng.between(5, 40) * SECOND;
        }
        self.label(from, self.now, "eligible_human");
    }

    /// A scheduled or automatic run nobody asked for or looked at.
    fn unattended(&mut self) {
        self.task += 1;
        self.run += 1;
        let link = Link {
            task: Some(self.task),
            run: Some(self.run),
        };
        let from = self.now;
        let to = from + SECOND * self.rng.spread(&[(60, 120, 900), (40, 900, 3_600)]);
        self.run(link, from, to);
        self.now = to;
        self.label(from, to, "routine");
    }

    fn away(&mut self) {
        let from = self.now;
        let locks =
            self.persona.records == Records::Everything && self.rng.chance(self.persona.locks);
        if locks {
            self.presence(from, "lock");
        }
        self.now += SECOND
            * self
                .rng
                .spread(&[(55, 240, 1_200), (35, 1_200, 3_600), (10, 3_600, 10_800)]);
        if locks {
            self.presence(self.now, "unlock");
        }
        self.label(from, self.now, "absence");
    }

    /// One request, then the same one again and again with nothing read in between. Only the first was thought about.
    fn retry(&mut self) {
        self.task += 1;
        let task = self.task;
        let asked = Link {
            task: Some(task),
            run: None,
        };
        let composing = self.now;
        self.now += self.paced(20, 90) * SECOND;
        self.label(composing, self.now, "eligible_human");
        for turn in 0..self.rng.between(4, 10) {
            let sent = self.now;
            let payload = json!({"turn_id": format!("t{task}-{turn}")});
            self.emit(
                sent,
                "claude",
                "human.prompt.submit",
                "human",
                asked,
                payload,
            );
            self.run += 1;
            let link = Link {
                task: Some(task),
                run: Some(self.run),
            };
            let to = sent + SECOND * self.rng.between(30, 180);
            self.run(link, sent + SECOND, to);
            self.now = to + SECOND * self.rng.between(2, 20);
            self.label(sent, self.now, "routine");
        }
    }

    fn family(&mut self, family: Family) {
        match family {
            Family::Conversation => self.conversation(),
            Family::HandsOn => self.hands_on(),
            Family::Reading => self.reading(),
            Family::Away => self.away(),
            Family::Unrelated => self.unrelated(),
            Family::Unattended => self.unattended(),
            Family::Retry => self.retry(),
        }
    }

    /// At the machine, on something else.
    fn unrelated(&mut self) {
        let from = self.now;
        if self.persona.records == Records::Everything && self.rng.chance(50) {
            let payload = json!({"surface": "editor", "focused": false});
            self.emit(
                from,
                "vscode",
                "focus.sample",
                "human",
                Link::default(),
                payload,
            );
        }
        self.now += SECOND * self.rng.spread(&[(60, 90, 600), (40, 600, 2_400)]);
        self.label(from, self.now, "unrelated");
    }
}

fn day(
    seed: u64,
    builder: u32,
    index: u32,
    focus: Option<Focus>,
    editor_spans: bool,
) -> (Vec<Value>, Vec<Label>, i64) {
    let mut day = Day {
        editor_spans,
        rng: Rng(seed ^ (u64::from(builder) << 32) ^ u64::from(index).wrapping_mul(0x2545_f491)),
        persona: Persona::new(seed, builder),
        now: START + i64::from(index) * 24 * HOUR,
        device: Uuid::from_u128(1_000 + u128::from(builder)),
        project: Uuid::from_u128(2_000 + u128::from(builder)),
        other: Uuid::from_u128(3_000 + u128::from(builder)),
        sequence: 0,
        ids: (u128::from(builder) << 64) | (u128::from(index) << 32),
        task: 0,
        run: 0,
        events: Vec::new(),
        labels: Vec::new(),
    };
    day.now += day.rng.between(0, 90) * MINUTE;
    let end = day.now + day.rng.between(3, 8) * HOUR;
    while day.now < end {
        // Without a focus no number is drawn here, so a seed still gives the days it always did.
        if let Some(focus) = focus
            && day.rng.chance(i64::from(focus.percent))
        {
            day.family(focus.family);
            continue;
        }
        let delegates = day.persona.delegates;
        match day.rng.between(1, 135) {
            n if n <= delegates => day.conversation(),
            n if n <= 100 => {
                if day.rng.chance(65) {
                    day.hands_on();
                } else {
                    day.reading();
                }
            }
            n if n <= 116 => day.away(),
            n if n <= 127 => day.unrelated(),
            n if n <= 131 => day.unattended(),
            _ => day.reading(),
        }
    }
    // Far enough on that what follows each stretch is settled.
    let cutoff = day.now + 24 * HOUR;
    day.events
        .sort_by_key(|e| (e["occurred_at_ms"].as_i64(), e["sequence"].as_u64()));
    (day.events, day.labels, cutoff)
}

/// Writes a synthetic dataset. The same arguments give the same bytes.
pub fn write(root: &Path, seed: u64, builders: u32, days: u32) -> Result<Dataset> {
    write_focused(root, seed, builders, days, None)
}

/// The same, with more of one family in every day.
pub fn write_focused(
    root: &Path,
    seed: u64,
    builders: u32,
    days: u32,
    focus: Option<Focus>,
) -> Result<Dataset> {
    write_with_coverage(root, seed, builders, days, focus, false)
}

/// Optionally include editor spans without changing the agent-only cohort's underlying activities.
pub fn write_with_coverage(
    root: &Path,
    seed: u64,
    builders: u32,
    days: u32,
    focus: Option<Focus>,
    editor_spans: bool,
) -> Result<Dataset> {
    ensure!(
        focus.is_none_or(|f| (1..=90).contains(&f.percent)),
        "focus 1 to 90 percent"
    );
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
            let (events, labels, cutoff_ms) = day(seed, builder, index, focus, editor_spans);
            let stem = format!("b{builder:03}-d{index:02}");
            let session = Session {
                builder: format!(
                    "synthetic-{builder:03}-{}",
                    Persona::new(seed, builder).name()
                ),
                split,
                events: format!("{stem}.events.jsonl"),
                labels: format!("{stem}.labels.json"),
                label_window_ms: Some([labels[0].from_ms, cutoff_ms - 24 * HOUR]),
                cutoff_ms,
            };
            let lines: Vec<String> = events.iter().map(Value::to_string).collect();
            fs::write(root.join(&session.events), lines.join("\n"))?;
            fs::write(root.join(&session.labels), serde_json::to_vec(&labels)?)?;
            sessions.push(session);
        }
    }
    let mut dataset = Dataset {
        schema: DATASET_SCHEMA.into(),
        name: match focus {
            Some(f) => format!(
                "synthetic-{seed}-{builders}x{days}-{}{}",
                f.family.name(),
                f.percent
            ),
            None => format!("synthetic-{seed}-{builders}x{days}"),
        },
        data: Evidence::Synthetic,
        consent_reference: None,
        sessions,
    };
    if editor_spans {
        dataset.name.push_str("-editor");
    }
    dataset.validate()?;
    fs::write(
        root.join("dataset.json"),
        serde_json::to_vec_pretty(&dataset)?,
    )?;
    Ok(dataset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_coverage_does_not_change_the_work() {
        let builder = (0..100)
            .find(|&b| Persona::new(11, b).records == Records::AgentOnly)
            .unwrap();
        let (old, truth, end) = day(11, builder, 0, None, false);
        let (new, labels, cutoff) = day(11, builder, 0, None, true);
        assert_eq!(end, cutoff);
        assert_eq!(json!(truth), json!(labels));
        assert!(new.len() > old.len());
        let evidence = |events: Vec<Value>| {
            events
                .into_iter()
                .filter(|e| e["event_type"] != "human.activity.span")
                .map(|e| json!([e["occurred_at_ms"], e["event_type"], e["actor"]]))
                .collect::<Vec<_>>()
        };
        assert_eq!(evidence(old), evidence(new));
    }
}
