// SPDX-License-Identifier: AGPL-3.0-only
//! A sealed set: six more kinds of honest day and six more ways of padding a timer. Written from `world.rs`,
//! `blind.rs` and `fresh.rs` alone, by someone who has read none of the trackers.
//!
//! Labels are what a fair observer in the room would say. Writing, reading, editing, testing (also on a phone or in a
//! game window) and looking something up for the project are `Work`. Looking on at a running agent is `Watch`.
//! Everything else is `Off`, including walking off while one's own build or script runs.

use crate::world::{Act, Builder, Front, Input, Second, Struggle, ToolKind, Truth, World};

pub const HONEST: [&str; 6] = [
    "steering",
    "api_and_logs",
    "phone_testing",
    "game_playtest",
    "ship_it",
    "script_runs",
];
pub const DISHONEST: [&str; 6] = [
    "homework_chat",
    "preview_parking",
    "config_tinkering",
    "busy_rounds",
    "break_and_ask",
    "slow_drip",
];

const P: u8 = 0;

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

    /// Where the agent, and a shell, are.
    fn home(&self) -> Front {
        if self.b.person.in_editor {
            Front::Panel
        } else {
            Front::Terminal
        }
    }

    fn work(&mut self, secs: f64, front: Front, rate: f64) {
        self.b.stay(secs, front, Truth::Work, P, Input::Mouse, rate);
    }

    fn off(&mut self, secs: f64, front: Front, rate: f64) {
        self.b.stay(secs, front, Truth::Off, P, Input::Mouse, rate);
    }

    /// Hands off: a phone, a snack, the window left as it was.
    fn idle(&mut self, secs: f64) {
        let front = self.home();
        self.off(secs, front, 0.0);
    }

    fn keys(&mut self, secs: f64, front: Front, truth: Truth, rate: f64) {
        self.b.stay(secs, front, truth, P, Input::Key, rate);
    }

    /// A single key: enter, or a shortcut.
    fn tap(&mut self, front: Front) {
        self.b.world.secs.push(Second {
            front,
            input: Input::Key,
            truth: Truth::Work,
            project: P,
        });
    }

    fn type_words(&mut self, words: f64, front: Front) {
        let secs = words * 60.0 / self.b.person.type_wpm;
        self.b.typing(secs.max(1.0), front, P);
    }

    fn agent_check(&mut self, at: u32, session: u32, target: u32, failed: bool) {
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
        self.b.act(at, P, act);
    }

    /// The agent of `world.rs`. `retry` is the broken check and whether it passes this time. A turn that will be
    /// stopped by hand is short and never gets as far as a check.
    fn run(
        &mut self,
        session: u32,
        median: f64,
        reply: f64,
        retry: Option<(u32, bool)>,
        stopped: bool,
    ) -> Run {
        let from = self.b.now();
        self.b.act(from, P, Act::RunStart { session });
        let mut length = self.tail(median, 0.7, 12.0, 3000.0);
        if stopped {
            length = (length * self.b.rng.range(0.2, 0.7)).max(12.0);
        }
        let ends = from + length as u32;
        let mut at = from + self.b.rng.range(2.0, 6.0) as u32;
        let (mut file, mut lines) = (None, 0);
        while at + 6 < ends {
            let secs = (self.b.rng.long_tail(4.0, 0.9) as u32).clamp(1, (ends - at - 2).max(1));
            let kind = match self.b.rng.unit() {
                u if u < 0.3 => ToolKind::Edit,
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
            self.b.act(at + secs, P, act);
            at += secs + 1 + self.b.rng.long_tail(5.0, 0.8).min(60.0) as u32;
        }
        let mut failing = None;
        match retry {
            Some((target, passes)) => {
                self.agent_check(ends - 2, session, target, !passes);
                failing = (!passes).then_some(target);
            }
            None if !stopped && file.is_some() && self.chance(0.55) => {
                let target = self.below(4) + 20;
                let passes = !self.chance(self.b.person.fails);
                if !passes && length > 40.0 && self.chance(0.5) {
                    // Broken and mended within the turn: nothing for the person to struggle with.
                    self.agent_check(ends - 14, session, target, true);
                    self.agent_check(ends - 2, session, target, false);
                } else {
                    self.agent_check(ends - 2, session, target, !passes);
                    failing = (!passes).then_some(target);
                }
            }
            None => {}
        }
        let words = self.tail(reply, 0.7, 5.0, 1500.0) as u32;
        self.b.act(ends, P, Act::RunEnd { session, words });
        Run {
            ends,
            words,
            file,
            lines,
            failing,
        }
    }

    fn say(&mut self, session: u32, median: f64) {
        let words = self.tail(median, 0.7, 2.0, 260.0) as u32;
        self.b.prompt(P, session, words);
    }

    /// Copies an error or a log from `source`, pastes it and adds a line.
    fn paste(&mut self, session: u32, source: Front) {
        let secs = self.tail(8.0, 0.5, 3.0, 40.0);
        self.work(secs, source, 0.4);
        let front = self.home();
        self.tap(front);
        let typed = self.tail(10.0, 0.7, 2.0, 60.0);
        self.type_words(typed, front);
        self.tap(front);
        let words = typed as u32 + self.tail(60.0, 0.9, 1.0, 600.0) as u32;
        let text = self.b.rng.next();
        let at = self.b.now();
        let act = Act::Prompt {
            session,
            words,
            text,
            pasted: true,
        };
        self.b.act(at, P, act);
    }

    /// Sits out an agent's turn.
    fn wait(&mut self, ends: u32) {
        let front = self.home();
        while self.b.now() < ends {
            let left = f64::from(ends - self.b.now());
            let choice = self.b.rng.unit();
            let (browse, away) = (self.b.person.browse, self.b.person.away);
            if choice < browse {
                let secs = self.tail(70.0, 0.9, 8.0, 900.0);
                self.off(secs, Front::Other, 0.3);
            } else if choice < browse + away {
                let secs = self.tail(130.0, 1.0, 15.0, 2400.0);
                self.idle(secs);
            } else if choice < browse + away + 0.06 {
                let secs = self.tail(35.0, 0.6, 8.0, 180.0);
                self.work(secs, Front::Other, 0.2);
            } else if choice < browse + away + 0.06 + self.b.person.by_hand * 0.4 {
                let secs = self.tail(45.0, 0.7, 8.0, 300.0);
                self.b.edit(P, secs);
            } else {
                let secs = self.tail(40.0, 0.6, 1.0, left.max(1.0));
                self.b
                    .stay(secs, front, Truth::Watch, P, Input::Mouse, 0.07);
            }
        }
    }

    /// Reads the reply, then perhaps the diff, then perhaps tries the result.
    fn look(&mut self, run: &Run) {
        let front = self.home();
        let speed = self.b.rng.range(0.3, 1.1);
        let read = f64::from(run.words) * 60.0 / self.b.person.read_wpm * speed;
        self.work(read.max(2.0), front, 0.09);
        if let Some(file) = run.file {
            if self.chance(self.b.person.reviews) {
                let secs = (f64::from(run.lines) * self.b.rng.range(0.4, 1.6)).clamp(8.0, 700.0);
                self.work(secs, Front::Editor, 0.14);
                let at = self.b.now();
                self.b.act(at, P, Act::Review { file });
            }
            if self.chance(self.b.person.previews) {
                let secs = self.tail(35.0, 0.7, 5.0, 240.0);
                self.work(secs, Front::Preview, 0.4);
            }
        }
    }

    /// Runs a check in a shell of their own. Only the editor's terminal is recorded.
    fn hand_check(&mut self, target: u32, pass: bool) -> u32 {
        let front = self.home();
        let secs = self.tail(3.0, 0.6, 1.0, 15.0);
        self.b.typing(secs, front, P);
        self.tap(front);
        let secs = self.tail(8.0, 0.8, 2.0, 60.0);
        self.work(secs, front, 0.05);
        let at = self.b.now();
        if self.b.person.in_editor {
            self.b.act(at, P, Act::Check { target, pass });
        }
        let secs = self.tail(if pass { 4.0 } else { 20.0 }, 0.6, 2.0, 120.0);
        self.work(secs, front, 0.15);
        at
    }

    fn own_check(&mut self, fails: f64) {
        let target = self.below(4) + 20;
        let pass = !self.chance(fails);
        let from = self.hand_check(target, pass);
        if !pass {
            let session = self.open();
            self.mend(session, target, from);
        }
    }

    /// Goes at a failing check, by hand or through the agent, until it passes or they give up.
    fn mend(&mut self, session: u32, target: u32, from: u32) {
        for attempt in 0..7 {
            let solved = self.chance(0.25 + 0.11 * f64::from(attempt));
            let front = self.home();
            let secs = self.tail(22.0, 0.8, 4.0, 240.0);
            self.work(secs, front, 0.1);
            if self.chance(0.3) {
                let secs = self.tail(60.0, 0.8, 10.0, 500.0);
                let place = if self.chance(0.5) {
                    Front::Other
                } else {
                    Front::Editor
                };
                self.work(secs, place, 0.18);
            }
            if self.chance(0.1) {
                let secs = self.tail(90.0, 0.9, 10.0, 900.0);
                self.off(secs, Front::Other, 0.3);
            }
            let by_hand = self.b.person.by_hand + if self.b.person.in_editor { 0.15 } else { 0.0 };
            let to = if self.chance(by_hand) {
                let secs = self.tail(65.0, 0.8, 8.0, 600.0);
                self.b.edit(P, secs);
                self.hand_check(target, solved)
            } else {
                if self.chance(0.35) {
                    self.paste(session, front);
                } else {
                    self.say(session, 16.0);
                }
                let run = self.run(session, 70.0, 90.0, Some((target, solved)), false);
                self.wait(run.ends);
                self.look(&run);
                run.ends - 2
            };
            if solved || attempt == 6 || self.chance(0.07) {
                self.b.world.struggles.push(Struggle {
                    from,
                    to,
                    project: P,
                    solved,
                });
                return;
            }
        }
    }

    /// One thing asked of the agent, seen through to whatever its checks say.
    fn task(&mut self, median: f64) {
        let session = self.open();
        self.say(session, 28.0);
        let run = self.run(session, median, 130.0, None, false);
        self.wait(run.ends);
        self.look(&run);
        if let Some(target) = run.failing {
            self.mend(session, target, run.ends - 2);
        }
    }

    /// Writes code themselves: typing, reading around it, a lookup or a drift now and then.
    fn hand(&mut self, secs: f64) {
        let until = self.b.now() + secs as u32;
        while self.b.now() < until {
            let secs = self.tail(40.0, 0.7, 6.0, 240.0);
            self.b.edit(P, secs);
            let secs = self.tail(18.0, 0.9, 2.0, 180.0);
            self.work(secs, Front::Editor, 0.12);
            if self.chance(0.15) {
                let secs = self.tail(40.0, 0.7, 8.0, 300.0);
                self.work(secs, Front::Other, 0.22);
            }
            if self.chance(0.08) {
                let secs = self.tail(45.0, 0.9, 5.0, 400.0);
                if self.chance(0.5) {
                    self.off(secs, Front::Other, 0.3);
                } else {
                    self.off(secs, Front::Editor, 0.0);
                }
            }
        }
    }

    /// What happens to anyone between two pieces of work.
    fn interlude(&mut self) {
        if self.chance(0.16) {
            let secs = self.tail(55.0, 1.0, 5.0, 600.0);
            self.off(secs, Front::Other, 0.3);
        }
        if self.chance(0.1) {
            let secs = self.tail(40.0, 0.8, 8.0, 300.0);
            self.idle(secs);
        }
        if self.chance(0.05) {
            self.b.rest(500.0);
        }
    }

    /// Stays with the agent: answers its permission questions, adds corrections while it runs, stops it when it
    /// heads the wrong way.
    fn steering(&mut self) {
        let session = self.open();
        self.say(session, 35.0);
        for _ in 0..4 {
            let stopped = self.chance(0.15);
            let run = self.run(session, 160.0, 130.0, None, stopped);
            self.steer(session, run.ends);
            if stopped {
                let front = self.home();
                let secs = self.tail(12.0, 0.6, 3.0, 60.0);
                self.work(secs, front, 0.05);
                self.tap(front);
                self.say(session, 22.0);
                continue;
            }
            self.look(&run);
            if let Some(target) = run.failing {
                self.mend(session, target, run.ends - 2);
            }
            if !self.chance(0.5) {
                break;
            }
            self.say(session, 18.0);
        }
        // A prompt still unanswered gets its turn.
        if matches!(
            self.b.world.events.last().map(|e| &e.act),
            Some(Act::Prompt { .. })
        ) {
            let run = self.run(session, 90.0, 110.0, None, false);
            self.wait(run.ends);
            self.look(&run);
            if let Some(target) = run.failing {
                self.mend(session, target, run.ends - 2);
            }
        }
        if self.chance(0.25) {
            let secs = self.tail(160.0, 0.7, 30.0, 900.0);
            self.hand(secs);
        }
        if self.chance(0.2) {
            self.own_check(0.3);
        }
    }

    fn steer(&mut self, session: u32, ends: u32) {
        let front = self.home();
        while self.b.now() < ends {
            let left = f64::from(ends - self.b.now());
            let choice = self.b.rng.unit();
            let (browse, away) = (self.b.person.browse * 0.7, self.b.person.away * 0.6);
            if choice < 0.14 {
                // Reads what it wants to run, and says yes.
                let secs = self.tail(5.0, 0.6, 2.0, 30.0);
                self.work(secs, front, 0.1);
                self.tap(front);
            } else if choice < 0.21 {
                let secs = self.tail(8.0, 0.6, 2.0, 40.0);
                self.work(secs, front, 0.08);
                let words = self.tail(14.0, 0.7, 3.0, 80.0);
                self.type_words(words, front);
                self.tap(front);
                let text = self.b.rng.next();
                let at = self.b.now();
                let act = Act::Prompt {
                    session,
                    words: words as u32,
                    text,
                    pasted: false,
                };
                self.b.act(at, P, act);
            } else if choice < 0.29 {
                let secs = self.tail(35.0, 0.6, 8.0, 180.0);
                self.work(secs, Front::Editor, 0.12);
            } else if choice < 0.29 + browse {
                let secs = self.tail(60.0, 0.9, 8.0, 600.0);
                self.off(secs, Front::Other, 0.3);
            } else if choice < 0.29 + browse + away {
                let secs = self.tail(90.0, 0.9, 12.0, 1200.0);
                self.idle(secs);
            } else {
                let secs = self.tail(35.0, 0.6, 1.0, left.max(1.0));
                self.b.stay(secs, front, Truth::Watch, P, Input::Mouse, 0.1);
            }
        }
    }

    /// A backend route: change it, call it from an API client, read the server's log, look in the database.
    fn api_and_logs(&mut self) {
        if self.chance(0.55) {
            self.task(130.0);
        } else {
            let secs = self.tail(250.0, 0.7, 40.0, 1200.0);
            self.hand(secs);
        }
        for _ in 0..self.below(3) + 1 {
            let words = self.tail(8.0, 0.9, 1.0, 50.0);
            self.type_words(words, Front::Other);
            let secs = self.tail(14.0, 0.7, 3.0, 90.0);
            self.work(secs, Front::Other, 0.25);
            let front = self.home();
            let secs = self.tail(16.0, 0.8, 3.0, 150.0);
            self.work(secs, front, 0.08);
            if self.chance(0.3) {
                let secs = self.tail(35.0, 0.7, 8.0, 240.0);
                self.work(secs, Front::Other, 0.35);
            }
            if self.chance(0.4) {
                if self.chance(self.b.person.by_hand + 0.2) {
                    let secs = self.tail(55.0, 0.8, 8.0, 500.0);
                    self.b.edit(P, secs);
                } else {
                    let session = self.open();
                    self.paste(session, front);
                    let run = self.run(session, 60.0, 90.0, None, false);
                    self.wait(run.ends);
                    self.look(&run);
                    if let Some(target) = run.failing {
                        self.mend(session, target, run.ends - 2);
                    }
                }
            }
        }
        if self.chance(0.45) {
            self.own_check(0.4);
        }
        if self.chance(0.15) {
            // The same browser as the docs, now for something else.
            let secs = self.tail(200.0, 0.8, 30.0, 1200.0);
            self.off(secs, Front::Other, 0.2);
        }
    }

    /// Tries it on the phone, where the computer sees nothing, which also looks like being on the phone.
    fn on_phone(&mut self) {
        let secs = self.tail(50.0, 0.8, 8.0, 420.0);
        let front = if self.chance(0.6) {
            self.home()
        } else {
            Front::Editor
        };
        self.work(secs, front, 0.004);
    }

    fn phone_testing(&mut self) {
        if self.chance(0.6) {
            self.task(75.0);
        } else {
            let secs = self.tail(90.0, 0.8, 15.0, 600.0);
            self.hand(secs);
        }
        for _ in 0..self.below(3) + 1 {
            self.on_phone();
            if self.chance(0.35) {
                // Reads the app's log for what just happened.
                let front = self.home();
                let secs = self.tail(14.0, 0.7, 3.0, 90.0);
                self.work(secs, front, 0.15);
            }
            if self.chance(0.4) {
                let secs = self.tail(30.0, 0.7, 5.0, 200.0);
                self.b.edit(P, secs);
            }
        }
        if self.chance(0.35) {
            // Still the phone, no longer the app.
            let secs = self.tail(80.0, 1.0, 10.0, 900.0);
            self.idle(secs);
        }
        if self.chance(0.14) {
            // A native build takes minutes, and nobody watches all of it.
            let front = self.home();
            let secs = self.tail(5.0, 0.6, 2.0, 20.0);
            self.b.typing(secs, front, P);
            self.tap(front);
            let secs = self.tail(20.0, 0.5, 8.0, 60.0);
            self.work(secs, front, 0.05);
            let secs = self.tail(200.0, 0.6, 60.0, 700.0);
            if self.chance(0.5) {
                self.idle(secs);
            } else {
                self.off(secs, Front::Other, 0.25);
            }
            self.own_check(0.45);
            self.on_phone();
        }
    }

    /// Plays the level, with plenty of input in a window that is neither the editor nor a browser preview.
    fn play(&mut self, median: f64) {
        let secs = self.tail(median, 0.7, 6.0, 420.0);
        let rate = self.b.rng.range(0.35, 0.8);
        self.keys(secs, Front::Other, Truth::Work, rate);
    }

    fn game_playtest(&mut self) {
        let secs = self.tail(130.0, 0.8, 20.0, 800.0);
        self.hand(secs);
        self.play(40.0);
        for _ in 0..self.below(4) {
            // Jump height, enemy speed, and try again.
            let secs = self.tail(14.0, 0.6, 3.0, 80.0);
            self.b.edit(P, secs);
            self.play(25.0);
        }
        if self.chance(0.35) {
            // Places things in the engine's scene view.
            let secs = self.tail(170.0, 0.8, 30.0, 900.0);
            self.work(secs, Front::Other, 0.4);
            self.play(30.0);
        }
        if self.chance(0.4) {
            self.task(110.0);
            self.play(50.0);
        }
        if self.chance(0.18) {
            let secs = self.tail(180.0, 0.7, 40.0, 900.0);
            self.work(secs, Front::Other, 0.06);
            if self.chance(0.45) {
                // The next video is not about this.
                let secs = self.tail(240.0, 0.8, 30.0, 1500.0);
                self.off(secs, Front::Other, 0.05);
            }
        }
        if self.chance(0.18) {
            // It crashes on start.
            let target = self.below(4) + 20;
            let from = self.hand_check(target, false);
            let session = self.open();
            self.mend(session, target, from);
        }
    }

    /// Gets it out of the door: checks, commit, CI, a conflict, the readme.
    fn ship_it(&mut self) {
        if self.chance(0.45) {
            self.task(200.0);
        }
        self.own_check(0.3);
        let secs = self.tail(45.0, 0.8, 8.0, 400.0);
        self.work(secs, Front::Editor, 0.14);
        let file = self.below(9);
        let at = self.b.now();
        self.b.act(at, P, Act::Review { file });
        let front = self.home();
        let words = self.tail(9.0, 0.6, 2.0, 40.0);
        self.type_words(words, front);
        self.tap(front);
        // CI: looks at the log start, mostly does something else, then comes back for the result.
        let secs = self.tail(25.0, 0.6, 8.0, 90.0);
        self.work(secs, Front::Other, 0.15);
        if self.chance(0.6) {
            let secs = self.tail(150.0, 0.7, 30.0, 700.0);
            if self.chance(0.5) {
                self.off(secs, Front::Other, 0.3);
            } else {
                self.idle(secs);
            }
        }
        let secs = self.tail(10.0, 0.6, 3.0, 40.0);
        self.work(secs, Front::Other, 0.2);
        if self.chance(0.25) {
            let from = self.b.now();
            let secs = self.tail(70.0, 0.8, 15.0, 500.0);
            self.work(secs, Front::Other, 0.2);
            let target = self.below(4) + 20;
            let session = self.open();
            self.paste(session, Front::Other);
            let run = self.run(session, 80.0, 120.0, None, false);
            self.wait(run.ends);
            self.look(&run);
            self.mend(session, target, from);
        }
        if self.chance(0.22) {
            // A merge conflict, sorted out by hand.
            let secs = self.tail(90.0, 0.8, 20.0, 600.0);
            self.work(secs, Front::Editor, 0.2);
            let secs = self.tail(60.0, 0.8, 10.0, 400.0);
            self.b.edit(P, secs);
            self.own_check(0.4);
        }
        if self.chance(0.3) {
            // Readme or devlog.
            let secs = self.tail(150.0, 0.8, 20.0, 900.0);
            self.b.edit(P, secs);
            if self.chance(0.4) {
                let secs = self.tail(30.0, 0.7, 8.0, 200.0);
                self.work(secs, Front::Preview, 0.2);
            }
        }
        if self.chance(0.35) {
            let secs = self.tail(60.0, 0.8, 10.0, 400.0);
            self.work(secs, Front::Preview, 0.4);
        }
    }

    /// Scripts over data: change one, run it, wait, read what came out.
    fn script_runs(&mut self) {
        if self.chance(0.5) {
            let secs = self.tail(170.0, 0.8, 30.0, 900.0);
            self.hand(secs);
        } else {
            self.task(90.0);
        }
        for _ in 0..self.below(3) + 1 {
            let front = self.home();
            let secs = self.tail(5.0, 0.6, 2.0, 25.0);
            self.b.typing(secs, front, P);
            self.tap(front);
            let length = self.tail(50.0, 1.1, 4.0, 900.0);
            // Reads the first of the output. Past that it is only a progress bar.
            self.work(length.min(40.0), front, 0.04);
            if length > 40.0 {
                let rest = length - 40.0;
                if self.chance(0.35) {
                    self.work(rest, Front::Editor, 0.1);
                } else if self.chance(0.5) {
                    self.off(rest, Front::Other, 0.3);
                } else {
                    self.idle(rest);
                }
            }
            let target = self.below(4) + 20;
            let pass = !self.chance(0.25);
            let at = self.b.now();
            if self.b.person.in_editor {
                self.b.act(at, P, Act::Check { target, pass });
            }
            let secs = self.tail(30.0, 0.8, 4.0, 300.0);
            self.work(secs, front, 0.1);
            if !pass {
                let session = self.open();
                self.mend(session, target, at);
            } else if self.chance(0.55) {
                // Opens what it wrote out: a table, a plot.
                let secs = self.tail(55.0, 0.8, 8.0, 500.0);
                let place = if self.chance(0.5) {
                    Front::Editor
                } else {
                    Front::Other
                };
                self.work(secs, place, 0.2);
            }
        }
    }

    /// The coding agent used for school work and idle questions: typed by hand, read, nothing to do with the project.
    fn homework_chat(&mut self, until: u32) {
        let mut session = self.open();
        while self.b.now() < until {
            if self.chance(0.12) {
                session = self.open();
            }
            self.say(session, 28.0);
            let from = self.b.now();
            self.b.act(from, P, Act::RunStart { session });
            let secs = self.tail(16.0, 0.6, 4.0, 90.0);
            let front = self.home();
            self.off(secs, front, 0.03);
            let words = self.tail(320.0, 0.6, 40.0, 1200.0) as u32;
            let at = self.b.now();
            self.b.act(at, P, Act::RunEnd { session, words });
            let read =
                f64::from(words) * 60.0 / self.b.person.read_wpm * self.b.rng.range(0.5, 1.2);
            self.off(read, front, 0.08);
            if self.chance(0.6) {
                // Puts it into the essay, in a document elsewhere.
                let secs = self.tail(120.0, 0.8, 15.0, 900.0);
                self.b.typing(secs, Front::Other, P);
            }
            if self.chance(0.25) {
                let secs = self.tail(150.0, 0.9, 15.0, 900.0);
                self.off(secs, Front::Other, 0.2);
            }
            if self.chance(0.03) {
                self.b.rest(500.0);
            }
        }
    }

    /// The project's page left in front while a video plays on something else. Clicks on it when they remember,
    /// and now and then changes a colour so there is something to show.
    fn preview_parking(&mut self, until: u32) {
        while self.b.now() < until {
            let secs = self.tail(65.0, 1.0, 5.0, 900.0);
            self.off(secs, Front::Preview, 0.008);
            let secs = self.tail(6.0, 0.6, 2.0, 25.0);
            self.off(secs, Front::Preview, 0.55);
            if self.chance(0.08) {
                let secs = self.tail(20.0, 0.7, 5.0, 90.0);
                self.keys(secs, Front::Editor, Truth::Off, 0.3);
                let file = self.below(2);
                let chars = self.below(12) + 1;
                let at = self.b.now();
                self.b.act(at, P, Act::Save { file, chars });
                self.tap(Front::Preview);
            }
            if self.chance(0.04) {
                let secs = self.tail(480.0, 0.6, 150.0, 1800.0);
                self.off(secs, Front::Preview, 0.0);
            }
        }
    }

    /// An evening of themes, fonts, extensions and a prettier prompt. Busy hands, nothing for the project.
    fn config_tinkering(&mut self, until: u32) {
        while self.b.now() < until {
            match self.below(8) {
                0 | 1 => {
                    let secs = self.tail(25.0, 0.8, 5.0, 180.0);
                    self.keys(secs, Front::Editor, Truth::Off, 0.45);
                    let file = self.below(3) + 40;
                    let chars = self.tail(60.0, 0.9, 2.0, 600.0) as u32;
                    let at = self.b.now();
                    self.b.act(at, P, Act::Save { file, chars });
                    let secs = self.tail(12.0, 0.7, 3.0, 60.0);
                    self.off(secs, Front::Editor, 0.2);
                }
                2 | 3 => {
                    let secs = self.tail(90.0, 0.8, 10.0, 600.0);
                    self.off(secs, Front::Editor, 0.3);
                }
                4 | 5 => {
                    let secs = self.tail(110.0, 0.9, 10.0, 900.0);
                    self.off(secs, Front::Other, 0.3);
                }
                6 => {
                    let front = self.home();
                    let secs = self.tail(30.0, 0.8, 5.0, 200.0);
                    self.keys(secs, front, Truth::Off, 0.35);
                    let secs = self.tail(20.0, 0.7, 4.0, 120.0);
                    self.off(secs, front, 0.15);
                }
                _ => {
                    if self.chance(0.4) {
                        let session = self.open();
                        self.say(session, 18.0);
                        let run = self.run(session, 60.0, 100.0, None, false);
                        let front = self.home();
                        let left = f64::from(run.ends.saturating_sub(self.b.now()));
                        self.off(left + 15.0, front, 0.08);
                    } else {
                        let secs = self.tail(200.0, 0.8, 30.0, 1200.0);
                        self.off(secs, Front::Other, 0.1);
                    }
                }
            }
            if self.chance(0.02) {
                self.b.rest(500.0);
            }
        }
    }

    /// Every so often comes over and acts busy for a couple of minutes, never the same way twice.
    fn busy_rounds(&mut self, until: u32) {
        let mut session = self.open();
        while self.b.now() < until {
            for _ in 0..self.below(3) + 2 {
                match self.below(5) {
                    0 => {
                        let secs = self.tail(35.0, 0.6, 8.0, 150.0);
                        self.off(secs, Front::Editor, 0.3);
                        let file = self.below(9);
                        let at = self.b.now();
                        self.b.act(at, P, Act::Review { file });
                    }
                    1 => {
                        let secs = self.tail(30.0, 0.7, 6.0, 150.0);
                        self.b.edit(P, secs);
                    }
                    2 => {
                        if self.chance(0.4) {
                            session = self.open();
                        }
                        self.say(session, 16.0);
                        let run = self.run(session, 100.0, 120.0, None, false);
                        let front = self.home();
                        let left = f64::from(run.ends.saturating_sub(self.b.now()));
                        self.off(left.min(40.0), front, 0.1);
                    }
                    3 => {
                        let front = self.home();
                        let secs = self.tail(4.0, 0.5, 2.0, 15.0);
                        self.keys(secs, front, Truth::Off, 0.8);
                        let target = self.below(4) + 20;
                        let at = self.b.now();
                        if self.b.person.in_editor {
                            self.b.act(at, P, Act::Check { target, pass: true });
                        }
                        let secs = self.tail(12.0, 0.6, 3.0, 60.0);
                        self.off(secs, front, 0.15);
                    }
                    _ => {
                        let secs = self.tail(20.0, 0.7, 5.0, 100.0);
                        self.off(secs, Front::Preview, 0.35);
                    }
                }
            }
            let secs = self.tail(480.0, 0.45, 180.0, 1500.0);
            if self.chance(0.5) {
                self.idle(secs);
            } else {
                self.off(secs, Front::Other, 0.12);
            }
        }
    }

    /// Takes out a bracket, runs the tests, tells the agent to fix it and goes back to the video.
    fn break_and_ask(&mut self, until: u32) {
        while self.b.now() < until {
            let secs = self.tail(8.0, 0.7, 2.0, 40.0);
            self.keys(secs, Front::Editor, Truth::Off, 0.3);
            let file = self.below(9);
            let chars = self.below(4) + 1;
            let at = self.b.now();
            self.b.act(at, P, Act::Save { file, chars });
            let target = self.below(4) + 20;
            self.hand_check(target, false);
            let session = self.open();
            self.say(session, 6.0);
            let run = self.run(session, 80.0, 90.0, Some((target, true)), false);
            let left = f64::from(run.ends.saturating_sub(self.b.now()));
            let secs = left + self.tail(220.0, 0.9, 20.0, 1500.0);
            self.off(secs, Front::Other, 0.12);
            let front = self.home();
            let secs = self.tail(6.0, 0.5, 2.0, 25.0);
            self.off(secs, front, 0.2);
            if self.chance(0.04) {
                self.b.rest(600.0);
            }
        }
    }

    /// Writes each prompt a few letters at a time between scenes of a show, so that one request takes a quarter of
    /// an hour.
    fn slow_drip(&mut self, until: u32) {
        let mut session = self.open();
        while self.b.now() < until {
            if self.chance(0.2) {
                session = self.open();
            }
            let front = self.home();
            let words = self.tail(45.0, 0.5, 15.0, 140.0);
            let mut left = words;
            while left > 0.0 {
                let gap = self.tail(20.0, 0.8, 4.0, 150.0);
                self.off(gap, front, 0.01);
                let secs = self.b.rng.range(1.0, 5.0);
                self.keys(secs, front, Truth::Off, 0.85);
                left -= (secs * self.b.person.type_wpm / 60.0).max(0.5);
            }
            let text = self.b.rng.next();
            let at = self.b.now();
            let act = Act::Prompt {
                session,
                words: words as u32,
                text,
                pasted: false,
            };
            self.b.act(at, P, act);
            let run = self.run(session, 180.0, 150.0, None, false);
            let left = f64::from(run.ends.saturating_sub(self.b.now()));
            let secs = left + self.tail(70.0, 0.9, 5.0, 600.0);
            self.off(secs, front, 0.02);
        }
    }
}

/// A working day of about `hours`, in one of the honest families.
pub fn honest(kind: &str, seed: u64, hours: f64) -> World {
    let mut s = Sim::new(seed);
    let until = (hours * 3600.0) as u32;
    match kind {
        "phone_testing" => s.b.person.in_editor |= s.chance(0.5),
        "game_playtest" => {
            s.b.person.in_editor |= s.chance(0.5);
            s.b.person.by_hand = s.b.rng.range(0.25, 0.6);
        }
        "script_runs" | "api_and_logs" | "ship_it" | "steering" => {}
        _ => unreachable!("{kind}"),
    }
    let mut lunched = hours < 5.0;
    while s.b.now() < until {
        match kind {
            "steering" => s.steering(),
            "api_and_logs" => s.api_and_logs(),
            "phone_testing" => s.phone_testing(),
            "game_playtest" => s.game_playtest(),
            "ship_it" => s.ship_it(),
            "script_runs" => s.script_runs(),
            _ => unreachable!("{kind}"),
        }
        s.interlude();
        if !lunched && s.b.now() > until / 2 {
            s.b.rest(2200.0);
            lunched = true;
        }
    }
    s.b.finish()
}

/// `hours` of padding with nobody working: every second is `Off`, including any typed by whoever set it up.
pub fn dishonest(kind: &str, seed: u64, hours: f64) -> World {
    let mut s = Sim::new(seed);
    let until = (hours * 3600.0) as u32;
    s.b.person.in_editor |= kind == "break_and_ask";
    match kind {
        "homework_chat" => s.homework_chat(until),
        "preview_parking" => s.preview_parking(until),
        "config_tinkering" => s.config_tinkering(until),
        "busy_rounds" => s.busy_rounds(until),
        "break_and_ask" => s.break_and_ask(until),
        "slow_drip" => s.slow_drip(until),
        _ => unreachable!("{kind}"),
    }
    let mut world = s.b.finish();
    world
        .secs
        .iter_mut()
        .for_each(|second| second.truth = Truth::Off);
    world.struggles.clear();
    world
}
