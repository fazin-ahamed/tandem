// SPDX-License-Identifier: AGPL-3.0-only
//! Turns what other harnesses send into the one shape the observer reads, and says which harness really sent it.
//!
//! Grok Build, Devin and fx also run Claude Code's hooks, so a report to `hook claude` may not come from Claude
//! Code. Counting it there would credit the wrong tool.

use crate::observe;
use crate::store::Store;
use anyhow::Result;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

fn variable(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// Whether the harness has Tandem's own hooks, so the copy it runs out of Claude Code's settings is a second report.
fn has_own_hooks(home: &Path, source: &str) -> bool {
    let folder = |name: &str, default: &str| {
        variable(name)
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(default))
    };
    let file = match source {
        "grok" => folder("GROK_HOME", ".grok").join("hooks/tandem.json"),
        "devin" if cfg!(windows) => folder("APPDATA", "AppData/Roaming").join("devin/config.json"),
        "devin" => folder("XDG_CONFIG_HOME", ".config").join("devin/config.json"),
        "fx" => home.join(".fx/hooks.json"),
        "trae-agent" => {
            return [".trae/hooks.json", ".trae-cn/hooks.json"].iter().any(|p| {
                std::fs::read_to_string(home.join(p))
                    .is_ok_and(|s| s.contains("hook trae-agent --managed"))
            });
        }
        "cursor" => home.join(".cursor/hooks.json"),
        "coco" => folder("SNOWFLAKE_HOME", ".snowflake").join("cortex/hooks.json"),
        _ => return false,
    };
    std::fs::read_to_string(file).is_ok_and(|t| t.contains(&format!("hook {source} --managed")))
}

/// The harness that sent a report made to `source`. `None` means another of Tandem's hooks already reports it.
fn sender(source: &str, payload: &Value, home: &Path) -> Option<String> {
    let text = |key: &str| payload.get(key).and_then(Value::as_str).unwrap_or_default();
    let found = match source {
        // Cursor can run Claude Code's hooks too, and says so in what it sends.
        "claude" if payload.get("cursor_version").is_some() => {
            return (!has_own_hooks(home, "cursor")).then(|| source.to_owned());
        }
        "claude" if variable("TRAE_PROJECT_DIR").is_some() => "trae-agent",
        "claude" if variable("GROK_HOOK_EVENT").is_some() => "grok",
        "claude" if variable("DEVIN_PROJECT_DIR").is_some() => "devin",
        // CoCo also loads Claude Code's user settings, and sets this for every hook it runs.
        "claude" if variable("CORTEX_PROJECT_DIR").is_some() => "coco",
        "claude" if payload.get("fx_surface").is_some() => "fx",
        // VS Code's agent reads the same hook folder as Copilot CLI.
        "copilot" if text("transcript_path").contains("workspaceStorage") => {
            return Some("vscode-copilot".to_owned());
        }
        _ => return Some(source.to_owned()),
    };
    (!has_own_hooks(home, found)).then(|| found.to_owned())
}

/// Copies `from` to `to` when `to` is missing.
fn alias(object: &mut Map<String, Value>, to: &str, from: &str) {
    if !object.contains_key(to)
        && let Some(value) = object.get(from).cloned()
    {
        object.insert(to.to_owned(), value);
    }
}

/// Antigravity names its moments after the model call, not after you. Returns false when there is nothing to record.
fn antigravity(object: &mut Map<String, Value>, store: &Store) -> Result<bool> {
    alias(object, "hook_event_name", "hookEventName");
    alias(object, "session_id", "conversationId");
    if !object.contains_key("cwd")
        && let Some(first) = object.get("workspacePaths").and_then(|p| p.get(0)).cloned()
    {
        object.insert("cwd".into(), first);
    }
    let text = |key: &str| object.get(key).and_then(Value::as_str).unwrap_or_default();
    let renamed = match text("hook_event_name") {
        // The model is called many times a turn. Only the call that opens a run follows your prompt.
        "PreInvocation" => {
            if observe::running(store, "antigravity", text("session_id"))? {
                return Ok(false);
            }
            alias(object, "prompt", "lastUserInput");
            "UserPromptSubmit"
        }
        "Stop" if object.get("fullyIdle") == Some(&Value::Bool(false)) => return Ok(false),
        "Stop" => match text("terminationReason") {
            "USER_CANCELED" => "Interrupt",
            "ERROR" => "StopFailure",
            _ => "Stop",
        },
        "PostToolUse" => {
            let call = object.get("toolCall").cloned().unwrap_or_default();
            let failed = !text("error").is_empty();
            if let Some(name) = call.get("name") {
                object.insert("tool_name".into(), name.clone());
            }
            if let Some(args) = call.get("args") {
                object.insert("tool_input".into(), args.clone());
            }
            if failed {
                "PostToolUseFailure"
            } else {
                "PostToolUse"
            }
        }
        _ => return Ok(false),
    };
    object.insert("hook_event_name".into(), renamed.into());
    Ok(true)
}

/// The report as the observer reads it, with the harness that sent it. `None` means there is nothing to record.
pub fn canonical(
    store: &Store,
    home: &Path,
    source: &str,
    mut payload: Value,
) -> Result<Option<(String, Value)>> {
    let Some(source) = sender(source, &payload, home) else {
        return Ok(None);
    };
    // These already send the shape the observer was written for.
    if matches!(source.as_str(), "claude" | "codex" | "cursor") {
        return Ok(Some((source, payload)));
    }
    let Some(object) = payload.as_object_mut() else {
        return Ok(Some((source, payload)));
    };
    match source.as_str() {
        "grok" => {
            alias(object, "session_id", "sessionId");
            alias(object, "tool_name", "toolName");
            alias(object, "tool_input", "toolInput");
            alias(object, "agent_id", "subagentType");
        }
        "trae-agent" if !object.contains_key("cwd") => {
            if let Some(folder) = variable("TRAE_PROJECT_DIR") {
                object.insert("cwd".into(), folder.into());
            }
        }
        "devin" if !object.contains_key("cwd") => {
            if let Some(folder) = variable("DEVIN_PROJECT_DIR") {
                object.insert("cwd".into(), folder.into());
            }
        }
        "antigravity" if !antigravity(object, store)? => return Ok(None),
        _ => {}
    }
    // Token counts are read from Claude Code's and Codex's transcripts. Another harness's file isn't opened.
    if matches!(
        source.as_str(),
        "grok" | "devin" | "fx" | "kimi" | "qoder" | "dsh" | "coco"
    ) {
        object.remove("transcript_path");
    }
    if let Some(input) = object.get_mut("tool_input").and_then(Value::as_object_mut) {
        for name in ["path", "Path", "AbsolutePath"] {
            alias(input, "file_path", name);
        }
        alias(input, "command", "CommandLine");
    }
    Ok(Some((source, payload)))
}
