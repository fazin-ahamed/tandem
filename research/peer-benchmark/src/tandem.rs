// SPDX-License-Identifier: AGPL-3.0-only
//! What Tandem's recorder and VS Code extension report about a world, by the rules in `crates/daemon/src/observe.rs`
//! and `apps/vscode-extension/extension.cjs`.

use crate::world::{Act, Front, Input, START_MS, ToolKind, World};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tandem_engine::loops::{problem_loops, struggle_ms};
use tandem_engine::span::union;
use tandem_engine::{Ledger, Policy, Span, compute};
use tandem_events::Event;
use uuid::Uuid;

/// The recorder's own rule, not a copy of it.
#[allow(dead_code)]
#[path = "../../../crates/daemon/src/composing.rs"]
mod composing;

pub fn project(p: u8) -> Uuid {
    Uuid::from_u128(0xA000 + u128::from(p))
}

struct Out {
    events: Vec<Event>,
    device: Uuid,
}

impl Out {
    #[allow(clippy::too_many_arguments)]
    fn push(&mut self, at: i64, source: &str, kind: &str, actor: &str, p: Option<u8>, task: Option<&str>, run: Option<&str>, duration: Option<u64>, payload: Value) {
        let n = self.events.len() as u64 + 1;
        let mut e = json!({
            "schema_version": 1, "event_id": Uuid::from_u128(u128::from(n) << 64 | self.device.as_u128()),
            "device_id": self.device, "boot_id": Uuid::from_u128(3), "source_id": source, "source_version": "bench",
            "sequence": n, "event_type": kind, "actor": actor, "actor_basis": "observed_interaction",
            "project_basis": "local_root", "occurred_at_ms": START_MS + at, "payload": payload,
        });
        let mut set = |k: &str, v: Option<Value>| {
            if let Some(v) = v {
                e[k] = v;
            }
        };
        set("project_id", p.map(|p| json!(project(p))));
        set("root_task_id", task.map(|t| json!(t)));
        set("run_id", run.map(|r| json!(r)));
        set("duration_ms", duration.map(|d| json!(d)));
        self.events.push(Event::parse(&e).unwrap_or_else(|why| panic!("{kind}: {why}: {e}")));
    }
}

/// Whether the page or the editor hears of this input. Neither is told of a mouse that only moves, and the world doesn't
/// say which is which, so one mouse second in three is taken as a click.
/// `second` counts from when the window came to the front.
fn heard(second: usize, input: Input) -> bool {
    match input {
        Input::Key => true,
        Input::Mouse => (second as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32 & 0xFFFF < 0x5555,
        Input::None => false,
    }
}

/// Seconds since the last input at `second`, as the recorder's idle monitor would say.
fn idle_at(world: &World, second: u32) -> Option<u32> {
    let end = (second as usize).min(world.secs.len());
    world.secs[..end].iter().rev().position(|s| s.input != Input::None).map(|n| n as u32)
}

/// Whether the recorder also looks at which kind of window is in front, to leave input elsewhere out.
pub static WINDOWS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether Tandem's browser extension is installed. It reports localhost pages, nothing else, unless told to.
pub static BROWSER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn observe(world: &World) -> Vec<Event> {
    let windows = WINDOWS.load(std::sync::atomic::Ordering::Relaxed);
    let seconds = |now: u32| {
        world.secs[..now as usize].iter().rev().take(composing::REMEMBERED_SECS).map(move |s| {
            s.input != Input::None && !(windows && !works(s.front))
        })
    };
    let mut out = Out { events: Vec::new(), device: Uuid::from_u128(2) };
    let (mut last_focus, mut last_span) = (None::<u32>, None::<u32>);
    let (mut last_select, mut last_input) = (None::<u32>, None::<u32>);
    let mut locked = false;
    // The extension has said something since the window came to the front, so it also says when that ends.
    let mut known = false;
    let typing = |now: u32| {
        composing::typing(seconds(now)) as u32
    };
    // Typing before the last prompt or change of place in a file went into that.
    let sent: Vec<u32> = world.events.iter().filter(|e| matches!(e.act, Act::Prompt { .. })).map(|e| e.at).collect();
    let mut moved: Vec<u32> = Vec::new();
    let free = |typed: u32, moved: &[u32], now: u32| {
        let before = |times: &[u32]| times[..times.partition_point(|t| *t < now)].last().copied();
        before(&sent).max(before(moved)).map_or(typed, |t| typed.min((now - t).max(1)))
    };
    let span = |out: &mut Out, ended: u32, p: u8, activity: &str, typed: u32| {
        let mut payload = json!({"surface": "editor", "activity": activity});
        let clicked = activity == "navigate" && world.secs[ended as usize - 1].input == Input::Mouse;
        if !clicked && composing::held(seconds(ended)) {
            payload["typed_ms"] = json!(0);
        } else if typed > 1 {
            payload["typed_ms"] = json!(typed * 1000);
        }
        out.push(i64::from(ended - 1) * 1000, "vscode", "human.activity.span", "human", Some(p), None, None, Some(1000), payload);
    };
    let mut came = 0;
    for (i, s) in world.secs.iter().enumerate() {
        let now = i as u32 + 1;
        if i > 0 && world.secs[i - 1].front != s.front {
            came = i;
        }
        if s.input != Input::None {
            last_input = Some(now);
        }
        if locked != (s.front == Front::Locked) {
            locked = !locked;
            let state = if locked { "lock" } else { "unlock" };
            out.push(i64::from(now) * 1000, "tandem", "presence.change", "human", None, None, None, None, json!({"state": state}));
        }
        if !matches!(s.front, Front::Editor | Front::Panel) {
            // The window lost focus.
            if std::mem::take(&mut known) {
                last_focus = None;
                out.push(i64::from(now) * 1000 - 1000, "vscode", "focus.sample", "unknown", Some(s.project), None, None, None,
                    json!({"surface": "editor", "focused": false}));
            }
            continue;
        }
        // A key or click in the text moves the selection. The extension reports one every five seconds at most.
        if s.front == Front::Editor && heard(i - came, s.input) && last_select.is_none_or(|t| now - t >= 5) {
            last_select = Some(now);
            known = true;
            last_span = Some(now);
            let typed = if s.input == Input::Key { typing(now) } else { 0 };
            span(&mut out, now, s.project, "navigate", free(typed.min(20), &moved, now));
            moved.push(now);
        }
        if now % 10 == 0 {
            if last_focus.is_none_or(|t| now - t >= 20) {
                last_focus = Some(now);
                known = true;
                out.push(i64::from(now) * 1000, "vscode", "focus.sample", "unknown", Some(s.project), None, None, None,
                    json!({"surface": "editor", "focused": true}));
            }
            if let Some(input) = last_input.filter(|t| now - t <= 30) {
                if last_span.is_none_or(|t| input > t + 1) {
                    last_span = Some(input);
                    span(&mut out, input, s.project, "other", 0);
                }
            }
        }
    }
    if windows {
        presence(world, &mut out);
    }
    if BROWSER.load(std::sync::atomic::Ordering::Relaxed) {
        previews(world, &mut out);
    }
    let mut runs: BTreeMap<u32, u32> = BTreeMap::new();
    for (i, e) in world.events.iter().enumerate() {
        let at = i64::from(e.at) * 1000;
        let p = Some(e.project);
        let names = |s: &u32, runs: &BTreeMap<u32, u32>| (format!("t{s}"), format!("r{s}-{}", runs.get(s).copied().unwrap_or(0)));
        match &e.act {
            Act::Prompt { session, words, .. } => {
                if idle_at(world, e.at).is_none_or(|s| s > 60) {
                    continue;
                }
                let present = composing::present(seconds(e.at));
                out.push(at, "claude", "human.prompt.submit", "human", p, Some(&format!("t{session}")), None, None,
                    json!({"turn_id": format!("turn{i}"), "typed_ms": composing::composition_ms(free(typing(e.at), &moved, e.at), *words as usize), "present_ms": present * 1000}));
            }
            Act::RunStart { session } => {
                *runs.entry(*session).or_default() += 1;
                let (task, run) = names(session, &runs);
                out.push(at, "claude", "agent.run.start", "agent", p, Some(&task), Some(&run), None, json!({"harness": "claude"}));
            }
            Act::RunEnd { session, words } => {
                let (task, run) = names(session, &runs);
                out.push(at, "claude", "agent.run.end", "agent", p, Some(&task), Some(&run), None,
                    json!({"status": "completed", "visible_words": words}));
            }
            Act::Tool { session, kind, secs, failed, file, lines, signature } => {
                let (task, run) = names(session, &runs);
                let tool = match kind {
                    ToolKind::Edit => "edit",
                    ToolKind::Read => "read",
                    ToolKind::Shell | ToolKind::Check => "shell",
                };
                let operation = format!("o{signature}");
                let from = at - i64::from(*secs) * 1000;
                out.push(from, "claude", "agent.tool.start", "agent", p, Some(&task), Some(&run), None,
                    json!({"tool": tool, "operation_id": operation, "signature": format!("g{signature}")}));
                out.push(at, "claude", "agent.tool.end", "agent", p, Some(&task), Some(&run), None,
                    json!({"tool": tool, "operation_id": operation, "result": if *failed { "error" } else { "ok" }}));
                if *kind == ToolKind::Edit {
                    out.push(at, "claude", "artifact.change", "agent", p, Some(&task), Some(&run), None,
                        json!({"category": "source", "resource": format!("f{file}"), "lines_added": lines, "lines_removed": 0}));
                }
                if *kind == ToolKind::Check {
                    out.push(at, "claude", "test.result", "agent", p, Some(&task), Some(&run), None,
                        json!({"outcome": if *failed { "fail" } else { "pass" }, "tool": "cargo test", "target": format!("c{file}")}));
                }
            }
            Act::Check { target, pass } => out.push(at, "vscode", "test.result", "unknown", p, None, None, None,
                json!({"outcome": if *pass { "pass" } else { "fail" }, "tool": "cargo test", "target": format!("c{target}")})),
            // The recorder drops an editor heartbeat that comes while nobody has touched the computer for a minute.
            Act::Save { .. } | Act::Forged { .. } if idle_at(world, e.at).is_none_or(|s| s > 60) => {}
            Act::Save { file, .. } | Act::Forged { file } => out.push(at, "wakatime", "editor.heartbeat", "unknown", p, None, None, None,
                json!({"entity": format!("h{file}"), "write": true, "editor": "vscode"})),
            Act::Review { .. } => {}
        }
    }
    out.events.sort_by_key(|e| e.envelope.occurred_at_ms);
    out.events
}

/// `apps/browser-extension`: slices of at most 15 s while the page is in front, kept by the recorder when both the
/// page and the desktop had input during the slice.
fn previews(world: &World, out: &mut Out) {
    let mut from = None;
    let mut input = None;
    let mut came = 0;
    for i in 0..=world.secs.len() {
        let s = world.secs.get(i).filter(|s| s.front == Front::Preview);
        if let Some(start) = from.filter(|start| s.is_none() || i - start >= 15) {
            if input.is_some_and(|at| at >= start) {
                out.push(start as i64 * 1000, "browser", "human.activity.span", "human", Some(world.secs[start].project), None, None,
                    Some((i - start) as u64 * 1000), json!({"surface": "preview", "activity": "test"}));
            }
            from = None;
        }
        if let Some(s) = s {
            from.get_or_insert(i);
            if i > 0 && world.secs[i - 1].front != Front::Preview {
                came = i;
            }
            if heard(i - came, s.input) {
                input = Some(i);
            }
        }
    }
}

/// What the window check can tell: a page in a browser is a page in a browser.
fn works(front: Front) -> bool {
    matches!(front, Front::Terminal | Front::Editor | Front::Panel)
}

/// `observe::stay`: the recorder's own reports, each under the project last prompted in.
fn presence(world: &World, out: &mut Out) {
    let prompts: Vec<(i64, u8)> =
        world.events.iter().filter(|e| matches!(e.act, Act::Prompt { .. })).map(|e| (i64::from(e.at), e.project)).collect();
    let mut stay = composing::Stay::default();
    let mut seconds = composing::Seconds::default();
    for (i, s) in world.secs.iter().enumerate() {
        let works = works(s.front) && s.front != Front::Locked;
        seconds.push(works && s.input != Input::None);
        let input = works.then_some(s.input != Input::None && !seconds.held());
        for report in stay.step(i as i64, input) {
            let (from, to) = match report {
                composing::Report::Here { from, to } => (from, to),
                composing::Report::Left(at) | composing::Report::Back(at) => (at, at),
            };
            let before = prompts.partition_point(|(at, _)| *at <= from);
            let mut project = before.checked_sub(1).map(|i| prompts[i].1);
            let mut start = from;
            let turns = prompts[before..].iter().take_while(|(at, _)| *at <= to).map(|(at, p)| (*at, Some(*p)));
            for (end, next) in turns.chain([(to, None)]) {
                if next == project {
                    continue;
                }
                if project.is_some() && (end > start || from == to) {
                    match report {
                        composing::Report::Here { .. } => out.push(start * 1000, "presence", "human.activity.span", "human", project, None, None,
                            Some((end - start) as u64 * 1000), json!({"surface": "other", "activity": "other"})),
                        _ => out.push(start * 1000, "presence", "focus.sample", "unknown", project, None, None, None,
                            json!({"surface": "other", "focused": matches!(report, composing::Report::Back(_))})),
                    }
                }
                (start, project) = (end, next);
            }
        }
    }
}

pub fn ledger(events: &[Event], secs: u32, policy: &Policy) -> Ledger {
    compute(events, policy, START_MS + i64::from(secs + 60) * 1000)
}

pub fn spans(ledger: &Ledger) -> Vec<(i64, i64, u8)> {
    ledger
        .spans
        .iter()
        .map(|s| {
            let p = (s.project.as_u128() - 0xA000) as u8;
            (s.span.start - START_MS, s.span.end - START_MS, p)
        })
        .collect()
}

/// Where the wrong seconds come from: by rule for those invented, by window for those missed.
pub fn explain(world: &World, ledger: &Ledger, into: &mut BTreeMap<String, f64>) {
    let mut got = vec![false; world.secs.len()];
    for s in &ledger.spans {
        for i in (s.span.start - START_MS) / 1000..(s.span.end - START_MS) / 1000 {
            let Some(second) = world.secs.get(i as usize) else { continue };
            got[i as usize] = true;
            if second.truth == crate::world::Truth::Off {
                *into.entry(format!("invented {:?} {:?}", s.reason, second.front)).or_default() += 1.0;
            }
        }
    }
    for (s, _) in world.secs.iter().zip(&got).filter(|(s, got)| s.truth == crate::world::Truth::Work && !**got) {
        *into.entry(format!("missed {:?} {:?}", s.front, s.input)).or_default() += 1.0;
    }
}

pub struct Struggles {
    pub found: Vec<(i64, i64, u8)>,
    /// Counted time inside them, as `struggle_ms` adds it up.
    pub counted: Vec<(i64, i64)>,
}

pub fn struggles(events: &[Event], ledger: &Ledger) -> Struggles {
    let credit: Vec<(Uuid, Span, u32)> = ledger
        .spans
        .iter()
        .map(|s| (s.project, s.span, (s.credit_ms(s.span) * 1_000_000 / s.span.len().max(1)) as u32))
        .collect();
    let loops = problem_loops(events, &credit, &ledger.agent_wall, ledger.cutoff_ms);
    let mut counted: Vec<Span> = Vec::new();
    for l in loops.iter().filter(|l| l.your_attempts > 0) {
        let inside = Span::new(l.start_ms, l.end_ms);
        counted.extend(credit.iter().filter(|c| c.0 == l.project).filter_map(|c| c.1.clip(inside)));
    }
    let counted = union(counted);
    let ms: i64 = struggle_ms(&loops, &credit, Span::new(0, i64::MAX)).values().sum();
    assert!((ms - counted.iter().map(|s| s.len()).sum::<i64>()).abs() < 1000);
    let counted = counted.iter().map(|s| (s.start - START_MS, s.end - START_MS)).collect();
    let found = loops
        .iter()
        .filter(|l| l.your_attempts > 0)
        .map(|l| (l.start_ms - START_MS, l.end_ms - START_MS, (l.project.as_u128() - 0xA000) as u8))
        .collect();
    Struggles { found, counted }
}
