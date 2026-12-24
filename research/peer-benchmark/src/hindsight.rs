// SPDX-License-Identifier: AGPL-3.0-only
//! What Hindsight's daemon and editor extension would report about a world, in its own events, with every optional
//! field it can fill. Sources: `presence.rs` (a sample every 5 s, input written at most every 15 s), `editor.rs`
//! and `hook.rs` at the pinned revision.

use crate::world::{Act, Front, Input, START_MS, ToolKind, World};
use chrono::{DateTime, Utc};
use hindsight_core::attention::{AttentionConfig, credit};
use hindsight_core::{Event, EventKind, Source, rollup};

pub fn at(second: u32) -> DateTime<Utc> {
    DateTime::from_timestamp_millis(START_MS + i64::from(second) * 1000).expect("in range")
}

fn agent_app(front: Front) -> bool {
    matches!(front, Front::Terminal | Front::Editor | Front::Panel)
}

pub fn observe(world: &World) -> Vec<Event> {
    let mut out: Vec<Event> = Vec::new();
    let presence = |second: u32, kind, project: u8| {
        Event::new(at(second), Source::Daemon, kind).with_project(crate::kairos::project(project))
    };
    let (mut previous, mut returned) = (None, false);
    let (mut seen, mut pending, mut recorded): (Option<u32>, Option<u32>, Option<u32>) = (None, None, None);
    let mut last_input = None;
    for (i, s) in world.secs.iter().enumerate() {
        let i = i as u32;
        if s.input != Input::None {
            last_input = Some(i);
        }
        if i % 5 != 4 {
            continue;
        }
        let now = i + 1;
        let input = last_input.filter(|&t| now - t <= 20 && seen != Some(t));
        if input.is_some() {
            seen = input;
        }
        let here = agent_app(s.front);
        let before = previous.replace(here);
        if !here {
            if before == Some(true) {
                if let Some(t) = pending.take() {
                    out.push(presence(t, EventKind::UserActive, s.project));
                    recorded = Some(t);
                }
                out.push(presence(now, EventKind::FocusLost, s.project));
            }
            pending = None;
            continue;
        }
        returned |= before == Some(false);
        pending = input.or(pending);
        if let Some(t) = pending {
            if returned || recorded.is_none_or(|l| now - l >= 15) {
                out.push(presence(t, EventKind::UserActive, s.project));
                (recorded, pending, returned) = (Some(t), None, false);
            }
        }
    }
    for e in &world.events {
        let agent = |kind, session: &u32| {
            let mut event = Event::new(at(e.at), Source::ClaudeCode, kind).with_project(crate::kairos::project(e.project));
            event.meta.session_hash = Some(format!("s{session}"));
            event
        };
        let editor = |kind| Event::new(at(e.at), Source::Editor, kind).with_project(crate::kairos::project(e.project));
        out.push(match &e.act {
            Act::Prompt { session, words, text, pasted } => {
                let mut event = agent(EventKind::PromptSubmitted, session);
                event.meta.text_len = Some(words * 11 / 2);
                event.meta.typed_permille = Some(if *pasted { 0 } else { 1000 });
                event.meta.content_hash = Some(format!("{text:x}"));
                event
            }
            Act::RunStart { session } => agent(EventKind::AgentRunStarted, session),
            Act::RunEnd { session, words } => {
                let mut event = agent(EventKind::AgentRunFinished, session);
                event.meta.reply_len = Some(words * 6);
                event
            }
            Act::Tool { session, kind, secs, failed, file, lines, .. } => {
                let mut event = agent(EventKind::ToolUsed, session);
                let name = match kind {
                    ToolKind::Edit => "Edit",
                    ToolKind::Read => "Read",
                    ToolKind::Shell | ToolKind::Check => "Bash",
                };
                event.meta.tool_name = Some(name.into());
                event.meta.duration_ms = Some(u64::from(*secs) * 1000);
                event.meta.tool_failed = failed.then_some(true);
                if *kind == ToolKind::Edit {
                    event.meta.entity_hash = Some(format!("f{file}"));
                    event.meta.lines_added = Some(*lines);
                }
                event
            }
            // The extension sends what was typed, not that it was saved.
            Act::Save { .. } => continue,
            Act::Forged { file } => {
                let mut event = editor(EventKind::EditorActivity);
                event.meta.entity_hash = Some(format!("h{file}"));
                event
            }
            Act::Review { file } => {
                // Said once it had been on screen for fifteen seconds.
                let shown = world.secs[..e.at as usize].iter().rev().take_while(|s| s.front == Front::Editor).count() as u32;
                if shown < 15 {
                    continue;
                }
                let mut event = editor(EventKind::DiffReviewed);
                event.ts = at(e.at - shown + 15);
                event.meta.entity_hash = Some(format!("f{file}"));
                event
            }
            Act::Check { .. } => continue,
        });
    }
    edits(world, &mut out);
    out.sort_by_key(|e| e.ts);
    out
}

/// Typing in the editor is reported every fifteen seconds while it goes on.
fn edits(world: &World, out: &mut Vec<Event>) {
    for (i, chunk) in world.secs.chunks(15).enumerate() {
        let keys = chunk.iter().filter(|s| s.front == Front::Editor && s.input == Input::Key).count() as u32;
        if keys == 0 {
            continue;
        }
        let end = i as u32 * 15 + chunk.len() as u32;
        let mut event = Event::new(at(end), Source::Editor, EventKind::EditorActivity)
            .with_project(crate::kairos::project(chunk[0].project));
        event.meta.text_len = Some(keys * 3);
        event.meta.typed_permille = Some(1000);
        out.push(event);
    }
}

pub fn score(events: &[Event], secs: u32) -> Vec<(i64, i64, u8)> {
    credit(events, &AttentionConfig::default(), at(secs + 60))
        .into_iter()
        .map(|c| {
            let project = c.project.as_deref().and_then(|p| p[1..].parse().ok()).unwrap_or(0);
            (c.start.timestamp_millis() - START_MS, c.end.timestamp_millis() - START_MS, project)
        })
        .collect()
}

/// Its count of failures you steered the agent through.
pub fn struggles(events: &[Event], secs: u32) -> u64 {
    let end = at(secs + 60);
    rollup::compute(events, &AttentionConfig::default(), at(0), end, end, "2026-12-21").fix_loops
}
