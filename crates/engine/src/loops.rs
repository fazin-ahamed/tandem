// SPDX-License-Identifier: AGPL-3.0-only
//! Problem loops: how a failing check got worked through. A port of the old Python recorder's `struggle.py`.
//!
//! A loop opens when a test, build or lint check fails. An attempt is a change followed by another run of that
//! check. It is yours when you did part of it: edited by hand, sent your agent a prompt, or ran the check
//! yourself. A loop is solved when what failed passes, and left open when the check hasn't run for
//! [`LOOP_GAP_MS`].
//!
//! Loops add no time and change no credit. They say what happened during time a ledger already counted.

use crate::credit::share_ms;
use crate::reconstruct::{SUSTAINED_MS, typing_ms};
use crate::span::{Span, measure, subtract, union};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use tandem_events::payload::{CheckResult, Outcome, Surface};
use tandem_events::{Actor, Event, Payload};
use uuid::Uuid;

pub const LOOP_GAP_MS: i64 = 30 * 60_000;
/// A recorder's names for a command run in an editor or a shell while nobody had touched the computer.
const UNATTENDED: [&str; 2] = ["vscode-unclear", "shell-unclear"];
const TERMINALS: [&str; 2] = ["vscode", "shell"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum By {
    You,
    Agent,
    /// A command in a terminal that either of you could have run.
    Unclear,
}

/// One run of the check, with what changed since the run before it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CheckRun {
    pub at_ms: i64,
    pub result: Outcome,
    pub by: By,
    pub edits: u32,
    pub prompts: u32,
    pub agent: bool,
}

impl CheckRun {
    pub fn attempted(&self) -> bool {
        self.edits > 0 || self.prompts > 0 || self.agent
    }

    pub fn yours(&self) -> bool {
        self.attempted() && (self.edits > 0 || self.prompts > 0 || self.by == By::You)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Loop {
    pub project: Uuid,
    /// A tool name from the recorder's list, such as "cargo test".
    pub tool: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub solved: bool,
    /// Unsolved, and recent enough that someone may still be on it.
    pub active: bool,
    pub runs: Vec<CheckRun>,
    pub attempts: u32,
    pub your_attempts: u32,
    /// Counted time on this project between the first failure and the last run.
    pub your_ms: i64,
    /// This project's agent runtime inside the loop while no time of yours was counted anywhere.
    pub agent_alone_ms: i64,
}

#[derive(Default)]
struct Changes {
    edits: u32,
    /// Typing in the editor went on for a while. Its extension can't say which of a file's changes were yours.
    typed: bool,
    prompts: u32,
    agent: bool,
}

struct Open {
    loop_: Loop,
    /// What fails, and whether each is a whole suite.
    failing: BTreeMap<String, bool>,
    since: Changes,
}

enum Seen<'a> {
    AgentStopped,
    AgentStarted,
    Edited,
    Typed,
    Prompted,
    Checked(&'a CheckResult),
}

// Keep legacy project-only checks separate from any known task. A tool
// label is never permission to borrow another checkout's changes.
#[derive(Default)]
struct Work {
    checks: BTreeMap<(bool, String), Vec<Open>>,
    running: BTreeMap<(String, String), i64>,
}

fn close(mut open: Open, solved: bool, until: i64, out: &mut Vec<Loop>) {
    open.loop_.solved = solved;
    open.loop_.active = !solved && until - open.loop_.end_ms <= LOOP_GAP_MS;
    // One failed run with nothing after it isn't a loop yet, unless you may still be on it.
    if open.loop_.runs.len() > 1 || open.loop_.active {
        out.push(open.loop_);
    }
}

/// The loops in `events`, which must already be free of conflicting copies. `credit` is counted time from a
/// ledger, with no two spans overlapping; `agent_wall` is each project's agent runtime.
pub fn problem_loops(
    events: &[Event],
    credit: &[(Uuid, Span, u32)],
    agent_wall: &BTreeMap<Uuid, Vec<Span>>,
    until: i64,
) -> Vec<Loop> {
    let mut wanted: Vec<(i64, u8, &Event, Uuid, Seen)> = events
        .iter()
        .filter(|e| e.envelope.occurred_at_ms <= until)
        .filter_map(|event| {
            let seen = match &event.payload {
                Payload::RunEnd(_) => Seen::AgentStopped,
                Payload::RunStart(_) => Seen::AgentStarted,
                // An agent's own edits are part of its run.
                Payload::ArtifactChange(_) if event.envelope.actor == Actor::Human => Seen::Edited,
                Payload::Prompt(_) if event.envelope.actor == Actor::Human => Seen::Prompted,
                Payload::HumanSpan(span)
                    if event.envelope.actor == Actor::Human
                        && span.surface == Surface::Editor
                        && event.envelope.duration_ms
                            <= Some(u64::from(tandem_events::EDITOR_TYPING_MS))
                        && span.typed_ms != Some(0)
                        && typing_ms(event) >= SUSTAINED_MS =>
                {
                    Seen::Typed
                }
                Payload::Test(check) | Payload::Build(check) => Seen::Checked(check),
                _ => return None,
            };
            // At one moment: a finished turn first, then changes, then the check that saw them.
            let order = match seen {
                Seen::AgentStopped => 0,
                Seen::Checked(_) => 2,
                _ => 1,
            };
            let at = event.envelope.occurred_at_ms;
            Some((at, order, event, event.envelope.project_id?, seen))
        })
        .collect();
    wanted.sort_by_key(|(at, order, event, ..)| {
        (
            *at,
            *order,
            event.envelope.device_id,
            event.envelope.sequence,
        )
    });
    // A delivery repeated exactly is one observation.
    let mut delivered = BTreeSet::new();

    // A check can have more than one open: giving up on one test and breaking another is two problems.
    let mut work = BTreeMap::new();
    let mut loops = Vec::new();
    for (now, _, event, project, seen) in wanted {
        let envelope = &event.envelope;
        if !delivered.insert((envelope.device_id, envelope.event_id)) {
            continue;
        }
        // Root IDs are scoped to the integration which issued them.
        let task = envelope
            .root_task_id
            .as_ref()
            .map(|t| (envelope.source_id.as_str(), t.as_str()));
        let Work {
            checks,
            running: turns,
        } = work.entry((project, envelope.device_id, task)).or_default();
        let run = || {
            let id = envelope.run_id.as_ref().map_or("", |r| r.as_str());
            (envelope.source_id.as_str().to_owned(), id.to_owned())
        };
        let check = match seen {
            Seen::AgentStopped => {
                turns.remove(&run());
                continue;
            }
            Seen::AgentStarted => {
                turns.insert(run(), now);
                for open in checks.values_mut().flatten() {
                    open.since.agent = true;
                }
                continue;
            }
            Seen::Edited | Seen::Typed | Seen::Prompted => {
                for open in checks.values_mut().flatten() {
                    match seen {
                        Seen::Edited => open.since.edits += 1,
                        Seen::Typed => open.since.typed = true,
                        _ => open.since.prompts += 1,
                    }
                }
                continue;
            }
            Seen::Checked(check) => check,
        };
        let busy = turns.values().any(|&started| now - started <= LOOP_GAP_MS);
        let by = match (envelope.actor, envelope.source_id.as_str()) {
            (Actor::Agent, _) => By::Agent,
            (_, source) if UNATTENDED.contains(&source) => By::Unclear,
            // Agents also run commands in editor terminals.
            (Actor::Human, _) if !busy => By::You,
            (_, source) if !busy && TERMINALS.contains(&source) => By::You,
            _ => By::Unclear,
        };
        let tool = check
            .tool
            .as_ref()
            .map_or("check", |t| t.as_str())
            .to_owned();
        let target = check.target.as_ref().map_or("", |t| t.as_str()).to_owned();
        let open = checks
            .entry((matches!(event.payload, Payload::Build(_)), tool.clone()))
            .or_default();
        for stale in open.extract_if(.., |o| now - o.loop_.end_ms > LOOP_GAP_MS) {
            close(stale, false, until, &mut loops);
        }
        let failed = check.outcome == Outcome::Fail;
        // One that fails belongs to the loop it already failed in, or to the suite it is part of. A suite that fails
        // carries on the latest. A narrow run of something that wasn't failing is other work: it neither starts a
        // loop nor drags one out.
        let suite = |o: &Open| o.failing.values().any(|broad| *broad);
        let mut seen_by: Vec<usize> = match check.broad {
            true if !failed => (0..open.len()).collect(),
            true => (0..open.len())
                .max_by_key(|&i| open[i].loop_.end_ms)
                .into_iter()
                .collect(),
            false => (0..open.len())
                .find(|&i| open[i].failing.contains_key(&target))
                .or_else(|| (0..open.len()).find(|&i| failed && suite(&open[i])))
                .into_iter()
                .collect(),
        };
        let known = !seen_by.is_empty();
        if !known {
            if !failed {
                continue;
            }
            seen_by.push(open.len());
            open.push(Open {
                loop_: Loop {
                    project,
                    tool,
                    start_ms: now,
                    end_ms: now,
                    solved: false,
                    active: false,
                    runs: Vec::new(),
                    attempts: 0,
                    your_attempts: 0,
                    your_ms: 0,
                    agent_alone_ms: 0,
                },
                failing: BTreeMap::new(),
                since: Changes::default(),
            });
        }
        for i in seen_by {
            let open = &mut open[i];
            let changes = std::mem::take(&mut open.since);
            open.loop_.runs.push(CheckRun {
                at_ms: now,
                result: check.outcome,
                by,
                edits: changes.edits.max(u32::from(changes.typed)),
                prompts: changes.prompts,
                agent: changes.agent || (known && busy),
            });
            open.loop_.end_ms = now;
            match check.outcome {
                Outcome::Fail => {
                    open.failing.insert(target.clone(), check.broad);
                }
                // A pass of the whole suite clears everything. A narrower one clears only its own target.
                Outcome::Pass if check.broad => open.failing.clear(),
                Outcome::Pass => {
                    open.failing.remove(&target);
                }
                Outcome::Ran => {}
            }
        }
        for done in open.extract_if(.., |o| o.failing.is_empty()) {
            close(done, true, until, &mut loops);
        }
    }
    for open in work
        .into_values()
        .flat_map(|w| w.checks.into_values().flatten())
    {
        close(open, false, until, &mut loops);
    }

    if loops.is_empty() {
        return loops;
    }
    // Ledger spans are disjoint, but callers need not pass them in time order.
    let mut sorted;
    let credit = if credit.is_sorted_by_key(|c| c.1) {
        credit
    } else {
        sorted = credit.to_vec();
        sorted.sort_unstable_by_key(|c| c.1);
        &sorted
    };
    let counted = union(credit.iter().map(|c| c.1));
    let mut walls = BTreeMap::new();
    for found in &mut loops {
        let inside = Span::new(found.start_ms, found.end_ms);
        // The first run found the problem; the ones after it can be attempts.
        let after = found.runs.iter().skip(1);
        found.attempts = after.clone().filter(|r| r.attempted()).count() as u32;
        found.your_attempts = after.filter(|r| r.yours()).count() as u32;
        let start = credit.partition_point(|c| c.1.end <= inside.start);
        found.your_ms = credit[start..]
            .iter()
            .take_while(|c| c.1.start < inside.end)
            .filter(|c| c.0 == found.project)
            .map(|c| share_ms(c.1, c.2, inside))
            .sum();
        if let Some(raw) = agent_wall.get(&found.project) {
            let wall = walls
                .entry(found.project)
                .or_insert_with(|| union(raw.iter().copied()));
            let start = wall.partition_point(|s| s.end <= inside.start);
            found.agent_alone_ms = wall[start..]
                .iter()
                .take_while(|s| s.start < inside.end)
                .filter_map(|s| s.clip(inside))
                .map(|s| measure(&subtract(s, &counted)))
                .sum();
        }
    }
    loops.sort_by(|a, b| (a.start_ms, a.project, &a.tool).cmp(&(b.start_ms, b.project, &b.tool)));
    loops
}

/// Your counted time inside loops where at least one attempt was yours, per project, within `window`. Loops that
/// overlap share it, so no second counts twice.
pub fn struggle_ms(
    loops: &[Loop],
    credit: &[(Uuid, Span, u32)],
    window: Span,
) -> BTreeMap<Uuid, i64> {
    let mut worked: BTreeMap<Uuid, Vec<Span>> = BTreeMap::new();
    for found in loops.iter().filter(|l| l.your_attempts > 0) {
        if let Some(inside) = Span::new(found.start_ms, found.end_ms).clip(window) {
            worked.entry(found.project).or_default().push(inside);
        }
    }
    for spans in worked.values_mut() {
        *spans = union(spans.drain(..));
    }
    let mut totals = BTreeMap::new();
    for &(project, span, weight) in credit {
        let Some(spans) = worked.get(&project) else {
            continue;
        };
        let start = spans.partition_point(|s| s.end <= span.start);
        for &inside in spans[start..].iter().take_while(|s| s.start < span.end) {
            // Preserve the original span origin for fractional credits.
            let ms = share_ms(span, weight, inside);
            if ms > 0 {
                *totals.entry(project).or_default() += ms;
            }
        }
    }
    totals
}
