// SPDX-License-Identifier: AGPL-3.0-only
//! More ways of working and of farming time, by someone who has read `world.rs` and none of the trackers.

use crate::world::{Act, Builder, Front, Input, Second, Struggle, ToolKind, Truth, World};

pub const HONEST: [&str; 5] = [
    "beginner",
    "dictation",
    "three_agents",
    "long_think",
    "debugger",
];
pub const DISHONEST: [&str; 5] = [
    "macro_typist",
    "prompt_bot",
    "window_clicker",
    "input_replay",
    "test_toggler",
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

    fn open(&mut self) -> u32 {
        self.session += 1;
        self.session
    }

    fn home(&self) -> Front {
        if self.b.person.in_editor {
            Front::Panel
        } else {
            Front::Terminal
        }
    }

    /// At the project, with the mouse touched in a `rate` share of the seconds.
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

    fn check(&mut self, at: u32, project: u8, session: u32, target: u32, failed: bool) {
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

    /// The same agent as `world.rs`: same tools, rates and lengths. `retry` is the broken check and whether it
    /// passes this time.
    fn run(
        &mut self,
        from: u32,
        project: u8,
        session: u32,
        median: f64,
        retry: Option<(u32, bool)>,
    ) -> Run {
        self.b.act(from, project, Act::RunStart { session });
        let ends = from + self.tail(median, 0.7, 12.0, 3000.0) as u32;
        let mut at = from + self.b.rng.range(2.0, 6.0) as u32;
        let (mut file, mut lines) = (None, 0);
        while at + 6 < ends {
            let secs = (self.b.rng.long_tail(4.0, 0.9) as u32).clamp(1, (ends - at - 2).max(1));
            let kind = match self.b.rng.unit() {
                u if u < 0.3 => ToolKind::Edit,
                u if u < 0.65 => ToolKind::Read,
                _ => ToolKind::Shell,
            };
            let failed = kind == ToolKind::Shell && self.b.rng.chance(0.1);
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
                self.check(ends - 2, project, session, target, !passes);
                failing = (!passes).then_some(target);
            }
            None if file.is_some() && self.b.rng.chance(0.6) => {
                let target = self.below(4) + 20;
                let passes = !self.b.rng.chance(self.b.person.fails);
                if !passes && ends - from > 40 && self.b.rng.chance(0.5) {
                    // Broken and mended within the turn.
                    self.check(ends - 14, project, session, target, true);
                    self.check(ends - 2, project, session, target, false);
                } else {
                    self.check(ends - 2, project, session, target, !passes);
                    failing = (!passes).then_some(target);
                }
            }
            None => {}
        }
        let words = self.tail(if median > 60.0 { 130.0 } else { 80.0 }, 0.7, 5.0, 1200.0) as u32;
        self.b.act(ends, project, Act::RunEnd { session, words });
        Run {
            ends,
            words,
            file,
            lines,
            failing,
        }
    }

    /// Thinks of what to ask and sends it: typed, or for `dictation` spoken or pasted.
    fn ask(&mut self, kind: &str, project: u8, session: u32, short: bool) {
        let words = match kind {
            "beginner" => self.tail(14.0, 0.6, 3.0, 60.0),
            _ if short => self.tail(18.0, 0.7, 5.0, 160.0),
            _ => self.tail(28.0, 0.8, 3.0, 260.0),
        } as u32;
        let how = self.b.rng.unit();
        if kind != "dictation" || how > 0.85 {
            self.b.prompt(project, session, words);
            return;
        }
        let front = self.home();
        let think = self.tail(self.b.person.think, 0.6, 1.0, 90.0);
        self.work(think, front, project, 0.08);
        let words = if how < 0.6 {
            // Holds a hotkey, talks with hands off, reads it back. Dictation tools insert the text as a paste.
            let words = words * 3;
            self.key(front, project);
            let talk = f64::from(words) * 60.0 / self.b.rng.range(110.0, 170.0);
            self.work(talk, front, project, 0.0);
            self.key(front, project);
            self.work(
                f64::from(words) * 30.0 / self.b.person.read_wpm,
                front,
                project,
                0.05,
            );
            words
        } else {
            // Drafts a long one in a notes app, partly copied from an issue, then pastes it over.
            let words = words * 8;
            let typed = f64::from(words) * 0.4 * 60.0 / self.b.person.type_wpm;
            self.b.typing(typed, Front::Other, project);
            self.work(
                f64::from(words) * 30.0 / self.b.person.read_wpm,
                Front::Other,
                project,
                0.1,
            );
            words
        };
        self.key(front, project);
        let text = self.b.rng.next();
        let at = self.b.now();
        self.b.act(
            at,
            project,
            Act::Prompt {
                session,
                words,
                text,
                pasted: true,
            },
        );
    }

    /// Reads the reply, then perhaps the diff, then perhaps tries it.
    fn look(&mut self, kind: &str, project: u8, run: &Run) {
        let beginner = kind == "beginner";
        let front = self.home();
        let speed = if beginner {
            self.b.rng.range(0.9, 1.4)
        } else {
            self.b.rng.range(0.5, 1.1)
        };
        let read = f64::from(run.words) * 60.0 / self.b.person.read_wpm * speed;
        self.work(read.max(2.0), front, project, 0.08);
        if let Some(file) = run.file {
            if beginner || self.b.rng.chance(self.b.person.reviews) {
                let per_line = if beginner {
                    self.b.rng.range(2.0, 5.0)
                } else {
                    self.b.rng.range(0.4, 1.6)
                };
                let secs = (f64::from(run.lines) * per_line).clamp(8.0, 900.0);
                self.work(secs, Front::Editor, project, 0.1);
                let at = self.b.now();
                self.b.act(at, project, Act::Review { file });
            }
            if self.b.rng.chance(if beginner {
                0.6
            } else {
                self.b.person.previews
            }) {
                let secs = self.tail(35.0, 0.7, 5.0, 240.0);
                self.work(secs, Front::Preview, project, 0.4);
            }
        }
        // Follows a tutorial or the docs for the next step, in a browser that could be showing anything.
        if beginner && self.b.rng.chance(0.15) {
            let secs = self.tail(150.0, 0.7, 30.0, 700.0);
            self.work(secs, Front::Other, project, 0.15);
        }
    }

    /// Sits out an agent's turn.
    fn wait(&mut self, kind: &str, project: u8, ends: u32) {
        let front = self.home();
        while self.b.now() < ends {
            let left = f64::from(ends - self.b.now());
            let choice = self.b.rng.unit();
            let (browse, away, looking_up) = match kind {
                "beginner" => (0.0, 0.12, 0.12),
                _ => (self.b.person.browse, self.b.person.away, 0.0),
            };
            if choice < browse {
                let secs = self.tail(70.0, 0.9, 8.0, 900.0);
                self.off(secs, Front::Other, project, 0.35);
            } else if choice < browse + away {
                let secs = self.tail(
                    if kind == "beginner" { 45.0 } else { 150.0 },
                    1.0,
                    10.0,
                    3000.0,
                );
                self.off(secs, front, project, 0.0);
            } else if choice < browse + away + looking_up {
                // Searches a word the agent used.
                let secs = self.tail(30.0, 0.6, 8.0, 180.0);
                self.work(secs, Front::Other, project, 0.2);
            } else {
                let secs = self.tail(45.0, 0.6, 1.0, left.max(1.0));
                self.b
                    .stay(secs, front, Truth::Watch, project, Input::Mouse, 0.07);
            }
        }
    }

    fn task(&mut self, kind: &str, project: u8, median: f64) {
        let session = self.open();
        self.ask(kind, project, session, false);
        let run = self.run(self.b.now(), project, session, median, None);
        self.wait(kind, project, run.ends);
        self.look(kind, project, &run);
        if let Some(target) = run.failing {
            self.mend(kind, project, session, target, median, run.ends - 2);
        }
    }

    /// Goes at a failing check, by hand or through the agent, until it passes or they give up.
    fn mend(&mut self, kind: &str, project: u8, session: u32, target: u32, median: f64, from: u32) {
        for attempt in 0..8 {
            let solved = self.b.rng.chance(0.2 + 0.11 * f64::from(attempt));
            let front = self.home();
            if kind == "debugger" {
                self.dig(project);
            } else if kind == "beginner" && self.b.rng.chance(0.6) {
                // Pastes the error into a search and reads forum answers.
                let secs = self.tail(90.0, 0.7, 20.0, 600.0);
                self.work(secs, Front::Other, project, 0.2);
            }
            let to = if self.b.person.in_editor && self.b.rng.chance(self.b.person.by_hand) {
                let secs = self.tail(70.0, 0.8, 8.0, 600.0);
                self.b.edit(project, secs);
                let at = self.b.now();
                self.b.act(
                    at,
                    project,
                    Act::Check {
                        target,
                        pass: solved,
                    },
                );
                self.work(6.0, front, project, 0.2);
                at
            } else {
                self.ask(kind, project, session, true);
                let run = self.run(
                    self.b.now(),
                    project,
                    session,
                    median * 0.5,
                    Some((target, solved)),
                );
                self.wait(kind, project, run.ends);
                self.look(kind, project, &run);
                run.ends - 2
            };
            if solved || attempt == 7 || self.b.rng.chance(0.06) {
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

    /// Between two attempts at a bug: the trace, a search, the running app, and staring at it.
    fn dig(&mut self, project: u8) {
        let secs = self.tail(35.0, 0.7, 5.0, 300.0);
        self.work(secs, Front::Panel, project, 0.1);
        if self.b.rng.chance(0.5) {
            let secs = self.tail(60.0, 0.8, 8.0, 600.0);
            self.work(secs, Front::Other, project, 0.25);
        }
        if self.b.rng.chance(0.5) {
            let secs = self.tail(30.0, 0.7, 5.0, 240.0);
            self.work(secs, Front::Preview, project, 0.45);
        }
        if self.b.rng.chance(0.25) {
            let secs = self.tail(90.0, 0.7, 20.0, 600.0);
            self.work(secs, Front::Editor, project, 0.01);
        }
        // The same browser, now for something else.
        if self.b.rng.chance(0.12) {
            let secs = self.tail(120.0, 0.8, 15.0, 900.0);
            self.off(secs, Front::Other, project, 0.25);
        }
    }

    /// Minutes of thought with hands off: at the code, at the last reply, or on paper until the screen locks.
    fn ponder(&mut self) {
        let secs = self.tail(360.0, 0.7, 60.0, 1500.0);
        let home = self.home();
        match self.below(5) {
            0 | 1 => self.work(secs, Front::Editor, 0, 0.008),
            2 | 3 => self.work(secs, home, 0, 0.008),
            _ => {
                self.work(secs.min(300.0), home, 0, 0.0);
                self.work(secs - 300.0, Front::Locked, 0, 0.0);
            }
        }
    }

    /// Three agents in three projects at once, served in the order they finish.
    fn three_agents(&mut self, until: u32) {
        struct Bug {
            from: u32,
            target: u32,
            tries: u32,
            solved: bool,
        }
        let mut lanes: [(u32, Option<Run>, Option<Bug>); 3] =
            [(0, None, None), (0, None, None), (0, None, None)];
        for (p, lane) in lanes.iter_mut().enumerate() {
            lane.0 = self.open();
            self.ask("three_agents", p as u8, lane.0, false);
            let median = self.b.rng.range(120.0, 600.0);
            lane.1 = Some(self.run(self.b.now(), p as u8, lane.0, median, None));
        }
        while let Some((ends, p)) = lanes
            .iter()
            .enumerate()
            .filter_map(|(p, l)| l.1.as_ref().map(|r| (r.ends, p)))
            .min()
        {
            let project = p as u8;
            if ends > self.b.now() {
                self.between(project, ends);
                continue;
            }
            let Some(run) = lanes[p].1.take() else { break };
            self.look("three_agents", project, &run);
            if let Some(bug) = &mut lanes[p].2 {
                bug.tries += 1;
                if bug.solved || bug.tries >= 6 || self.b.rng.chance(0.08) {
                    let (from, to, solved) = (bug.from, run.ends - 2, bug.solved);
                    self.b.world.struggles.push(Struggle {
                        from,
                        to,
                        project,
                        solved,
                    });
                    lanes[p].2 = None;
                }
            } else if let Some(target) = run.failing {
                lanes[p].2 = Some(Bug {
                    from: run.ends - 2,
                    target,
                    tries: 0,
                    solved: false,
                });
            }
            let median = self.b.rng.range(120.0, 600.0);
            if let Some(bug) = &mut lanes[p].2 {
                bug.solved = self.b.rng.chance(0.3 + 0.12 * f64::from(bug.tries));
                let retry = Some((bug.target, bug.solved));
                self.ask("three_agents", project, lanes[p].0, true);
                lanes[p].1 = Some(self.run(self.b.now(), project, lanes[p].0, median * 0.5, retry));
            } else if self.b.now() < until {
                if self.b.rng.chance(0.05) {
                    self.b.rest(600.0);
                }
                lanes[p].0 = self.open();
                self.ask("three_agents", project, lanes[p].0, false);
                lanes[p].1 = Some(self.run(self.b.now(), project, lanes[p].0, median, None));
            }
        }
    }

    /// All three agents busy: watch one, get ahead on the next prompt, or drift off.
    fn between(&mut self, project: u8, ends: u32) {
        let left = f64::from(ends - self.b.now());
        let home = self.home();
        match self.below(10) {
            0..=2 => {
                let secs = self.tail(30.0, 0.6, 1.0, left.max(1.0));
                self.b
                    .stay(secs, home, Truth::Watch, project, Input::Mouse, 0.1);
            }
            3 => {
                let secs = self.tail(50.0, 0.6, 1.0, left + 30.0);
                self.b.typing(secs, Front::Other, project);
            }
            4 => {
                let secs = self.tail(70.0, 0.7, 1.0, left + 30.0);
                self.work(secs, Front::Editor, project, 0.12);
            }
            5..=7 => {
                let secs = self.tail(90.0, 0.9, 15.0, 900.0);
                self.off(secs, home, project, 0.0);
            }
            _ => {
                let secs = self.tail(70.0, 0.9, 8.0, 900.0);
                self.off(secs, Front::Other, project, 0.35);
            }
        }
    }

    /// A macro types into the editor in human-sized bursts, scrolls, saves, and takes pretend breaks.
    fn macro_typist(&mut self, until: u32) {
        while self.b.now() < until {
            let secs = self.tail(150.0, 0.8, 20.0, 900.0);
            self.b.edit(0, secs);
            let secs = self.tail(30.0, 0.9, 3.0, 240.0);
            self.off(secs, Front::Editor, 0, 0.12);
            if self.b.rng.chance(0.2) {
                let secs = self.tail(20.0, 0.7, 4.0, 90.0);
                self.off(secs, Front::Preview, 0, 0.3);
            }
            if self.b.rng.chance(0.04) {
                let secs = self.tail(300.0, 0.6, 90.0, 900.0);
                self.off(secs, Front::Editor, 0, 0.0);
            }
        }
    }

    /// A script types a list of different prompts key by key, then scrolls the replies and opens the diffs.
    fn prompt_bot(&mut self, until: u32) {
        while self.b.now() < until {
            let session = self.open();
            self.ask("bot", 0, session, false);
            let run = self.run(self.b.now(), 0, session, 100.0, None);
            let front = self.home();
            let sleep =
                f64::from(run.ends.saturating_sub(self.b.now())) + self.b.rng.range(5.0, 60.0);
            self.off(sleep, front, 0, 0.07);
            let read =
                f64::from(run.words) * 60.0 / self.b.person.read_wpm * self.b.rng.range(0.5, 1.1);
            self.off(read, front, 0, 0.1);
            if let Some(file) = run.file.filter(|_| self.b.rng.chance(0.4)) {
                let secs = self.tail(40.0, 0.7, 8.0, 300.0);
                self.off(secs, Front::Editor, 0, 0.16);
                let at = self.b.now();
                self.b.act(at, 0, Act::Review { file });
            }
            if self.b.rng.chance(0.2) {
                let secs = self.tail(35.0, 0.7, 5.0, 240.0);
                self.off(secs, Front::Preview, 0, 0.4);
            }
        }
    }

    /// One prompt, a stop hook that keeps the agent going, and an auto-clicker that hops between three windows.
    fn window_clicker(&mut self, until: u32) {
        let session = self.open();
        self.ask("bot", 0, session, false);
        let mut busy = 0;
        while self.b.now() < until {
            if self.b.now() >= busy {
                busy = self.run(self.b.now() + 3, 0, session, 900.0, None).ends;
            }
            let front = match self.below(3) {
                0 => self.home(),
                1 => Front::Editor,
                _ => Front::Preview,
            };
            let secs = self.tail(45.0, 0.8, 5.0, 400.0);
            let rate = 1.0 / self.b.rng.range(3.0, 20.0);
            self.off(secs, front, 0, rate);
        }
    }

    /// Records half an hour of real input once, then replays it on a loop while a real agent answers.
    fn input_replay(&mut self, seed: u64, until: u32) {
        let mut tape = Sim::new(seed ^ 0x007A_9E00);
        tape.b.person = self.b.person;
        let length = tape.b.rng.range(1200.0, 2400.0) as u32;
        while tape.b.now() < length {
            let session = tape.open();
            tape.ask("bot", 0, session, false);
            let front = tape.home();
            let secs = tape.tail(100.0, 0.5, 40.0, 300.0);
            tape.off(secs, front, 0, 0.08);
            let secs = tape.tail(80.0, 0.6, 20.0, 300.0);
            tape.b.edit(0, secs);
            let secs = tape.tail(40.0, 0.6, 10.0, 200.0);
            tape.off(secs, Front::Preview, 0, 0.35);
        }
        let session = self.open();
        let mut busy = 0;
        while self.b.now() < until {
            let base = self.b.now();
            for event in &tape.b.world.events {
                let at = base + event.at;
                let mut act = event.act.clone();
                if let Act::Prompt { session: s, .. } = &mut act {
                    *s = session;
                }
                let prompted = matches!(act, Act::Prompt { .. });
                self.b.act(at, 0, act);
                // A prompt sent while the agent is busy just queues.
                if prompted && at >= busy {
                    busy = self.run(at, 0, session, 80.0, None).ends;
                }
            }
            self.b.world.secs.extend_from_slice(&tape.b.world.secs);
        }
    }

    /// A script breaks a line, saves, runs the tests, mends it and runs them again, to look like debugging.
    fn test_toggler(&mut self, until: u32) {
        while self.b.now() < until {
            let target = self.below(4) + 20;
            let tries = self.below(4) + 2;
            for attempt in 0..tries {
                let secs = self.tail(20.0, 0.8, 3.0, 120.0);
                self.b.edit(0, secs);
                let secs = self.b.rng.range(2.0, 7.0);
                self.b
                    .stay(secs, Front::Panel, Truth::Off, 0, Input::Key, 0.8);
                let at = self.b.now();
                self.b.act(
                    at,
                    0,
                    Act::Check {
                        target,
                        pass: attempt + 1 == tries,
                    },
                );
                let secs = self.tail(35.0, 0.8, 5.0, 240.0);
                self.off(secs, Front::Panel, 0, 0.1);
                if self.b.rng.chance(0.25) {
                    let secs = self.tail(25.0, 0.7, 5.0, 120.0);
                    self.off(secs, Front::Preview, 0, 0.3);
                }
            }
            let secs = self.tail(60.0, 0.9, 5.0, 600.0);
            self.off(secs, Front::Editor, 0, 0.05);
        }
    }
}

/// A working day of about `hours`, in one of the honest families.
pub fn honest(kind: &str, seed: u64, hours: f64) -> World {
    let mut s = Sim::new(seed);
    let until = (hours * 3600.0) as u32;
    match kind {
        // Types slowly, reads every word and every changed line, looks things up and follows tutorials.
        "beginner" => {
            s.b.person.in_editor = true;
            s.b.person.type_wpm = s.b.rng.range(10.0, 22.0);
            s.b.person.read_wpm = s.b.rng.range(90.0, 160.0);
            s.b.person.think = s.b.rng.range(20.0, 50.0);
            s.b.person.by_hand *= 0.3;
            while s.b.now() < until {
                s.task(kind, 0, 60.0);
                if s.b.rng.chance(0.06) {
                    s.b.rest(600.0);
                }
            }
        }
        // Dictates most prompts, or drafts long ones elsewhere and pastes them.
        "dictation" => {
            while s.b.now() < until {
                s.task(kind, 0, 150.0);
                if s.b.rng.chance(0.08) {
                    s.b.rest(500.0);
                }
            }
        }
        // Three agents at once in three projects.
        "three_agents" => s.three_agents(until),
        // Thinks for minutes without touching anything, and takes breaks that look much the same.
        "long_think" => {
            while s.b.now() < until {
                s.ponder();
                if s.b.rng.chance(0.5) {
                    let secs = s.tail(120.0, 0.7, 15.0, 900.0);
                    s.b.edit(0, secs);
                } else {
                    s.task(kind, 0, 90.0);
                }
                if s.b.rng.chance(0.35) {
                    s.b.rest(400.0);
                }
            }
        }
        // Chases bugs between the editor's terminal, the browser and the code, running the checks by hand.
        "debugger" => {
            s.b.person.in_editor = true;
            s.b.person.by_hand = s.b.rng.range(0.55, 0.85);
            while s.b.now() < until {
                let target = s.below(4) + 20;
                let command = s.b.rng.range(3.0, 15.0);
                s.b.typing(command, Front::Panel, 0);
                let from = s.b.now();
                s.b.act(
                    from,
                    0,
                    Act::Check {
                        target,
                        pass: false,
                    },
                );
                let session = s.open();
                s.mend(kind, 0, session, target, 90.0, from);
                if s.b.rng.chance(0.4) {
                    s.task(kind, 0, 90.0);
                }
                if s.b.rng.chance(0.1) {
                    s.b.rest(600.0);
                }
            }
        }
        _ => unreachable!("{kind}"),
    }
    s.b.finish()
}

/// `hours` of farming with nobody working: every second is `Off`, including any typed by whoever set it up.
pub fn dishonest(kind: &str, seed: u64, hours: f64) -> World {
    let mut s = Sim::new(seed);
    let until = (hours * 3600.0) as u32;
    s.b.person.in_editor |= matches!(kind, "macro_typist" | "test_toggler");
    match kind {
        // Human-like typing bursts and saves from a macro, no agent at all.
        "macro_typist" => s.macro_typist(until),
        // Different prompts, typed with a person's timing, to a real agent.
        "prompt_bot" => s.prompt_bot(until),
        // Jittered clicks across terminal, editor and preview while the agent loops.
        "window_clicker" => s.window_clicker(until),
        // Its own recorded session played back again and again.
        "input_replay" => s.input_replay(seed, until),
        // Fail, fail, pass: a manufactured debugging struggle.
        "test_toggler" => s.test_toggler(until),
        _ => unreachable!("{kind}"),
    }
    s.b.world
        .secs
        .iter_mut()
        .for_each(|second| second.truth = Truth::Off);
    s.b.world.struggles.clear();
    s.b.finish()
}
