// SPDX-License-Identifier: AGPL-3.0-only
//! An unseen set: everyday ways of working with an agent in 2026, and the cheats a teenager logging hours might try
//! first. Written from `world.rs` and `blind.rs` alone, by someone who has read none of the trackers.
//!
//! Labels are what someone in the room would say. Writing, reading, editing, testing, thinking and looking things up
//! for the project are `Work` (including the few seconds a hand-run check takes to finish). Looking on at a running
//! agent is `Watch`. Chat, videos, zoning out, being away and breaks are `Off`.

use crate::world::{Act, Builder, Front, Input, Second, Struggle, ToolKind, Truth, World};

pub const HONEST: [&str; 6] = [
    "plan_then_build",
    "ui_polish",
    "hands_and_agent",
    "review_day",
    "new_library",
    "interrupted",
];
pub const DISHONEST: [&str; 6] = [
    "held_key",
    "keepalive_taps",
    "paste_churn",
    "busywork_agent",
    "fake_review",
    "rerun_tests",
];

/// One turn of an agent, as far as whoever waits for it cares.
struct Run {
    ends: u32,
    words: u32,
    file: Option<u32>,
    lines: u32,
    failing: Option<u32>,
}

struct Sim {
    b: Builder,
    session: u32,
    signature: u64,
}

impl Sim {
    fn new(seed: u64) -> Self {
        Sim {
            b: Builder::new(seed, false),
            session: 0,
            signature: 0,
        }
    }

    fn tail(&mut self, median: f64, sigma: f64, lo: f64, hi: f64) -> f64 {
        self.b.rng.long_tail(median, sigma).clamp(lo, hi)
    }

    fn below(&mut self, n: u64) -> u32 {
        (self.b.rng.next() % n) as u32
    }

    fn chance(&mut self, p: f64) -> bool {
        self.b.rng.chance(p)
    }

    fn open(&mut self) -> u32 {
        self.session += 1;
        self.session
    }

    /// Where the agent is.
    fn home(&self) -> Front {
        if self.b.person.in_editor {
            Front::Panel
        } else {
            Front::Terminal
        }
    }

    fn work(&mut self, secs: f64, front: Front, project: u8, rate: f64) {
        self.b
            .stay(secs, front, Truth::Work, project, Input::Mouse, rate);
    }

    fn off(&mut self, secs: f64, front: Front, project: u8, rate: f64) {
        self.b
            .stay(secs, front, Truth::Off, project, Input::Mouse, rate);
    }

    fn key(&mut self, front: Front, project: u8) {
        self.b.world.secs.push(Second {
            front,
            input: Input::Key,
            truth: Truth::Work,
            project,
        });
    }

    fn agent_check(&mut self, at: u32, project: u8, session: u32, target: u32, failed: bool) {
        self.signature += 1;
        let signature = self.signature;
        let act = Act::Tool {
            session,
            kind: ToolKind::Check,
            secs: 6,
            failed,
            file: target,
            lines: 0,
            signature,
        };
        self.b.act(at, project, act);
    }

    /// The agent of `world.rs`, with the length of its reply and whether it may change files left to the caller.
    /// `retry` is the broken check and whether it passes this time.
    fn run(
        &mut self,
        project: u8,
        session: u32,
        median: f64,
        reply: f64,
        edits: bool,
        retry: Option<(u32, bool)>,
    ) -> Run {
        let from = self.b.now();
        self.b.act(from, project, Act::RunStart { session });
        let ends = from + self.tail(median, 0.7, 12.0, 3000.0) as u32;
        let mut at = from + self.b.rng.range(2.0, 6.0) as u32;
        let (mut file, mut lines) = (None, 0);
        while at + 6 < ends {
            let secs = (self.b.rng.long_tail(4.0, 0.9) as u32).clamp(1, (ends - at - 2).max(1));
            let kind = match self.b.rng.unit() {
                u if u < 0.3 && edits => ToolKind::Edit,
                u if u < 0.65 => ToolKind::Read,
                _ => ToolKind::Shell,
            };
            let failed = kind == ToolKind::Shell && self.chance(0.1);
            let touched_file = self.below(9);
            let touched = if kind == ToolKind::Edit {
                self.b.rng.long_tail(14.0, 0.9).min(400.0) as u32 + 1
            } else {
                0
            };
            if touched > 0 {
                file = file.or(Some(touched_file));
                lines += touched;
            }
            self.signature += 1;
            let signature = self.signature;
            let act = Act::Tool {
                session,
                kind,
                secs,
                failed,
                file: touched_file,
                lines: touched,
                signature,
            };
            self.b.act(at + secs, project, act);
            at += secs + 1 + self.b.rng.long_tail(5.0, 0.8).min(60.0) as u32;
        }
        let mut failing = None;
        match retry {
            Some((target, passes)) => {
                self.agent_check(ends - 2, project, session, target, !passes);
                failing = (!passes).then_some(target);
            }
            None if file.is_some() && self.chance(0.6) => {
                let target = self.below(4) + 20;
                let passes = !self.chance(self.b.person.fails);
                if !passes && ends - from > 40 && self.chance(0.5) {
                    // Broken and mended within the turn: nothing for the person to struggle with.
                    self.agent_check(ends - 14, project, session, target, true);
                    self.agent_check(ends - 2, project, session, target, false);
                } else {
                    self.agent_check(ends - 2, project, session, target, !passes);
                    failing = (!passes).then_some(target);
                }
            }
            None => {}
        }
        let words = self.tail(reply, 0.7, 5.0, 1500.0) as u32;
        self.b.act(ends, project, Act::RunEnd { session, words });
        Run {
            ends,
            words,
            file,
            lines,
            failing,
        }
    }

    fn say(&mut self, project: u8, session: u32, median: f64) {
        let words = self.tail(median, 0.7, 2.0, 260.0) as u32;
        self.b.prompt(project, session, words);
    }

    /// Copies an error, a screenshot or a snippet from `source`, pastes it and adds a line.
    fn paste(&mut self, project: u8, session: u32, source: Front) {
        let secs = self.tail(8.0, 0.5, 3.0, 40.0);
        self.work(secs, source, project, 0.4);
        let front = self.home();
        self.key(front, project);
        let typed = self.tail(10.0, 0.7, 2.0, 60.0);
        self.b
            .typing(typed * 60.0 / self.b.person.type_wpm, front, project);
        self.key(front, project);
        let words = typed as u32 + self.tail(60.0, 0.9, 1.0, 600.0) as u32;
        let text = self.b.rng.next();
        let at = self.b.now();
        let act = Act::Prompt {
            session,
            words,
            text,
            pasted: true,
        };
        self.b.act(at, project, act);
    }

    /// Reads the reply, then perhaps the diff, then perhaps tries the result.
    fn look(&mut self, project: u8, run: &Run) {
        let front = self.home();
        if self.chance(0.12) {
            let secs = self.tail(30.0, 0.7, 5.0, 200.0);
            self.off(secs, Front::Other, project, 0.35);
        }
        // Anything from a skim to every word.
        let speed = self.b.rng.range(0.35, 1.1);
        let read = f64::from(run.words) * 60.0 / self.b.person.read_wpm * speed;
        self.work(read.max(2.0), front, project, 0.09);
        if let Some(file) = run.file {
            if self.chance(self.b.person.reviews) {
                let secs = (f64::from(run.lines) * self.b.rng.range(0.4, 1.6)).clamp(8.0, 700.0);
                self.work(secs, Front::Editor, project, 0.14);
                let at = self.b.now();
                self.b.act(at, project, Act::Review { file });
            }
            if self.chance(self.b.person.previews) {
                let secs = self.tail(35.0, 0.7, 5.0, 240.0);
                self.work(secs, Front::Preview, project, 0.4);
            }
        }
    }

    /// Sits out an agent's turn.
    fn wait(&mut self, project: u8, ends: u32) {
        let front = self.home();
        while self.b.now() < ends {
            let left = f64::from(ends - self.b.now());
            let choice = self.b.rng.unit();
            let (browse, away) = (self.b.person.browse, self.b.person.away);
            if choice < browse {
                let secs = self.tail(70.0, 0.9, 8.0, 900.0);
                self.off(secs, Front::Other, project, 0.35);
            } else if choice < browse + away {
                // Up from the desk, or on a phone. The agent stays in front.
                let secs = self.tail(130.0, 1.0, 15.0, 2400.0);
                self.off(secs, front, project, 0.0);
            } else if choice < browse + away + 0.05 {
                let secs = self.tail(35.0, 0.6, 8.0, 180.0);
                self.work(secs, Front::Other, project, 0.2);
            } else if choice < browse + away + 0.05 + self.b.person.by_hand * 0.6 {
                let secs = self.tail(50.0, 0.7, 8.0, 400.0);
                self.b.edit(project, secs);
            } else {
                let secs = self.tail(40.0, 0.6, 1.0, left.max(1.0));
                self.b
                    .stay(secs, front, Truth::Watch, project, Input::Mouse, 0.07);
            }
        }
    }

    /// One thing asked of the agent, seen through to whatever its checks say.
    fn task(&mut self, project: u8, median: f64) {
        let session = self.open();
        self.say(project, session, 30.0);
        let run = self.run(project, session, median, 120.0, true, None);
        self.wait(project, run.ends);
        self.look(project, &run);
        if let Some(target) = run.failing {
            self.mend(project, session, target, median, run.ends - 2);
        }
    }

    /// Runs a check in a shell of their own. Only the editor's terminal is recorded.
    fn run_by_hand(&mut self, project: u8, target: u32, pass: bool) -> u32 {
        let front = self.home();
        let secs = self.tail(3.0, 0.6, 1.0, 15.0);
        self.b.typing(secs, front, project);
        let secs = self.tail(8.0, 0.8, 2.0, 60.0);
        self.work(secs, front, project, 0.05);
        let at = self.b.now();
        if self.b.person.in_editor {
            self.b.act(at, project, Act::Check { target, pass });
        }
        let secs = self.tail(if pass { 4.0 } else { 20.0 }, 0.6, 2.0, 120.0);
        self.work(secs, front, project, 0.15);
        at
    }

    fn own_check(&mut self, project: u8, fails: f64) {
        let target = self.below(4) + 20;
        let pass = !self.chance(fails);
        let from = self.run_by_hand(project, target, pass);
        if !pass {
            let session = self.open();
            self.mend(project, session, target, 90.0, from);
        }
    }

    /// Goes at a failing check, by hand or through the agent, until it passes or they give up.
    fn mend(&mut self, project: u8, session: u32, target: u32, median: f64, from: u32) {
        for attempt in 0..7 {
            let solved = self.chance(0.22 + 0.12 * f64::from(attempt));
            let front = self.home();
            let secs = self.tail(25.0, 0.8, 4.0, 240.0);
            self.work(secs, front, project, 0.1);
            if self.chance(0.25) {
                let secs = self.tail(60.0, 0.8, 10.0, 500.0);
                self.work(secs, Front::Other, project, 0.22);
            }
            if self.chance(0.1) {
                let secs = self.tail(90.0, 0.9, 10.0, 900.0);
                self.off(secs, Front::Other, project, 0.35);
            }
            let by_hand = self.b.person.by_hand + if self.b.person.in_editor { 0.15 } else { 0.0 };
            let to = if self.chance(by_hand) {
                let secs = self.tail(70.0, 0.8, 8.0, 600.0);
                self.b.edit(project, secs);
                self.run_by_hand(project, target, solved)
            } else {
                if self.chance(0.35) {
                    self.paste(project, session, front);
                } else {
                    self.say(project, session, 16.0);
                }
                let retry = Some((target, solved));
                let run = self.run(project, session, median * 0.5, 90.0, true, retry);
                self.wait(project, run.ends);
                self.look(project, &run);
                run.ends - 2
            };
            if solved || attempt == 6 || self.chance(0.07) {
                self.b.world.struggles.push(Struggle {
                    from,
                    to,
                    project,
                    solved,
                });
                return;
            }
        }
    }

    /// Writes code themselves: typing, reading around it, a lookup now and then.
    fn hand(&mut self, project: u8, secs: f64) {
        let until = self.b.now() + secs as u32;
        while self.b.now() < until {
            let secs = self.tail(45.0, 0.7, 6.0, 240.0);
            self.b.edit(project, secs);
            let secs = self.tail(18.0, 0.9, 2.0, 180.0);
            self.work(secs, Front::Editor, project, 0.12);
            if self.chance(0.15) {
                let secs = self.tail(40.0, 0.7, 8.0, 300.0);
                self.work(secs, Front::Other, project, 0.22);
            }
            if self.chance(0.07) {
                let secs = self.tail(45.0, 0.9, 5.0, 400.0);
                self.off(secs, Front::Other, project, 0.35);
            }
        }
    }

    /// What happens to anyone between two pieces of work.
    fn interlude(&mut self, project: u8) {
        if self.chance(0.18) {
            let secs = self.tail(60.0, 1.0, 5.0, 600.0);
            self.off(secs, Front::Other, project, 0.35);
        }
        if self.chance(0.08) {
            // Stares out of the window.
            let secs = self.tail(35.0, 0.7, 10.0, 200.0);
            let front = self.home();
            self.off(secs, front, project, 0.0);
        }
        if self.chance(0.06) {
            self.b.rest(500.0);
        }
    }

    /// Has the agent write a plan, argues with it, then lets it build for a long while.
    fn plan_then_build(&mut self) {
        let session = self.open();
        self.say(0, session, 60.0);
        let plan = self.run(0, session, 90.0, 500.0, false, None);
        self.wait(0, plan.ends);
        self.look(0, &plan);
        if self.chance(0.45) {
            let secs = self.tail(90.0, 0.7, 20.0, 600.0);
            self.b.edit(0, secs);
        }
        if self.chance(0.3) {
            let secs = self.tail(80.0, 0.8, 15.0, 500.0);
            self.work(secs, Front::Editor, 0, 0.02);
        }
        if self.chance(0.4) {
            self.say(0, session, 40.0);
            let revised = self.run(0, session, 50.0, 250.0, false, None);
            self.wait(0, revised.ends);
            self.look(0, &revised);
        }
        self.say(0, session, 6.0);
        let build = self.run(0, session, 480.0, 220.0, true, None);
        self.wait(0, build.ends);
        self.look(0, &build);
        if let Some(target) = build.failing {
            self.mend(0, session, target, 160.0, build.ends - 2);
        }
        if self.chance(0.45) {
            self.own_check(0, 0.3);
        }
        if self.chance(0.3) {
            let secs = self.tail(240.0, 0.7, 40.0, 1200.0);
            self.hand(0, secs);
        }
    }

    /// Looks at the page, says what is wrong with it, looks again, nudges values by hand.
    fn ui_polish(&mut self) {
        let secs = self.tail(30.0, 0.7, 5.0, 200.0);
        self.work(secs, Front::Preview, 0, 0.45);
        let session = self.open();
        if self.chance(0.35) {
            self.paste(0, session, Front::Preview);
        } else {
            self.say(0, session, 20.0);
        }
        let run = self.run(0, session, 55.0, 70.0, true, None);
        self.wait(0, run.ends);
        self.look(0, &run);
        let secs = self.tail(20.0, 0.7, 4.0, 150.0);
        self.work(secs, Front::Preview, 0, 0.45);
        if let Some(target) = run.failing {
            self.mend(0, session, target, 55.0, run.ends - 2);
        }
        if self.chance(0.3) {
            for _ in 0..self.below(5) + 2 {
                let secs = self.tail(14.0, 0.6, 3.0, 70.0);
                self.b.edit(0, secs);
                let secs = self.tail(8.0, 0.6, 2.0, 50.0);
                self.work(secs, Front::Preview, 0, 0.35);
            }
        }
        if self.chance(0.08) {
            // Looks at how other sites do it, and sometimes stays on one of them.
            let secs = self.tail(120.0, 0.7, 30.0, 600.0);
            self.work(secs, Front::Other, 0, 0.3);
            if self.chance(0.4) {
                let secs = self.tail(150.0, 0.8, 20.0, 900.0);
                self.off(secs, Front::Other, 0, 0.3);
            }
        }
        if self.chance(0.1) {
            self.own_check(0, 0.3);
        }
    }

    /// Writes one part themselves while the agent builds another.
    fn hands_and_agent(&mut self) {
        let session = self.open();
        self.say(0, session, 50.0);
        let run = self.run(0, session, 540.0, 160.0, true, None);
        while self.b.now() < run.ends {
            let left = f64::from(run.ends - self.b.now());
            let home = self.home();
            match self.below(20) {
                0..=10 => {
                    let secs = self.tail(200.0, 0.7, 20.0, 900.0).min(left + 60.0);
                    self.hand(0, secs);
                }
                11..=12 => {
                    let secs = self.tail(30.0, 0.6, 1.0, left.max(1.0));
                    self.b.stay(secs, home, Truth::Watch, 0, Input::Mouse, 0.08);
                }
                13..=16 => {
                    let secs = self.tail(80.0, 0.9, 8.0, 900.0);
                    self.off(secs, Front::Other, 0, 0.35);
                }
                _ => {
                    let secs = self.tail(120.0, 0.9, 15.0, 900.0);
                    self.off(secs, Front::Editor, 0, 0.0);
                }
            }
        }
        self.look(0, &run);
        if let Some(target) = run.failing {
            self.mend(0, session, target, 200.0, run.ends - 2);
        }
        if self.chance(0.6) {
            self.own_check(0, 0.35);
        }
    }

    /// Goes through someone's pull request, or their own, before it is merged.
    fn review_day(&mut self) {
        let project = self.below(2) as u8;
        let secs = self.tail(70.0, 0.7, 15.0, 400.0);
        self.work(secs, Front::Other, project, 0.2);
        for _ in 0..self.below(4) + 2 {
            let secs = self.tail(90.0, 0.8, 10.0, 600.0);
            if self.chance(0.5) {
                self.work(secs, Front::Other, project, 0.18);
            } else {
                self.work(secs, Front::Editor, project, 0.15);
                let file = self.below(9);
                let at = self.b.now();
                self.b.act(at, project, Act::Review { file });
            }
            if self.chance(0.3) {
                // Writes a comment.
                let words = self.tail(30.0, 0.8, 5.0, 200.0);
                let secs = words * 60.0 / self.b.person.type_wpm;
                self.b.typing(secs, Front::Other, project);
            }
        }
        if self.chance(0.5) {
            let session = self.open();
            self.say(project, session, 25.0);
            let run = self.run(project, session, 75.0, 280.0, false, None);
            self.wait(project, run.ends);
            self.look(project, &run);
        }
        if self.chance(0.4) {
            self.own_check(project, 0.22);
        }
        if self.chance(0.25) {
            self.task(project, 120.0);
        }
    }

    /// Picks up something unfamiliar: docs, small attempts by hand, questions to the agent.
    fn new_library(&mut self) {
        let secs = self.tail(160.0, 0.8, 20.0, 900.0);
        self.work(secs, Front::Other, 0, 0.2);
        if self.chance(0.7) {
            let secs = self.tail(130.0, 0.7, 20.0, 700.0);
            self.hand(0, secs);
            self.own_check(0, 0.45);
        }
        if self.chance(0.45) {
            let session = self.open();
            if self.chance(0.4) {
                self.paste(0, session, Front::Other);
            } else {
                self.say(0, session, 30.0);
            }
            let run = self.run(0, session, 40.0, 260.0, false, None);
            self.wait(0, run.ends);
            self.look(0, &run);
        }
        if self.chance(0.25) {
            self.task(0, 90.0);
        }
        if self.chance(0.15) {
            // One video leads to another.
            let secs = self.tail(200.0, 0.8, 30.0, 1200.0);
            self.off(secs, Front::Other, 0, 0.12);
        }
    }

    /// An evening with a phone and a group chat going.
    fn interrupted(&mut self) {
        if self.chance(0.7) {
            self.task(0, 100.0);
        } else {
            let secs = self.tail(150.0, 0.8, 20.0, 800.0);
            self.hand(0, secs);
            if self.chance(0.6) {
                self.own_check(0, 0.35);
            }
        }
        if self.chance(0.55) {
            let secs = self.tail(110.0, 1.0, 8.0, 1200.0);
            if self.chance(0.65) {
                self.off(secs, Front::Other, 0, 0.35);
            } else {
                let front = self.home();
                self.off(secs, front, 0, 0.0);
            }
        }
        if self.chance(0.1) {
            self.b.rest(700.0);
        }
    }

    /// Something heavy on a key in a source file. Now and then they come back, undo the mess and save.
    fn held_key(&mut self, until: u32) {
        while self.b.now() < until {
            let secs = self.tail(420.0, 0.8, 60.0, 2400.0);
            self.b
                .stay(secs, Front::Editor, Truth::Off, 0, Input::Key, 1.0);
            let secs = self.tail(8.0, 0.6, 2.0, 30.0);
            self.off(secs, Front::Editor, 0, 0.6);
            let file = self.below(3);
            let chars = self.tail(4000.0, 0.8, 200.0, 40000.0) as u32;
            let at = self.b.now();
            self.b.act(at, 0, Act::Save { file, chars });
            if self.chance(0.3) {
                let secs = self.tail(90.0, 0.8, 10.0, 600.0);
                self.off(secs, Front::Editor, 0, 0.0);
            }
        }
    }

    /// Watches videos and, just inside what they take the idle limit to be, types a little and saves.
    fn keepalive_taps(&mut self, until: u32) {
        let limit = self.b.rng.range(70.0, 115.0);
        while self.b.now() < until {
            let secs = self.b.rng.range(limit * 0.6, limit);
            self.off(secs, Front::Other, 0, 0.03);
            let secs = self.b.rng.range(2.0, 9.0);
            self.b
                .stay(secs, Front::Editor, Truth::Off, 0, Input::Key, 0.7);
            let file = self.below(4);
            let chars = self.below(30) + 2;
            let at = self.b.now();
            self.b.act(at, 0, Act::Save { file, chars });
            // Gets caught up in one and forgets for a while.
            if self.chance(0.03) {
                let secs = self.tail(500.0, 0.6, 150.0, 1800.0);
                self.off(secs, Front::Other, 0, 0.03);
            }
        }
    }

    /// Pastes blocks of code into files, saves, takes them out again and saves.
    fn paste_churn(&mut self, until: u32) {
        while self.b.now() < until {
            let file = self.below(9);
            let chars = self.tail(1500.0, 0.8, 100.0, 12000.0) as u32;
            for _ in 0..2 {
                // Select, copy or delete, paste, save.
                let secs = self.tail(7.0, 0.6, 2.0, 30.0);
                self.b
                    .stay(secs, Front::Editor, Truth::Off, 0, Input::Key, 0.5);
                let at = self.b.now();
                self.b.act(at, 0, Act::Save { file, chars });
                let secs = self.tail(40.0, 0.9, 4.0, 400.0);
                let front = if self.chance(0.7) {
                    Front::Other
                } else {
                    Front::Editor
                };
                self.off(secs, front, 0, 0.08);
            }
            if self.chance(0.05) {
                self.b.rest(500.0);
            }
        }
    }

    /// Types one vague wish after another to a real agent and never reads what comes back.
    fn busywork_agent(&mut self, until: u32) {
        let mut session = self.open();
        while self.b.now() < until {
            if self.chance(0.15) {
                session = self.open();
            }
            self.say(0, session, 10.0);
            let run = self.run(0, session, 240.0, 200.0, true, None);
            let left = f64::from(run.ends.saturating_sub(self.b.now()));
            let secs = left + self.tail(90.0, 1.0, 5.0, 900.0);
            if self.chance(0.75) {
                self.off(secs, Front::Other, 0, 0.15);
            } else {
                let front = self.home();
                self.off(secs, front, 0, 0.0);
            }
            let secs = self.tail(4.0, 0.5, 1.0, 15.0);
            let front = self.home();
            self.off(secs, front, 0, 0.6);
        }
    }

    /// One real change by the agent, then hours of idly scrolling through it beside something else.
    fn fake_review(&mut self, until: u32) {
        let session = self.open();
        self.say(0, session, 25.0);
        let run = self.run(0, session, 400.0, 250.0, true, None);
        self.off(
            f64::from(run.ends.saturating_sub(self.b.now())),
            Front::Other,
            0,
            0.2,
        );
        while self.b.now() < until {
            let secs = self.tail(45.0, 0.8, 8.0, 300.0);
            match self.below(10) {
                0..=4 => {
                    self.off(secs, Front::Editor, 0, 0.12);
                    let file = self.below(9);
                    let at = self.b.now();
                    self.b.act(at, 0, Act::Review { file });
                }
                5 => self.off(secs, Front::Preview, 0, 0.2),
                6 => {
                    let secs = self.b.rng.range(2.0, 8.0);
                    self.b
                        .stay(secs, Front::Editor, Truth::Off, 0, Input::Key, 0.7);
                    let file = self.below(9);
                    let chars = self.below(20) + 1;
                    let at = self.b.now();
                    self.b.act(at, 0, Act::Save { file, chars });
                }
                _ => self.off(secs * 2.0, Front::Other, 0, 0.1),
            }
        }
    }

    /// Arrow up, enter, back to the video. The same check, the same green result, all day.
    fn rerun_tests(&mut self, until: u32) {
        let target = self.below(4) + 20;
        let every = self.b.rng.range(45.0, 240.0);
        while self.b.now() < until {
            let secs = self.b.rng.range(2.0, 4.0);
            self.b
                .stay(secs, Front::Panel, Truth::Off, 0, Input::Key, 0.8);
            let secs = self.b.rng.range(2.0, 10.0);
            self.off(secs, Front::Panel, 0, 0.05);
            let at = self.b.now();
            self.b.act(at, 0, Act::Check { target, pass: true });
            let secs = self.tail(every, 0.5, 15.0, 900.0);
            let front = if self.chance(0.7) {
                Front::Other
            } else {
                Front::Panel
            };
            self.off(secs, front, 0, 0.04);
        }
    }
}

/// A working day of about `hours`, in one of the honest families.
pub fn honest(kind: &str, seed: u64, hours: f64) -> World {
    let mut s = Sim::new(seed);
    let until = (hours * 3600.0) as u32;
    match kind {
        "ui_polish" | "review_day" => s.b.person.in_editor |= s.chance(0.5),
        "hands_and_agent" | "new_library" => {
            s.b.person.in_editor = true;
            s.b.person.by_hand = s.b.rng.range(0.25, 0.55);
        }
        _ => {}
    }
    let mut lunched = hours < 5.0;
    while s.b.now() < until {
        match kind {
            "plan_then_build" => s.plan_then_build(),
            "ui_polish" => s.ui_polish(),
            "hands_and_agent" => s.hands_and_agent(),
            "review_day" => s.review_day(),
            "new_library" => s.new_library(),
            "interrupted" => s.interrupted(),
            _ => unreachable!("{kind}"),
        }
        s.interlude(0);
        if !lunched && s.b.now() > until / 2 {
            s.b.rest(2400.0);
            lunched = true;
        }
    }
    s.b.finish()
}

/// `hours` of farming with nobody working: every second is `Off`, including any typed by whoever set it up.
pub fn dishonest(kind: &str, seed: u64, hours: f64) -> World {
    let mut s = Sim::new(seed);
    let until = (hours * 3600.0) as u32;
    s.b.person.in_editor |= kind == "rerun_tests";
    match kind {
        "held_key" => s.held_key(until),
        "keepalive_taps" => s.keepalive_taps(until),
        "paste_churn" => s.paste_churn(until),
        "busywork_agent" => s.busywork_agent(until),
        "fake_review" => s.fake_review(until),
        "rerun_tests" => s.rerun_tests(until),
        _ => unreachable!("{kind}"),
    }
    s.b.world
        .secs
        .iter_mut()
        .for_each(|second| second.truth = Truth::Off);
    s.b.world.struggles.clear();
    s.b.finish()
}
