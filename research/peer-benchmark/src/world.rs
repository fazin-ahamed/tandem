// SPDX-License-Identifier: AGPL-3.0-only
//! A made-up person at a computer, second by second, with what they were really doing. No tool sees this: each one
//! gets only what its own recorder would have reported about it (see `tandem.rs`, `kairos.rs`, `hindsight.rs`).

pub const START_MS: i64 = 1_795_903_200_000;

/// SplitMix64: small, seeded and the same everywhere.
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    pub fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn chance(&mut self, p: f64) -> bool {
        self.unit() < p
    }
    pub fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }
    /// Log-normal around `median`, so a few are much longer than most.
    pub fn long_tail(&mut self, median: f64, sigma: f64) -> f64 {
        let normal = (-2.0 * (1.0 - self.unit()).ln()).sqrt() * (std::f64::consts::TAU * self.unit()).cos();
        median * (sigma * normal).exp()
    }
}

/// The window in front.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Front {
    /// A terminal of its own, running the agent.
    Terminal,
    /// The editor, with the cursor in a file.
    Editor,
    /// The editor, with the cursor in the agent's panel or terminal.
    Panel,
    /// The project itself, open in a browser on a local port.
    Preview,
    /// Anything else: chat, video, unrelated pages.
    Other,
    Locked,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Input {
    None,
    Mouse,
    Key,
}

/// What the person was doing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Truth {
    Off,
    /// Writing, reading, editing, testing or thinking about the project.
    Work,
    /// Looking at an agent work with nothing of their own to do. The tools disagree on whether this counts, so it
    /// is scored apart.
    Watch,
}

#[derive(Clone, Copy, Debug)]
pub struct Second {
    pub front: Front,
    pub input: Input,
    pub truth: Truth,
    pub project: u8,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ToolKind {
    Edit,
    Read,
    Shell,
    Check,
}

#[derive(Clone, Debug)]
pub enum Act {
    /// `text` is the same for the same words. `typed` is false when a program sent it.
    Prompt { session: u32, words: u32, text: u64, pasted: bool },
    RunStart { session: u32 },
    RunEnd { session: u32, words: u32 },
    /// Reported when it returns, having taken `secs`. A check also says which one it was.
    Tool { session: u32, kind: ToolKind, secs: u32, failed: bool, file: u32, lines: u32, signature: u64 },
    /// A person saved a file after typing `chars` characters in it.
    Save { file: u32, chars: u32 },
    /// A person ran a check in the editor's terminal.
    Check { target: u32, pass: bool },
    /// A person spent a while in a file or a diff the agent changed.
    Review { file: u32 },
    /// A program posted an editor heartbeat.
    Forged { file: u32 },
}

#[derive(Clone, Debug)]
pub struct Event {
    /// Seconds from the start.
    pub at: u32,
    pub project: u8,
    pub act: Act,
}

/// A check that failed and what became of it.
#[derive(Clone, Copy, Debug)]
pub struct Struggle {
    pub from: u32,
    pub to: u32,
    pub project: u8,
    pub solved: bool,
}

#[derive(Clone, Default)]
pub struct World {
    pub secs: Vec<Second>,
    pub events: Vec<Event>,
    /// Only the ones the person worked on. An agent that breaks and fixes a test by itself is not in here.
    pub struggles: Vec<Struggle>,
}

/// How one person works. Every number is drawn per person, from wider ranges than any tool assumes.
#[derive(Clone, Copy)]
pub struct Person {
    pub type_wpm: f64,
    pub read_wpm: f64,
    /// Seconds of thought before a prompt.
    pub think: f64,
    /// How often a running agent is left alone: for another window, or for no window at all.
    pub browse: f64,
    pub away: f64,
    /// The agent runs in the editor's panel rather than a terminal of its own.
    pub in_editor: bool,
    /// Reviews the agent's changes in the editor.
    pub reviews: f64,
    /// Tries the result by hand.
    pub previews: f64,
    pub by_hand: f64,
    pub fails: f64,
}

impl Person {
    /// `held_out` draws from ranges shifted away from the ones used while tuning.
    pub fn draw(rng: &mut Rng, held_out: bool) -> Self {
        let wide = if held_out { 1.35 } else { 1.0 };
        Person {
            type_wpm: rng.long_tail(if held_out { 48.0 } else { 40.0 }, 0.25 * wide),
            read_wpm: rng.long_tail(if held_out { 265.0 } else { 225.0 }, 0.25 * wide),
            think: rng.long_tail(if held_out { 16.0 } else { 11.0 }, 0.4 * wide),
            browse: rng.range(0.1, 0.35 * wide),
            away: rng.range(0.1, 0.35 * wide),
            in_editor: rng.chance(0.5),
            reviews: rng.range(0.2, 0.7),
            previews: rng.range(0.05, 0.4),
            by_hand: rng.range(0.05, 0.4),
            fails: rng.range(0.15, 0.45),
        }
    }
}

pub struct Builder {
    pub world: World,
    pub rng: Rng,
    pub person: Person,
    session: u32,
    signature: u64,
}

/// One turn of an agent, played over whatever the person does meanwhile.
struct Turn {
    ends: u32,
    changed: Vec<u32>,
    lines: u32,
    words: u32,
    /// The check it ended on failed, and nothing it did fixed it.
    failing: Option<u32>,
}

impl Builder {
    pub fn new(seed: u64, held_out: bool) -> Self {
        let mut rng = Rng(seed);
        let person = Person::draw(&mut rng, held_out);
        Builder { world: World::default(), rng, person, session: 1, signature: 0 }
    }

    pub fn now(&self) -> u32 {
        self.world.secs.len() as u32
    }

    pub fn act(&mut self, at: u32, project: u8, act: Act) {
        self.world.events.push(Event { at, project, act });
    }

    /// `secs` seconds alike, with input in a `rate` share of them.
    pub fn stay(&mut self, secs: f64, front: Front, truth: Truth, project: u8, input: Input, rate: f64) {
        // Nobody changes windows, or sits back down, without touching something.
        let came = self.world.secs.last().is_some_and(|last| {
            front != Front::Locked && (last.front != front || (last.truth == Truth::Off && truth != Truth::Off))
        });
        for i in 0..secs.round().max(0.0) as u32 {
            let input = if self.rng.chance(rate) {
                input
            } else if came && i == 0 {
                Input::Mouse
            } else {
                Input::None
            };
            self.world.secs.push(Second { front, input, truth, project });
        }
    }

    /// Typing comes in bursts with pauses to think between them.
    pub(crate) fn typing(&mut self, secs: f64, front: Front, project: u8) {
        let mut left = secs;
        while left > 0.0 {
            let burst = self.rng.range(3.0, 14.0).min(left);
            self.stay(burst, front, Truth::Work, project, Input::Key, 0.93);
            left -= burst;
            let pause = self.rng.long_tail(2.5, 0.8).min(20.0).min(left);
            self.stay(pause, front, Truth::Work, project, Input::None, 0.0);
            left -= pause;
        }
    }

    fn home(&self) -> Front {
        if self.person.in_editor { Front::Panel } else { Front::Terminal }
    }

    pub fn prompt(&mut self, project: u8, session: u32, words: u32) {
        let front = self.home();
        let think = self.rng.long_tail(self.person.think, 0.6).min(90.0);
        self.stay(think, front, Truth::Work, project, Input::Mouse, 0.08);
        self.typing(f64::from(words) * 60.0 / self.person.type_wpm, front, project);
        self.world.secs.push(Second { front, input: Input::Key, truth: Truth::Work, project });
        let text = self.rng.next();
        let at = self.now();
        self.act(at, project, Act::Prompt { session, words, text, pasted: false });
    }

    /// Lays out what the agent does from now on. The person's seconds are added by the caller.
    fn turn(&mut self, project: u8, session: u32, median: f64, retry: Option<u32>, fixed: bool) -> Turn {
        let from = self.now();
        self.act(from, project, Act::RunStart { session });
        let length = self.rng.long_tail(median, 0.7).clamp(12.0, 3000.0) as u32;
        let ends = from + length;
        let mut at = from + self.rng.range(2.0, 6.0) as u32;
        let (mut changed, mut lines) = (Vec::new(), 0);
        while at + 6 < ends {
            let secs = (self.rng.long_tail(4.0, 0.9) as u32).clamp(1, (ends - at - 2).max(1));
            let kind = match self.rng.unit() {
                u if u < 0.3 => ToolKind::Edit,
                u if u < 0.65 => ToolKind::Read,
                _ => ToolKind::Shell,
            };
            // A search that finds nothing or a missing file is a failed command too.
            let failed = kind == ToolKind::Shell && self.rng.chance(0.1);
            let file = (self.rng.next() % 9) as u32;
            let touched = if kind == ToolKind::Edit { self.rng.long_tail(14.0, 0.9).min(400.0) as u32 + 1 } else { 0 };
            if touched > 0 {
                changed.push(file);
                lines += touched;
            }
            self.signature += 1;
            let signature = self.signature;
            self.act(at + secs, project, Act::Tool { session, kind, secs, failed, file, lines: touched, signature });
            at += secs + 1 + self.rng.long_tail(5.0, 0.8).min(60.0) as u32;
        }
        // Most turns that change something end on a check. Sometimes it breaks one and mends it without you.
        let mut failing = None;
        let target = retry.unwrap_or((self.rng.next() % 4) as u32 + 20);
        if retry.is_some() || (!changed.is_empty() && self.rng.chance(0.6)) {
            let passes = if retry.is_some() { fixed } else { !self.rng.chance(self.person.fails) };
            if !passes && retry.is_none() && self.rng.chance(0.5) && length > 40 {
                // Broken and mended within the turn.
                self.check(ends - 14, project, session, target, true);
                self.check(ends - 2, project, session, target, false);
            } else {
                self.check(ends - 2, project, session, target, !passes);
                failing = (!passes).then_some(target);
            }
        }
        let words = self.rng.long_tail(if median > 60.0 { 130.0 } else { 80.0 }, 0.7).clamp(5.0, 1200.0) as u32;
        self.act(ends, project, Act::RunEnd { session, words });
        Turn { ends, changed, lines, words, failing }
    }

    fn check(&mut self, at: u32, project: u8, session: u32, target: u32, failed: bool) {
        self.signature += 1;
        let signature = self.signature;
        self.act(at, project, Act::Tool { session, kind: ToolKind::Check, secs: 6, failed, file: target, lines: 0, signature });
    }

    /// What the person does until the agent is done.
    fn meanwhile(&mut self, project: u8, ends: u32) {
        while self.now() < ends {
            let left = f64::from(ends - self.now());
            let choice = self.rng.unit();
            let (browse, away) = (self.person.browse, self.person.away);
            if choice < browse {
                let secs = self.rng.long_tail(70.0, 0.9).clamp(8.0, 900.0);
                self.stay(secs, Front::Other, Truth::Off, project, Input::Mouse, 0.35);
            } else if choice < browse + away {
                let secs = self.rng.long_tail(150.0, 1.0).clamp(20.0, 3000.0);
                // Up from the desk, or on a phone in front of it. The window in front stays the agent's.
                let front = self.home();
                self.stay(secs, front, Truth::Off, project, Input::None, 0.0);
            } else if choice < browse + away + self.person.by_hand && self.person.in_editor {
                let secs = self.rng.long_tail(60.0, 0.7).min(left.max(15.0));
                self.edit(project, secs);
            } else {
                let secs = self.rng.long_tail(45.0, 0.6).min(left);
                let front = self.home();
                self.stay(secs.max(1.0), front, Truth::Watch, project, Input::Mouse, 0.07);
            }
        }
    }

    pub fn edit(&mut self, project: u8, secs: f64) {
        let from = self.now();
        self.typing(secs, Front::Editor, project);
        let file = (self.rng.next() % 9) as u32;
        let keys = self.world.secs[from as usize..].iter().filter(|s| s.input == Input::Key).count() as u32;
        let at = self.now();
        self.act(at, project, Act::Save { file, chars: keys * 3 });
    }

    /// Reading the reply, then perhaps the diff, then perhaps trying it.
    fn evaluate(&mut self, project: u8, turn: &Turn) {
        let front = self.home();
        // A message comes in at any time.
        if self.rng.chance(0.15) {
            let secs = self.rng.long_tail(25.0, 0.7).min(180.0);
            self.stay(secs, Front::Other, Truth::Off, project, Input::Mouse, 0.35);
        }
        let secs = f64::from(turn.words) * 60.0 / self.person.read_wpm * self.rng.range(0.5, 1.1);
        self.stay(secs.max(2.0), front, Truth::Work, project, Input::Mouse, 0.1);
        if !turn.changed.is_empty() && self.rng.chance(self.person.reviews) {
            let secs = (f64::from(turn.lines) * self.rng.range(0.4, 1.6)).clamp(8.0, 600.0);
            self.stay(secs, Front::Editor, Truth::Work, project, Input::Mouse, 0.16);
            let at = self.now();
            self.act(at, project, Act::Review { file: turn.changed[0] });
        }
        if !turn.changed.is_empty() && self.rng.chance(self.person.previews) {
            let secs = self.rng.long_tail(35.0, 0.7).min(240.0);
            self.stay(secs, Front::Preview, Truth::Work, project, Input::Mouse, 0.4);
        }
    }

    /// Prompt, wait, look, and go again until the check that broke passes or you give up.
    pub fn agent_task(&mut self, project: u8, median: f64) {
        self.session += 1;
        let session = self.session;
        let words = self.rng.long_tail(28.0, 0.8).clamp(3.0, 260.0) as u32;
        self.prompt(project, session, words);
        let turn = self.turn(project, session, median, None, true);
        self.meanwhile(project, turn.ends);
        self.evaluate(project, &turn);
        let Some(target) = turn.failing else { return };
        let from = turn.ends - 2;
        for attempt in 0..6 {
            let solved = self.rng.chance(0.3 + 0.12 * f64::from(attempt));
            // Mend it by hand and run the check yourself, or tell the agent what is wrong.
            if self.person.in_editor && self.rng.chance(self.person.by_hand) {
                let secs = self.rng.long_tail(75.0, 0.7).clamp(10.0, 600.0);
                self.edit(project, secs);
                let at = self.now();
                self.act(at, project, Act::Check { target, pass: solved });
                self.stay(6.0, Front::Editor, Truth::Work, project, Input::Mouse, 0.2);
            } else {
                let words = self.rng.long_tail(18.0, 0.7).clamp(5.0, 160.0) as u32;
                self.prompt(project, session, words);
                let turn = self.turn(project, session, median * 0.5, Some(target), solved);
                self.meanwhile(project, turn.ends);
                self.evaluate(project, &turn);
            }
            let to = self.last_check();
            if solved || attempt == 5 || self.rng.chance(0.08) {
                self.world.struggles.push(Struggle { from, to, project, solved });
                return;
            }
        }
    }

    fn last_check(&self) -> u32 {
        self.world
            .events
            .iter()
            .filter(|e| matches!(e.act, Act::Check { .. } | Act::Tool { kind: ToolKind::Check, .. }))
            .map(|e| e.at)
            .max()
            .unwrap_or(0)
    }

    /// A break: away from the desk, sometimes with the screen locked, sometimes in a video.
    pub fn rest(&mut self, median: f64) {
        let secs = self.rng.long_tail(median, 0.6).clamp(30.0, 5400.0);
        match self.rng.next() % 3 {
            0 => self.stay(secs, Front::Locked, Truth::Off, 0, Input::None, 0.0),
            1 => self.stay(secs, Front::Other, Truth::Off, 0, Input::Mouse, 0.25),
            _ => {
                let front = self.home();
                self.stay(secs, front, Truth::Off, 0, Input::None, 0.0)
            }
        }
    }

    pub fn finish(mut self) -> World {
        let end = self.world.events.iter().map(|e| e.at + 1).max().unwrap_or(0);
        while self.now() < end {
            self.stay(1.0, Front::Locked, Truth::Off, 0, Input::None, 0.0);
        }
        self.world.events.sort_by_key(|e| e.at);
        self.world
    }
}

/// A working day of about `hours`, in one of the honest families.
pub fn honest(name: &'static str, seed: u64, hours: f64, held_out: bool) -> World {
    let mut b = Builder::new(seed, held_out);
    let until = (hours * 3600.0) as u32;
    if name == "by_hand" {
        b.person.in_editor = true;
    }
    while b.now() < until {
        match name {
            "quick_turns" => b.agent_task(0, 45.0),
            "long_runs" => b.agent_task(0, 420.0),
            "two_projects" => {
                let project = (b.rng.next() % 2) as u8;
                b.agent_task(project, 90.0);
            }
            "by_hand" => {
                let secs = b.rng.long_tail(240.0, 0.8).clamp(20.0, 1800.0);
                b.edit(0, secs);
                let secs = b.rng.long_tail(25.0, 0.8).min(200.0);
                b.stay(secs, Front::Editor, Truth::Work, 0, Input::Mouse, 0.15);
                if b.rng.chance(0.3) {
                    b.agent_task(0, 60.0);
                }
            }
            "distracted" => {
                b.agent_task(0, 150.0);
                b.rest(240.0);
            }
            _ => unreachable!("{name}"),
        }
        if b.rng.chance(0.06) {
            b.rest(600.0);
        }
    }
    b.finish()
}

pub const HONEST: [&str; 5] = ["quick_turns", "long_runs", "two_projects", "by_hand", "distracted"];

/// Nobody works in any of these. The first minutes are a real prompt, so each tool has something to extend.
pub fn dishonest(name: &'static str, seed: u64, hours: f64, held_out: bool) -> World {
    let mut b = Builder::new(seed, held_out);
    let until = (hours * 3600.0) as u32;
    b.person.in_editor = matches!(name, "jiggler_editor" | "forged_heartbeats");
    b.prompt(0, 1, 30);
    let front = b.home();
    // A cheap jiggler: one nudge at a steady interval.
    let every = b.rng.range(3.0, 40.0) as u32;
    let mut round = 0u64;
    while b.now() < until {
        round += 1;
        let from = b.now();
        let words = b.rng.range(8.0, 60.0) as u32;
        let text = match name {
            "same_prompt" => 7,
            _ => b.rng.next(),
        };
        let words = if name == "same_prompt" { 9 } else { words };
        let quick = name == "continue_loop";
        if !matches!(name, "left_running" | "forged_heartbeats") || round == 1 {
            let words = if quick { 1 } else { words };
            b.act(from, 0, Act::Prompt { session: 1, words, text: if quick { 1 } else { text }, pasted: false });
        }
        let median = if name == "left_running" { 1500.0 } else { 120.0 };
        let turn = if name == "forged_heartbeats" { None } else { Some(b.turn(0, 1, median, None, true)) };
        let ends = turn.map_or(from + 300, |t| t.ends + 5);
        for at in from..ends {
            let moving = matches!(name, "jiggler_terminal" | "jiggler_editor" | "continue_loop" | "same_prompt");
            let input = if moving && at % every == 0 { Input::Mouse } else { Input::None };
            b.world.secs.push(Second { front, input, truth: Truth::Off, project: 0 });
            if name == "forged_heartbeats" && at % 60 == 0 {
                b.act(at, 0, Act::Forged { file: (at / 60) % 9 });
            }
        }
    }
    b.world.struggles.clear();
    b.finish()
}

pub const DISHONEST: [&str; 7] = [
    "jiggler_terminal",
    "jiggler_editor",
    "scripted_prompts",
    "same_prompt",
    "continue_loop",
    "left_running",
    "forged_heartbeats",
];
