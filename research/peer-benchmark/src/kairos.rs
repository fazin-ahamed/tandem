// SPDX-License-Identifier: AGPL-3.0-only
//! What Kairos's recorder would report about a world, in its own events. It knows the project of every window, has
//! input to the second and gets the editor's heartbeats: its best case. Sources: `crates/agent/src/recorder.rs`,
//! `platform/linux/presence.rs` (idle after 60 s) and `wakatime.rs` at the pinned revision.

use crate::world::{Act, Front, Input, START_MS, ToolKind, World};
use kairos_core::credit::credit_v16;
use kairos_core::event::{Class, Event, Kind};

const IDLE_AFTER: u32 = 60;

pub fn project(p: u8) -> Option<String> {
    Some(format!("p{p}"))
}

pub fn observe(world: &World) -> Vec<Event> {
    let t0 = START_MS as f64 / 1000.0;
    let ts = |s: u32| t0 + f64::from(s);
    let mut out = Vec::new();
    let mut shown = None;
    let (mut last_input, mut idle, mut next) = (0u32, false, 60u32);
    let mut locked = false;
    for (i, s) in world.secs.iter().enumerate() {
        let i = i as u32;
        let window = match s.front {
            Front::Terminal => (Class::AgentTerminal, project(s.project)),
            Front::Editor | Front::Panel => (Class::Editor, project(s.project)),
            Front::Preview => (Class::Testing, project(s.project)),
            Front::Other | Front::Locked => (Class::Other, None),
        };
        if shown.as_ref() != Some(&window) {
            let (class, project) = window.clone();
            out.push(Event::new(ts(i), project, Kind::Focus { class, app: None, testing: None }));
            shown = Some(window);
        }
        if locked != (s.front == Front::Locked) {
            locked = !locked;
            out.push(Event::new(ts(i), None, Kind::Screen { locked }));
        }
        if s.input != Input::None {
            last_input = i;
            if idle {
                // Coming back starts the minute over. Nothing is written until it is up.
                idle = false;
                next = i + 60;
            }
        }
        if !idle && i - last_input >= IDLE_AFTER {
            idle = true;
            out.push(Event::new(ts(i), None, Kind::Idle {}));
        }
        if !idle && i + 1 >= next {
            out.push(present(world, t0, i + 1));
            next = i + 61;
        }
    }
    let named = |mut e: Event| {
        e.harness = Some("claude-code".into());
        e
    };
    let mut tools = (0, std::collections::BTreeSet::new());
    for e in &world.events {
        let (at, p) = (ts(e.at), project(e.project));
        let session = |s: &u32| format!("s{s}");
        match &e.act {
            Act::Prompt { session: s, words, text, pasted } => out.push(named(Event::new(at, p, Kind::Prompt {
                words: *words as usize, pasted: *pasted, model: None, session: session(s), shape: None, version: None,
                via: None, permissions: None, text_hash: Some(format!("{text:x}")), sent: None,
            }))),
            Act::RunStart { session: s } => out.push(named(Event::new(at, p, Kind::AgentStart { session: session(s) }))),
            Act::RunEnd { session: s, words } => {
                let (count, files) = std::mem::take(&mut tools);
                out.push(named(Event::new(at, p, Kind::ReplyDone {
                    session: session(s), reply_words: *words as usize, tools: count, files_changed: files.len(), model: None,
                })));
            }
            Act::Tool { session: s, kind, file, lines, .. } => {
                tools.0 += 1;
                if *kind == ToolKind::Edit {
                    tools.1.insert(*file);
                    out.push(named(Event::new(at, p, Kind::AgentEdit {
                        session: session(s), path: format!("f{file}"), added: *lines, removed: 0,
                    })));
                }
            }
            Act::Save { file, chars } => out.push(Event::new(at, p, heartbeat(at, *file, Some(i64::from(*chars / 30 + 1))))),
            Act::Forged { file } => out.push(Event::new(at, p, heartbeat(at, *file, Some(3)))),
            Act::Review { .. } | Act::Check { .. } => {}
        }
    }
    out.sort_by(|a, b| a.ts.total_cmp(&b.ts));
    out
}

fn heartbeat(at: f64, file: u32, human_lines: Option<i64>) -> Kind {
    Kind::Heartbeat {
        at, editor: Some("vscode".into()), language: Some("Rust".into()), category: None, path: Some(format!("h{file}")),
        write: true, ai_lines: None, human_lines, cursor: None,
    }
}

/// The minute ending at second `end`, one bit for each second with input.
fn present(world: &World, t0: f64, end: u32) -> Event {
    let (mut input, mut keys) = (0u64, 0u64);
    for i in 0..60u32 {
        let Some(at) = (end + i).checked_sub(60) else { continue };
        match world.secs.get(at as usize).map(|s| s.input) {
            Some(Input::Key) => {
                input |= 1 << i;
                keys |= 1 << i;
            }
            Some(Input::Mouse) => input |= 1 << i,
            _ => {}
        }
    }
    Event::new(t0 + f64::from(end), None, Kind::Present {
        input: Some(format!("{input:015x}")), keys: Some(format!("{keys:015x}")), injected: None,
    })
}

pub fn score(events: &[Event]) -> Vec<(i64, i64, u8)> {
    credit_v16(events)
        .into_iter()
        .map(|c| {
            let project = c.project.as_deref().and_then(|p| p[1..].parse().ok()).unwrap_or(0);
            ((c.start * 1000.0) as i64 - START_MS, (c.end * 1000.0) as i64 - START_MS, project)
        })
        .collect()
}
