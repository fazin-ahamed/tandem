// SPDX-License-Identifier: AGPL-3.0-only
//! Hosts that expose execution boundaries without independently measured human input.
//! Do not pass these through prompt, tool, intervention, transcript or usage inference.
use super::{SILENT_RUN_MS, Store, end_run, from_subagent, open_run, start_run, task_id, text};
use anyhow::Result;
use serde_json::{Value, json};
use std::path::Path;

pub const SOURCES: &[&str] = &[
    "kiro-agent",
    "junie",
    "dsh",
    "trae-agent",
    "cascade",
    "crush",
    "vibe",
    "augment",
    "commandcode",
    "capy",
    "pi-durable",
    "roo",
];

enum Edge {
    Start,
    FirstTool,
    End(&'static str),
}

fn edge(source: &str, body: &Value) -> Option<Edge> {
    use Edge::*;
    let name = match source {
        "cascade" => text(body, "agent_action_name"),
        "crush" => text(body, "event").or_else(|| text(body, "hook_event_name")),
        _ => text(body, "hook_event_name"),
    }?;
    Some(match (source, name) {
        ("dsh" | "kiro-agent" | "junie" | "trae-agent", "UserPromptSubmit")
        | ("cascade", "pre_user_prompt")
        | ("crush", "TurnStart")
        | ("dsh" | "pi-durable" | "capy" | "roo", "start") => Start,
        // Vibe's "main" matcher selects the root, but 3.2 sends the
        // active profile name (e.g. "default") in the event itself.
        ("vibe", "pre_agent")
            if body["agent_name"] == "main"
                || body.get("parent_session_id") == Some(&Value::Null) =>
        {
            Start
        }
        ("vibe", "notification") => match text(body, "notification_type")? {
            "turn_completed" => End("completed"),
            "turn_failed" => End("failed"),
            _ => return None,
        },
        // Neither host documents a per-prompt hook.
        ("commandcode" | "augment", "PreToolUse") => FirstTool,
        ("augment", "Stop") => End(match text(body, "agent_stop_cause") {
            Some("end_turn") => "completed",
            _ => "unknown",
        }),
        ("dsh" | "commandcode" | "junie" | "kiro-agent" | "trae-agent", "Stop")
        | ("cascade", "post_cascade_response")
        | ("crush", "TurnEnd")
        | ("dsh" | "pi-durable" | "capy" | "roo", "stop") => End("completed"),
        ("crush" | "junie", "StopFailure") | ("dsh" | "pi-durable" | "roo", "failed") => {
            End("failed")
        }
        ("crush", "Interrupt")
        | ("dsh" | "pi-durable" | "roo", "unknown")
        | ("dsh" | "junie" | "crush" | "augment", "SessionEnd")
        | ("vibe", "session_end") => End("unknown"),
        _ => return None,
    })
}

pub fn record(store: &Store, source: &str, body: &Value, now: i64) -> Result<()> {
    if source == "roo" && store.meta("tool.roo")?.as_deref() == Some("disconnected") {
        return Ok(());
    }
    if from_subagent(body) || !body["parent_agent_id"].is_null() || store.paused()? {
        return Ok(());
    }
    let Some(edge) = edge(source, body) else {
        return Ok(());
    };
    let id = match source {
        "cascade" => text(body, "trajectory_id"),
        "augment" => text(body, "conversation_id"),
        _ => text(body, "session_id").or_else(|| text(body, "sessionId")),
    };
    let Some(id) = id.filter(|v| !v.trim().is_empty() && v.len() <= 256) else {
        return Ok(());
    };
    let folder = match source {
        // Global Junie hooks run in ~/.junie. The checkout is separate.
        // Only older payloads without project_path may use cwd.
        "junie" if body.get("project_path").is_some() => {
            text(body, "project_path").map(str::to_owned)
        }
        // Cascade runs user hooks in the workspace root and sends no cwd.
        "cascade" => std::env::current_dir()
            .ok()
            .and_then(|p| p.to_str().map(str::to_owned)),
        "augment" => body["workspace_roots"]
            .as_array()
            .filter(|a| a.len() == 1)
            .and_then(|a| a[0].as_str())
            .map(str::to_owned),
        _ => text(body, "cwd").map(str::to_owned),
    };
    let Some(folder) = folder.filter(|p| Path::new(p).is_absolute()) else {
        return Ok(());
    };
    // First discovery of a git root rotates the scope. Bind after discovery.
    let project = if matches!(edge, Edge::End(_)) {
        None
    } else {
        store.locate(&folder)?
    };
    let epoch = store.meta("review_epoch")?.unwrap_or_default();
    let task_of = |name: String| task_id(store, source, &name);
    let by_path = task_of(format!("{epoch}:{}:{folder}:{id}", folder.len()));
    let mut task = by_path.clone();
    // A turn can start under a link or a subfolder and end at the checkout's own path.
    if source == "junie" {
        let Some((project, checkout)) = store.checkout(&folder)? else {
            return Ok(());
        };
        task = task_of(json!(["v2", epoch, project.id, checkout, id]).to_string());
        // One that was open before this version is still known by its path.
        if matches!(edge, Edge::End(_))
            && open_run(store, &task)?.is_none()
            && open_run(store, &by_path)?.is_some()
        {
            task = by_path;
        }
    }
    let mut open = open_run(store, &task)?;
    if let Some(run) = &mut open {
        if now < run.seen {
            return Ok(());
        }
        if now - run.seen > SILENT_RUN_MS || matches!(edge, Edge::Start) {
            let last = run.seen;
            end_run(store, source, &task, run, "unknown", None, last)?;
        } else {
            if let Edge::End(status) = edge {
                end_run(store, source, &task, run, status, None, now)?;
            }
            return Ok(());
        }
    }
    if let Some((project, _)) = project {
        start_run(store, source, &task, &project.id, None, now, None)?;
    }
    Ok(())
}
