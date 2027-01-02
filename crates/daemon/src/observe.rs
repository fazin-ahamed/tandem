// SPDX-License-Identifier: AGPL-3.0-only
//! Turns what tools report into events. Prompts, replies, commands, file contents and paths are read here, if at
//! all, and only the fields of event envelope v1 are kept.

mod machine;
mod receiver;
pub use receiver::deliver;

use crate::checks::{self, Category};
use crate::composing::{Report, composition_ms};
use crate::features::{self, Links};
use crate::idle::Reading;
use crate::store::{Draft, Project, RETENTION_MS, Store};
use crate::usage;
use anyhow::Result;
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};
use std::path::Path;
use tandem_events::{Actor, ActorBasis};

/// Messages a harness injects on its own. Nobody typed them, so they aren't your turn.
const AUTOMATED: [&str; 6] = [
    "<task-notification>",
    "<bash-notification>",
    "<cross-session-message",
    "<teammate-message",
    "<<autonomous-loop",
    "[SYSTEM NOTIFICATION",
];
/// Loops and scheduled tasks send the same words again and again, with nothing to mark them. Repeating a request is
/// also ordinary work, so from the third identical prompt in a session the words alone prove neither: it counts as
/// yours only when the desktop shows recent input, and is otherwise kept with no author and no time.
const TYPED_REPEATS: i64 = 2;
/// A prompt that arrives after this long without keyboard or mouse input was sent by software.
const PROMPT_IDLE_MS: i64 = 60_000;
/// A focused editor with input this recent shows you are there. Scrolling needs input as it happens.
const PRESENT_IDLE_MS: i64 = 30_000;
const SCROLL_IDLE_MS: i64 = 2_000;
/// A command that finished while nobody had touched the computer for a minute has no clear author.
fn unattended(idle: Option<Reading>) -> bool {
    idle.is_some_and(|r| r.idle_ms > PROMPT_IDLE_MS)
}
fn editor_source(idle: Option<Reading>) -> &'static str {
    if unattended(idle) {
        "vscode-unclear"
    } else {
        "vscode"
    }
}
/// An open run that has said nothing for this long ended without telling us, for example after an interrupt.
const SILENT_RUN_MS: i64 = 15 * 60_000;
/// Your editor activity on a file counts toward the agent task that changed it for this long.
const LINK_MS: i64 = 86_400_000;
/// A keypress or click shows you were there for at least this moment.
const INTERACTION_MS: i64 = 1_000;
/// The editor reports typing every five seconds. Typing elsewhere before that isn't this file's.
const LONGEST_TYPING_SECS: u32 = tandem_events::EDITOR_TYPING_MS / 1000;
/// A focus sample stays valid for 30 s, and the editor reports every 10 s.
const FOCUS_EVERY_MS: i64 = 20_000;
const CLOCK_TOLERANCE_MS: i64 = 120_000;
/// An aborted tool counts as your interruption only with input this recent, placed at the input's own time.
const INTERRUPT_IDLE_MS: i64 = 5_000;
/// Permission modes in which a person decides each prompt. In the others a classifier or a fixed policy does.
const DECIDED_BY_YOU: [&str; 2] = ["default", "acceptEdits"];
/// A tool result Cursor returns as JSON text, read for its exit code alone. Longer than this is left unparsed.
const CHECK_OUTPUT_BYTES: usize = 1 << 20;

/// Harnesses that report through hooks, with their own names for "your prompt" and "the agent finished".
const HOOKED: [&str; 16] = [
    "claude",
    "codex",
    "copilot",
    "droid",
    "qwen",
    "cursor",
    "gemini",
    "hermes",
    "qoder",
    "kimi",
    "grok",
    "devin",
    "antigravity",
    "fx",
    "coco",
    "vscode-copilot",
];
/// These report through a small Tandem plugin, which sends the moments separately.
const PLUGINS: [&str; 6] = ["pi", "omp", "opencode", "kilo", "amp", "cline"];

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    /// Your prompt.
    Prompt,
    /// The agent started, reported by a plugin after your prompt.
    Start,
    Stop,
    Interrupted,
    /// The turn ended on an API error.
    Failed,
    ToolStart,
    ToolOk,
    ToolFailed,
    /// The harness is waiting for you to allow something.
    Waiting,
    /// A file the agent changed, reported on its own rather than as part of a tool call.
    FileChange,
}

fn phase(source: &str, name: &str) -> Option<Phase> {
    use Phase::*;
    // Harnesses that use Claude Code's event names, or are turned into them by `harness.rs`.
    let claude_shaped = matches!(
        source,
        "claude"
            | "codex"
            | "copilot"
            | "vscode-copilot"
            | "droid"
            | "qwen"
            | "qoder"
            | "kimi"
            | "grok"
            | "devin"
            | "antigravity"
            | "fx"
            | "coco"
    );

    Some(match (source, name) {
        (_, "UserPromptSubmit") if claude_shaped => Prompt,
        (_, "Stop" | "SessionEnd") if claude_shaped => Stop,
        ("codex" | "kimi" | "antigravity", "Interrupt") => Interrupted,
        ("claude" | "qwen" | "kimi" | "grok" | "fx" | "antigravity", "StopFailure") => Failed,
        (_, "PreToolUse") if claude_shaped => ToolStart,
        (_, "PostToolUse") if claude_shaped => ToolOk,
        (_, "PostToolUseFailure") if claude_shaped && source != "codex" => ToolFailed,
        (_, "PermissionRequest") if claude_shaped => Waiting,
        ("cursor", "beforeSubmitPrompt") => Prompt,
        // Cursor reports a call once, when it has ended, and edits as their own event.
        ("cursor", "postToolUse") => ToolOk,
        ("cursor", "postToolUseFailure") => ToolFailed,
        ("cursor", "afterFileEdit") => FileChange,
        ("cursor", "stop" | "sessionEnd") => Stop,
        ("gemini", "BeforeTool") => ToolStart,
        ("gemini", "AfterTool") => ToolOk,
        ("gemini", "BeforeAgent") => Prompt,
        ("gemini", "AfterAgent" | "SessionEnd") => Stop,
        ("hermes", "pre_llm_call") => Start,
        ("hermes", "post_llm_call" | "on_session_end") => Stop,
        _ => return None,
    })
}

/// The phase of a report. Some harnesses say how a run ended in the payload of the event that closes it, not with a
/// name of its own.
fn phase_of(source: &str, payload: &Value) -> Option<Phase> {
    let found = phase(source, text(payload, "hook_event_name")?)?;
    if source == "gemini" && found == Phase::ToolOk && !payload["tool_response"]["error"].is_null()
    {
        return Some(Phase::ToolFailed);
    }
    if found != Phase::Stop || source != "cursor" {
        return Some(found);
    }
    Some(
        match text(payload, "status").or_else(|| text(payload, "reason")) {
            Some("aborted") => Phase::Interrupted,
            Some("error") => Phase::Failed,
            _ => Phase::Stop,
        },
    )
}

/// The session a report belongs to. Cursor names each turn a generation and each chat a conversation; the
/// conversation is the task, so the generation is only the fallback.
fn session_of<'a>(source: &str, payload: &'a Value) -> Option<&'a str> {
    if source == "cursor" {
        return text(payload, "conversation_id").or_else(|| text(payload, "generation_id"));
    }
    text(payload, "session_id")
}

fn harness(source: &str) -> &str {
    match source {
        "claude" => "claude-code",
        "copilot" => "copilot-cli",
        "kimi" => "kimi-code",
        "grok" => "grok-build",
        "dsh" => "deepseek-harness",
        "coco" => "snowflake-coco",
        "gemini" => "gemini-cli",
        other => other,
    }
}

struct Run {
    id: String,
    project: String,
    waiting: bool,
    seen: i64,
    /// The permission prompt the run is waiting on, if a person decides it: when it appeared, and which tool call.
    asked: Option<(i64, String)>,
}

fn task_id(store: &Store, source: &str, session: &str) -> String {
    format!("t-{}", store.hash("task", &format!("{source}:{session}")))
}

fn turn_id(store: &Store, task: &str, id: uuid::Uuid) -> String {
    format!(
        "r-{}",
        store.hash("adapter-generation", &format!("{task}:{id}"))
    )
}

/// Whether this session has a run that reported recently enough to still be going.
pub fn running(store: &Store, source: &str, session: &str) -> rusqlite::Result<bool> {
    let task = task_id(store, source, session);
    Ok(open_run(store, &task)?.is_some_and(|run| crate::now_ms() - run.seen <= SILENT_RUN_MS))
}

fn open_run(store: &Store, task: &str) -> rusqlite::Result<Option<Run>> {
    store
        .db
        .query_row(
            "SELECT run, project, waiting, seen_ms, asked_ms, asked_op FROM sessions WHERE task = ?1",
            [task],
            |r| {
                let asked: Option<i64> = r.get(4)?;
                let op: Option<String> = r.get(5)?;
                Ok(Run {
                    id: r.get(0)?,
                    project: r.get(1)?,
                    waiting: r.get(2)?,
                    seen: r.get(3)?,
                    asked: asked.zip(op),
                })
            },
        )
        .optional()
}

/// An agent's own event within a run.
fn agent<'a>(
    source: &'a str,
    event_type: &'static str,
    task: &'a str,
    run: &'a Run,
    at: i64,
    payload: Value,
) -> Draft<'a> {
    let mut draft = Draft::new(source, event_type, Actor::Agent, at);
    draft.project = Some(&run.project);
    draft.task = Some(task);
    draft.run = Some(&run.id);
    draft.payload = payload;
    draft
}

fn end_wait(store: &Store, source: &str, task: &str, run: &mut Run, at: i64) -> Result<()> {
    if run.waiting {
        run.waiting = false;
        run.asked = None;
        store.append(agent(source, "agent.wait.end", task, run, at, json!({})))?;
        store.db.execute(
            "UPDATE sessions SET waiting = 0, asked_ms = NULL, asked_op = NULL WHERE task = ?1",
            [task],
        )?;
    }
    Ok(())
}

fn end_run(
    store: &Store,
    source: &str,
    task: &str,
    run: &mut Run,
    status: &str,
    reply_words: Option<usize>,
    at: i64,
) -> Result<()> {
    end_wait(store, source, task, run, at)?;
    let mut payload = json!({ "status": status });
    if let Some((input, output)) = usage::take(store, task)? {
        payload["input_tokens"] = json!(input);
        payload["output_tokens"] = json!(output);
    }
    // Only the length: it caps the estimate of the time you spend reading the reply.
    if let Some(words) = reply_words {
        payload["visible_words"] = json!(words.min(u32::MAX as usize));
    }
    store.append(agent(source, "agent.run.end", task, run, at, payload))?;
    store
        .db
        .execute("DELETE FROM sessions WHERE task = ?1", [task])?;
    Ok(())
}

fn start_run(
    store: &Store,
    source: &str,
    task: &str,
    project: &str,
    model: Option<&str>,
    at: i64,
    turn: Option<String>,
) -> Result<Run> {
    let run = Run {
        id: turn.unwrap_or_else(|| format!("r-{}", uuid::Uuid::new_v4().simple())),
        project: project.to_owned(),
        waiting: false,
        seen: at,
        asked: None,
    };
    let mut payload = json!({ "harness": harness(source) });
    if let Some(model) = model.and_then(tandem_events::Label::new) {
        payload["model"] = json!(model);
    }
    store.append(agent(source, "agent.run.start", task, &run, at, payload))?;
    store.db.execute(
        "INSERT OR REPLACE INTO sessions (task, run, project, waiting, seen_ms) VALUES (?1, ?2, ?3, 0, ?4)",
        params![task, run.id, run.project, at],
    )?;
    Ok(run)
}

fn text<'a>(payload: &'a Value, key: &str) -> Option<&'a str> {
    payload.get(key)?.as_str()
}

fn from_subagent(payload: &Value) -> bool {
    let set = |v: Option<&Value>| v.is_some_and(|v| v.as_str().is_some_and(|s| !s.is_empty()));
    set(payload.get("agent_id"))
        || set(payload.get("parent_session_id"))
        || set(payload
            .get("extra")
            .and_then(|e| e.get("parent_session_id")))
}

/// What a tool of one of the hooked harnesses does. Names are those the harnesses document; anything else, an MCP
/// tool or a function tool of their own, is "other".
fn tool_category(name: &str) -> &'static str {
    match name {
        "Edit" | "Write" | "replace" | "Create" | "MultiEdit" | "NotebookEdit" | "Delete"
        | "apply_patch" | "edit" | "write" | "edit_file" | "write_file" | "create_file"
        | "search_replace" => "edit",
        "Read" | "NotebookRead" | "read" | "read_file" => "read",
        "Grep" | "Glob" | "LS" | "grep" | "glob" | "list_dir" => "search",
        "Bash"
        | "run_shell_command"
        | "Execute"
        | "Shell"
        | "bash"
        | "shell"
        | "exec"
        | "run_command"
        | "run_terminal_command"
        | "run_in_terminal" => "shell",
        "WebFetch" | "WebSearch" | "web_fetch" | "web_search" => "web",
        "Task" | "Agent" | "spawn_agent" | "spawn_subagent" | "run_subagent" => "subagent",
        _ => "other",
    }
}

// Never send a raw extension. It can be a private identifier.
fn language(path: &Path) -> Option<&'static str> {
    Some(
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "rs" => "Rust",
            "ts" | "tsx" | "mts" | "cts" => "TypeScript",
            "js" | "jsx" | "mjs" | "cjs" => "JavaScript",
            "py" | "pyw" => "Python",
            "java" => "Java",
            "go" => "Go",
            "c" | "h" => "C",
            "cc" | "cpp" | "hpp" | "cxx" => "C++",
            "cs" => "C#",
            "kt" | "kts" => "Kotlin",
            "swift" => "Swift",
            "php" => "PHP",
            "rb" => "Ruby",
            "sh" | "bash" | "zsh" => "Shell",
            "html" => "HTML",
            "css" | "scss" => "CSS",
            "sql" => "SQL",
            "svelte" => "Svelte",
            "vue" => "Vue",
            "lua" => "Lua",
            "dart" => "Dart",
            "zig" => "Zig",
            "ex" | "exs" => "Elixir",
            "scala" => "Scala",
            "json" => "JSON",
            "yaml" | "yml" => "YAML",
            "md" | "mdx" => "Markdown",
            "toml" => "TOML",
            _ => return None,
        },
    )
}

fn file_category(inside: &Path) -> &'static str {
    let name = inside
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let in_tests = inside
        .components()
        .any(|c| matches!(c.as_os_str().to_str(), Some("test" | "tests" | "__tests__")));
    let extension = name.rsplit_once('.').map_or("", |(_, e)| e);
    match extension {
        "md" | "mdx" | "rst" | "txt" | "adoc" => "docs",
        "json" | "toml" | "yaml" | "yml" | "ini" | "cfg" | "lock" | "xml" => "config",
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "ico" | "mp4" | "mp3" | "wav"
        | "woff" | "woff2" => "asset",
        "fig" | "sketch" | "psd" => "design",
        "rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "mjs" | "cjs" | "go" | "java" | "kt" | "c"
        | "h" | "cpp" | "hpp" | "cs" | "rb" | "php" | "swift" | "scala" | "sh" | "svelte"
        | "vue" | "html" | "css" | "scss" | "sql" | "zig" | "lua" | "ex" | "exs" | "dart" => {
            if in_tests
                || name.starts_with("test_")
                || name.contains(".test.")
                || name.contains(".spec.")
                || name
                    .rsplit_once('.')
                    .is_some_and(|(stem, _)| stem.ends_with("_test"))
            {
                "test"
            } else {
                "source"
            }
        }
        _ => "other",
    }
}

/// The same file in the same project has the same ID, in any worktree.
pub(crate) fn resource(store: &Store, project: &Project, inside: &Path) -> String {
    store.hash(
        "resource",
        &format!("{}\0{}", project.id, inside.to_string_lossy()),
    )
}

/// Appends a test, build or lint result, if the command was one.
fn check(
    store: &Store,
    source: &str,
    mut found: checks::Check,
    cwd: Option<&str>,
    project: &str,
    task: Option<&str>,
    run: Option<&str>,
    actor: Actor,
    at: i64,
) -> Result<()> {
    let event_type = match found.category {
        Category::Test => "test.result",
        Category::Build | Category::Lint => "build.result",
    };
    if let Some(folder) = cwd
        && let Some(root) = store.root_of(folder)?
        && let Some(package) = checks::package(&found, Path::new(folder), &root)
    {
        found.id = format!("{}\0{package}", found.id);
        found.broad = false;
    }
    let mut draft = Draft::new(source, event_type, actor, at);
    draft.project = Some(project);
    draft.task = task;
    draft.run = run;
    draft.payload = json!({
        "outcome": format!("{:?}", found.outcome).to_lowercase(),
        "tool": found.tool,
        "target": store.hash("check", &found.id),
        "broad": found.broad,
    });
    if let Some(task) = task {
        if let Some(cwd) = cwd {
            // A tool can run in another repository in the same chat. Never
            // attach that outcome to the prompt's project or its revisions.
            let Some((actual, key)) = store.checkout(cwd)? else {
                return Ok(());
            };
            if actual.id != project {
                return Ok(());
            }
            draft.checkout = Some(key);
        }
        let (revisions, omitted) = revisions_of(store, task, draft.checkout.as_deref());
        if !revisions.is_empty() {
            draft.payload["revisions"] = json!(revisions);
        }
        // The list is cut at eight, and a check that left files out says how many.
        if omitted > 0 {
            draft.payload["omitted_revisions"] = json!(omitted);
        }
    }
    store.append(draft)
}

/// Ends a tool call that is about to wait for your permission. If you deny it, no other end is ever reported, and
/// it would look as if it ran until the agent stopped. If you allow it, the wait covers the time it then takes.
fn close_asking(
    store: &Store,
    source: &str,
    task: &str,
    run: &Run,
    signature: &str,
    at: i64,
) -> Result<()> {
    let started: Option<String> = store
        .db
        .query_row(
            "SELECT body FROM events WHERE event_type = 'agent.tool.start' AND instr(body, ?1) > 0
             ORDER BY seq DESC LIMIT 1",
            [signature],
            |r| r.get(0),
        )
        .optional()?;
    let Some(started) = started else {
        return Ok(());
    };
    let mut payload = serde_json::from_str::<Value>(&started)?["payload"].take();
    if let Some(fields) = payload.as_object_mut() {
        fields.remove("signature");
        fields.insert("result".into(), json!("unknown"));
    }
    store.append(agent(source, "agent.tool.end", task, run, at, payload))
}

/// Lines an edit tool added and removed, from the patch Claude Code reports, or a new file's length. Only the
/// counts leave this function.
fn line_counts(payload: &Value) -> Option<(u32, u32)> {
    let response = payload.get("tool_response")?;
    let patch = response.get("structuredPatch").and_then(Value::as_array);
    if let Some(hunks) = patch.filter(|p| !p.is_empty()) {
        let lines = hunks
            .iter()
            .filter_map(|h| h.get("lines").and_then(Value::as_array))
            .flatten()
            .filter_map(Value::as_str);
        let (mut added, mut removed) = (0u32, 0u32);
        for line in lines {
            if line.starts_with('+') {
                added = added.saturating_add(1);
            } else if line.starts_with('-') {
                removed = removed.saturating_add(1);
            }
        }
        return Some((added, removed));
    }
    if response.get("type").and_then(Value::as_str) != Some("create") {
        return None;
    }
    let content = payload.get("tool_input")?.get("content")?.as_str()?;
    Some((
        u32::try_from(content.lines().count()).unwrap_or(u32::MAX),
        0,
    ))
}

/// Files an edit tool changed, as this harness names them. Claude Code and Cursor give a path; an `apply_patch`
/// call carries a patch, whose file headers are the only part read.
fn edited_files(payload: &Value) -> Vec<String> {
    let input = payload.get("tool_input");
    if let Some(file) = input
        .and_then(|i| i.get("file_path").or_else(|| i.get("notebook_path")))
        .and_then(Value::as_str)
    {
        return vec![file.to_owned()];
    }
    if text(payload, "tool_name") == Some("apply_patch") {
        return input
            .and_then(|i| i.get("command"))
            .and_then(Value::as_str)
            .map_or(Vec::new(), |patch| patch_files(patch, text(payload, "cwd")));
    }
    Vec::new()
}

/// The paths named by an `apply_patch` patch, whose grammar is published by OpenAI: every hunk opens with one of
/// these headers and a filename. Nothing else in the patch is read, and a path is used only as a hashed resource.
/// Codex names them relative to the session's working directory, which the report gives in absolute form.
fn patch_files(patch: &str, cwd: Option<&str>) -> Vec<String> {
    // A move names its destination on the line after the file it renames, so both paths are files this call changed.
    const HEADERS: [&str; 4] = [
        "*** Add File: ",
        "*** Update File: ",
        "*** Delete File: ",
        "*** Move to: ",
    ];
    let mut files: Vec<String> = Vec::new();
    for line in patch.lines() {
        let Some(path) = HEADERS
            .iter()
            .find_map(|header| line.strip_prefix(header))
            .map(str::trim)
            .filter(|path| (1..=4096).contains(&path.len()) && !path.contains('\0'))
        else {
            continue;
        };
        let path = match (Path::new(path).is_absolute(), cwd) {
            (false, Some(cwd)) => Path::new(cwd).join(path).to_string_lossy().into_owned(),
            _ => path.to_owned(),
        };
        if !files.contains(&path) {
            files.push(path);
        }
        if files.len() == 32 {
            break;
        }
    }
    files
}

/// Notes that the agent changed a file: the resource it hashes to, and the row that ties later editor activity on
/// that file to this task. The path and the file's contents stay in this process.
fn record_change(
    store: &Store,
    source: &str,
    task: &str,
    run: &Run,
    at: i64,
    path: &str,
    lines: Option<(u32, u32)>,
) -> Result<()> {
    let Some((project, inside)) = store.locate(path)? else {
        return Ok(());
    };
    if project.id != run.project {
        return Ok(());
    }
    let id = resource(store, &project, &inside);
    let mut change = json!({ "category": file_category(&inside), "resource": id });
    if let Some((added, removed)) = lines {
        change["lines_added"] = json!(added);
        change["lines_removed"] = json!(removed);
    }
    let checkout = store
        .checkout(path)?
        .filter(|(p, _)| p.id == run.project)
        .map(|(_, key)| key);
    let revision = revision_of(store, &id, path);
    if let Some(revision) = &revision {
        change["revision"] = json!(revision);
        // The parent is what this device last saw of the file, when that differs: saving the same bytes again is
        // not a step forward.
        let parent: Option<String> = store
            .db
            .query_row(
                "SELECT revision FROM physical_touches WHERE resource=?1 AND checkout=?2 AND task=?3",
                params![id,checkout,task],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        if let Some(parent) = parent.filter(|parent| parent != revision) {
            change["parent_revision"] = json!(parent);
        }
    }
    let mut draft = agent(source, "artifact.change", task, run, at, change);
    draft.checkout = checkout.clone();
    store.append(draft)?;
    let Some(checkout) = checkout else {
        return Ok(());
    };
    store.db.execute(
        "INSERT OR REPLACE INTO physical_touches (resource, task, changed_ms, revision,checkout) VALUES (?1, ?2, ?3, ?4,?5)",
        params![id, task, at, revision,checkout],
    )?;
    Ok(())
}

/// A keyed digest of the file as it stands now, made here and never sent as anything a stranger could recompute: the
/// file's hash is mixed with this device's secret and the resource it belongs to. A file that cannot be read, or is
/// too large to read cheaply, has no revision, which only means nothing can be linked to it.
fn revision_of(store: &Store, resource: &str, path: &str) -> Option<String> {
    let bytes = snapshot(path)?;
    Some(revision(store, resource, &bytes))
}

pub fn snapshot(path: &str) -> Option<Vec<u8>> {
    use std::io::Read;
    const LIMIT: u64 = 8 << 20;
    let mut file = std::fs::File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() || file.metadata().ok()?.len() > LIMIT {
        return None;
    }
    let mut bytes = Vec::new();
    file.by_ref().take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() <= LIMIT as usize).then_some(bytes)
}

pub fn revision(store: &Store, resource: &str, bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let digest: String = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    store.hash("revision", &format!("{resource}\0{digest}"))
}

/// The revisions of the files this task has changed, newest first, at most eight, and how many more there were. A
/// check could have evaluated these and nothing older that the task never touched.
fn revisions_of(store: &Store, task: &str, checkout: Option<&str>) -> (Vec<String>, u32) {
    let all: Vec<String> = store
        .db
        .prepare(
            "SELECT revision FROM physical_touches WHERE task = ?1 AND checkout=?2 AND revision IS NOT NULL ORDER BY changed_ms DESC, resource",
        )
        .and_then(|mut statement| {
            statement
                .query_map(params![task,checkout], |r| r.get::<_, String>(0))
                .map(|rows| rows.filter_map(Result::ok).collect())
        })
        .unwrap_or_default();
    let omitted = all.len().saturating_sub(8) as u32;
    (all.into_iter().take(8).collect(), omitted)
}

/// An edit Cursor reports between tool calls, with the file and the text before and after it. Only the file is used.
fn file_change(
    store: &Store,
    source: &str,
    task: &str,
    run: &Run,
    payload: &Value,
    at: i64,
) -> Result<()> {
    match text(payload, "file_path") {
        Some(path) => {
            record_change(store, source, task, run, at, path, None)?;
            read_diff(store, source, task, run, at, payload);
        }
        None => return Ok(()),
    }
    Ok(())
}

/// One patch read for structure: which kinds of file moved, in what size buckets, and whether lines came back.
/// Paths and text live only in this call, and a record names the ids the run already had.
fn read_diff(store: &Store, source: &str, task: &str, run: &Run, at: i64, payload: &Value) {
    if !features::wants(store, source) {
        return;
    }
    let Some(links) = Links::new(
        store,
        source,
        task,
        &run.project,
        Some(&run.id),
        Actor::Agent,
        at,
    ) else {
        return;
    };
    for (file, patch) in patches(payload) {
        features::diff(store, &patch, &file, &links);
    }
}

/// The patch text one report carries, as path and diff pairs, rewritten into the unified grammar the extractor
/// reads. Claude Code names a file and carries its hunks; Codex sends an `apply_patch` command whose headers
/// name every file it moves; Cursor sends the text before and after each edit. Nothing here is stored: a record
/// holds the categories these classify into, and never a path or a line.
fn patches(payload: &Value) -> Vec<(String, String)> {
    let input = payload.get("tool_input");
    if let Some(file) = text(payload, "file_path") {
        // Cursor's edit: one pair of strings per call, with no hunk markers of its own.
        if let Some(edits) = payload.get("edits").and_then(Value::as_array) {
            let mut body = format!("--- a/{file}\n+++ b/{file}\n");
            for edit in edits {
                for (key, mark) in [("old_string", '-'), ("new_string", '+')] {
                    if let Some(text) = edit.get(key).and_then(Value::as_str) {
                        for line in text.lines() {
                            body.push(mark);
                            body.push_str(line);
                            body.push('\n');
                        }
                    }
                }
            }
            return vec![(file.to_owned(), body)];
        }
    }
    if let Some(file) = input
        .and_then(|i| i.get("file_path").or_else(|| i.get("notebook_path")))
        .and_then(Value::as_str)
    {
        let mut body = String::new();
        // An edit's hunks come already marked with `+`, `-` and a leading space for context.
        if let Some(hunks) = payload
            .get("tool_response")
            .and_then(|r| r.get("structuredPatch"))
            .and_then(Value::as_array)
        {
            body = format!("--- a/{file}\n+++ b/{file}\n");
            for hunk in hunks {
                let num = |key: &str| hunk.get(key).and_then(Value::as_i64).unwrap_or_default();
                body.push_str(&format!(
                    "@@ -{},{} +{},{} @@\n",
                    num("oldStart"),
                    num("oldLines"),
                    num("newStart"),
                    num("newLines")
                ));
                if let Some(lines) = hunk.get("lines").and_then(Value::as_array) {
                    for line in lines.iter().filter_map(Value::as_str) {
                        body.push_str(line);
                        body.push('\n');
                    }
                }
            }
        }
        // A write carries its whole content instead, and the file it replaced, if there was one.
        if body.is_empty()
            && let Some(content) = input.and_then(|i| i.get("content")).and_then(Value::as_str)
        {
            let replaced = payload
                .get("tool_response")
                .and_then(|r| r.get("originalFile"))
                .is_some_and(|old| !old.is_null());
            body = if replaced {
                format!("--- a/{file}\n+++ b/{file}\n")
            } else {
                format!("--- /dev/null\n+++ b/{file}\n")
            };
            for line in content.lines() {
                body.push('+');
                body.push_str(line);
                body.push('\n');
            }
        }
        return (!body.is_empty())
            .then(|| (file.to_owned(), body))
            .into_iter()
            .collect();
    }
    // Codex: one command, several files, in the grammar its own tools document.
    if text(payload, "tool_name") == Some("apply_patch") {
        return input
            .and_then(|i| i.get("command"))
            .and_then(Value::as_str)
            .map_or(Vec::new(), unified);
    }
    Vec::new()
}

/// `*** Add File:` and friends turned into `--- ` and `+++ ` pairs, which is all the extractor reads. A line
/// that is neither a header nor a change keeps its own marker, so an unparsed line stays visible as one.
fn unified(patch: &str) -> Vec<(String, String)> {
    let mut files: Vec<(String, String)> = Vec::new();
    for line in patch.lines() {
        let head = |prefix: &str| line.strip_prefix(prefix).map(str::to_owned);
        let named = [
            head("*** Add File: ")
                .map(|path| (path.clone(), format!("--- /dev/null\n+++ b/{path}\n"))),
            head("*** Update File: ")
                .map(|path| (path.clone(), format!("--- a/{path}\n+++ b/{path}\n"))),
            head("*** Delete File: ")
                .map(|path| (path.clone(), format!("--- a/{path}\n+++ /dev/null\n"))),
        ]
        .into_iter()
        .flatten()
        .next();
        if let Some(entry) = named {
            files.push(entry);
            continue;
        }
        if let Some(path) = head("*** Move to: ") {
            // A rename keeps the block it follows: same lines, a new path to classify.
            match files.last_mut() {
                Some((_, body)) => body.push_str(&format!("rename to {path}\n")),
                None => files.push((path.clone(), format!("--- a/{path}\n+++ b/{path}\n"))),
            }
            continue;
        }
        // `*** Begin Patch`, `*** End Patch` and the context markers name no change at all.
        if line.starts_with("*** ") {
            continue;
        }
        if let Some((_, body)) = files.last_mut() {
            body.push_str(line);
            body.push('\n');
        }
    }
    files
}

/// How a call ended. Codex's `PostToolUse` has no result field, so it says only that the tool finished. Cursor
/// divides failures by kind; a call denied at a prompt never ran.
fn result_of(source: &str, phase: Phase, payload: &Value) -> &'static str {
    match phase {
        Phase::ToolFailed if text(payload, "failure_type") == Some("permission_denied") => {
            "unknown"
        }
        Phase::ToolFailed => "error",
        Phase::ToolOk if source == "codex" => "unknown",
        Phase::ToolOk => "ok",
        _ => "unknown",
    }
}

/// Prefer the shell's exit status. A generic tool success flag says
/// nothing about the command. Never treat stdout as a shell status.
fn shell_outcome(
    source: &str,
    payload: &Value,
    phase: Phase,
) -> Option<(checks::Check, Option<&'static str>)> {
    let input = payload.get("tool_input")?;
    let command = text(input, "command")?;
    let response = &payload["tool_response"];
    if input["run_in_background"] == true || payload["is_interrupt"] == true {
        return None;
    }
    let output = &payload["tool_output"];
    let parsed = output
        .as_str()
        .filter(|s| s.len() <= CHECK_OUTPUT_BYTES)
        .and_then(|s| serde_json::from_str::<Value>(s).ok());
    let output = parsed.as_ref().unwrap_or(output);
    // Check every source of exit status before trusting any one of them.
    let mut structured = None;
    let mut conflicting = false;
    let mut reported_error = false;
    for status in [response, &response["metadata"], output, &output["metadata"]] {
        if status["interrupted"] == true
            || status["timed_out"] == true
            || status["timedOut"] == true
            || status["backgroundTaskId"].is_string()
        {
            return None;
        }
        reported_error |= status["success"] == false || status["is_error"] == true;
        for code in [status["exit_code"].as_i64(), status["exitCode"].as_i64()]
            .into_iter()
            .flatten()
        {
            conflicting |= structured.is_some_and(|previous| previous != code);
            structured = Some(code);
        }
    }
    let code = match phase {
        Phase::ToolFailed if source == "cursor" => return None,
        Phase::ToolFailed => structured.filter(|n| *n != 0).or_else(|| {
            text(payload, "error")?
                .lines()
                .next()?
                .strip_prefix("Exit code ")?
                .trim()
                .parse::<i64>()
                .ok()
                .filter(|n| *n != 0)
        }),
        // The harness completed a tool call. The command itself may have
        // failed, including when only a string of output is available.
        Phase::ToolOk => structured,
        _ => return None,
    };
    let mut found = checks::observed(command, code)?;
    if conflicting {
        // A printed test summary cannot resolve contradictory native statuses.
        found.outcome = checks::Outcome::Ran;
        return Some((found, None));
    }
    let from_report = found.outcome == checks::Outcome::Ran;
    if found.outcome == checks::Outcome::Ran && found.category == Category::Test {
        let stdout = text(response, "stdout")
            .or_else(|| text(response, "output"))
            .or_else(|| response.as_str())
            .unwrap_or_default();
        let stderr = text(response, "stderr").unwrap_or_default();
        let error = text(payload, "error").unwrap_or_default();
        if stdout.len() + stderr.len() + error.len() <= CHECK_OUTPUT_BYTES
            && !(stdout.is_empty() && stderr.is_empty() && error.is_empty())
        {
            checks::report(
                &mut found,
                command,
                &format!("{stdout}\n{stderr}\n{error}"),
                code,
            );
        }
    }
    if found.outcome == checks::Outcome::Pass && (phase == Phase::ToolFailed || reported_error) {
        found.outcome = checks::Outcome::Ran;
    }
    // A text-only Playwright report is an experimental local observation.
    // Do not let it certify a changed revision or affect a later prompt.
    let local = if from_report && found.tool == "playwright test" {
        let label = match found.outcome {
            checks::Outcome::Pass => "Playwright summary passed",
            checks::Outcome::Fail => "Playwright summary failed",
            checks::Outcome::Ran => "Playwright summary unresolved",
        };
        found.outcome = checks::Outcome::Ran;
        Some(label)
    } else {
        None
    };
    Some((found, local))
}

fn tool(
    store: &Store,
    source: &str,
    phase: Phase,
    payload: &Value,
    task: &str,
    run: &mut Run,
    at: i64,
    idle: Option<Reading>,
) -> Result<()> {
    let name = text(payload, "tool_name").unwrap_or_default();
    let category = tool_category(name);
    // serde_json sorts object keys, so equal arguments always hash the same.
    let arguments = payload
        .get("tool_input")
        .map(Value::to_string)
        .unwrap_or_default();
    let signature = store.hash("operation", &format!("{name}\0{arguments}"));
    if phase == Phase::Waiting {
        if !run.waiting {
            close_asking(store, source, task, run, &signature, at)?;
            store.append(agent(
                source,
                "agent.wait.start",
                task,
                run,
                at,
                json!({ "reason": "approval" }),
            ))?;
            // Only a prompt that a person decides can later show their approval.
            let decided = payload
                .get("permission_mode")
                .and_then(Value::as_str)
                .is_some_and(|mode| DECIDED_BY_YOU.contains(&mode));
            let asked = decided.then(|| (at, signature.clone()));
            run.waiting = true;
            run.asked = asked.clone();
            store.db.execute(
                "UPDATE sessions SET waiting = 1, asked_ms = ?2, asked_op = ?3 WHERE task = ?1",
                params![
                    task,
                    asked.as_ref().map(|a| a.0),
                    asked.as_ref().map(|a| a.1.as_str())
                ],
            )?;
        }
        return Ok(());
    }
    // A Codex review reports a call that never runs and never ends: nothing to time and no wait to close.
    if phase == Phase::ToolStart
        && payload.get("review_only").and_then(Value::as_bool) == Some(true)
    {
        return Ok(());
    }
    let seen = run.seen;
    let asked = run.asked.take();
    end_wait(store, source, task, run, at)?;
    let operation = match text(payload, "tool_use_id") {
        Some(id) => store.hash("operation-id", id),
        None => signature.clone(),
    };
    if phase == Phase::ToolStart {
        return store.append(agent(
            source,
            "agent.tool.start",
            task,
            run,
            at,
            json!({ "tool": category, "operation_id": operation, "signature": signature }),
        ));
    }
    // Post-only hosts supply an observation point unless they report duration.
    // Copilot's pre hook can block a user's tool if the recorder is missing.
    if matches!(source, "cursor" | "copilot" | "vscode-copilot") {
        let from = payload
            .get("duration")
            .and_then(Value::as_i64)
            .filter(|ms| *ms > 0 && *ms <= SILENT_RUN_MS)
            .map_or(at, |ms| (at - ms).max(seen));
        store.append(agent(
            source,
            "agent.tool.start",
            task,
            run,
            from,
            json!({ "tool": category, "operation_id": operation, "signature": signature.clone() }),
        ))?;
    }
    let result = result_of(source, phase, payload);
    store.append(agent(
        source,
        "agent.tool.end",
        task,
        run,
        at,
        json!({ "tool": category, "operation_id": operation, "result": result }),
    ))?;
    // The tool ran after its permission prompt, so a person allowed it: the latest input the desktop saw is the
    // approval, when it came after the prompt. A tool that never asked (allowed by policy) records nothing.
    if let Some(approved) = asked
        .filter(|(_, op)| *op == signature)
        .filter(|_| phase == Phase::ToolOk)
        .and_then(|(asked_at, _)| approval_at(asked_at, at, idle))
    {
        intervene(store, source, task, run, "approve", approved)?;
    }
    // An aborted tool was stopped by someone only when input was seen just before it.
    if phase == Phase::ToolFailed
        && payload.get("is_interrupt").and_then(Value::as_bool) == Some(true)
    {
        if let Some(stopped) = interrupt_at(at, idle) {
            intervene(store, source, task, run, "interrupt", stopped)?;
        }
    }
    if category == "shell" {
        if let Some((found, local)) = shell_outcome(source, payload, phase) {
            if let Some(label) = local {
                crate::recovery::hook(store, at, label);
            }
            check(
                store,
                source,
                found,
                text(&payload["tool_input"], "workdir").or_else(|| text(payload, "cwd")),
                &run.project,
                Some(task),
                Some(&run.id),
                Actor::Agent,
                at,
            )?;
        }
    }
    if category == "edit" && phase == Phase::ToolOk {
        let files = edited_files(payload);
        // Line counts describe one file, so a patch over several reports the files alone.
        let counts = (files.len() == 1).then(|| line_counts(payload)).flatten();
        for file in files {
            record_change(store, source, task, run, at, &file, counts)?;
        }
        read_diff(store, source, task, run, at, payload);
    }
    Ok(())
}

/// Whether this report says you sent a prompt, so the idle time is worth asking for.
pub fn is_prompt(source: &str, payload: &Value) -> bool {
    if PLUGINS.contains(&source) {
        return text(payload, "event") == Some("prompt");
    }
    phase_of(source, payload) == Some(Phase::Prompt)
}

/// Whether this report needs the desktop's input reading: your prompts, and a tool that finished after a permission
/// prompt or was aborted. Asked for only then, so most hooks never wait on the daemon.
pub fn wants_input(store: &Store, source: &str, payload: &Value) -> bool {
    if is_prompt(source, payload) {
        return true;
    }
    if PLUGINS.contains(&source) {
        return false;
    }
    let Some(found) = phase_of(source, payload) else {
        return false;
    };
    let pending = || -> bool {
        let Some(session) = session_of(source, payload) else {
            return false;
        };
        let task = task_id(store, source, session);
        store
            .db
            .query_row(
                "SELECT asked_ms IS NOT NULL FROM sessions WHERE task = ?1",
                [task],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten()
            .unwrap_or(false)
    };
    match found {
        Phase::ToolOk => pending(),
        Phase::ToolFailed => {
            pending() || payload.get("is_interrupt").and_then(Value::as_bool) == Some(true)
        }
        _ => false,
    }
}

/// When a person approved a prompt that has since let its tool run. Their latest input is that approval, provided it
/// came after the prompt appeared. The desktop must prove the input is real.
fn approval_at(asked: i64, now: i64, idle: Option<Reading>) -> Option<i64> {
    let idle = idle.filter(|r| r.proves_input)?;
    let at = now - idle.idle_ms;
    (at > asked && at <= now).then_some(at)
}

/// When a person stopped an aborted tool: their latest input, when it came just before the abort.
fn interrupt_at(now: i64, idle: Option<Reading>) -> Option<i64> {
    let idle = idle.filter(|r| r.recent(INTERRUPT_IDLE_MS))?;
    Some(now - idle.idle_ms)
}

/// Records a decision a person made, against the run's task. A point, held as input is.
fn intervene(
    store: &Store,
    source: &str,
    task: &str,
    run: &Run,
    kind: &str,
    at: i64,
) -> Result<()> {
    let mut draft = Draft::new(source, "human.intervention", Actor::Human, at);
    draft.project = Some(&run.project);
    draft.task = Some(task);
    draft.payload = json!({ "kind": kind });
    store.append(draft)
}

/// Who sent this prompt: `None` when something shows software did, otherwise the actor to record it under.
/// `idle` is how long input has been idle, when known.
fn author(
    store: &Store,
    task: &str,
    payload: &Value,
    idle: Option<Reading>,
    now: i64,
) -> Result<Option<Actor>> {
    if payload.get("tandem_automated").and_then(Value::as_bool) == Some(true)
        || idle.is_some_and(|reading| reading.idle_ms > PROMPT_IDLE_MS)
    {
        return Ok(None);
    }
    let Some(prompt) = text(payload, "prompt") else {
        return Ok(Some(Actor::Human));
    };
    if AUTOMATED.iter().any(|a| prompt.trim_start().starts_with(a)) {
        return Ok(None);
    }
    // Only this computer sees the hash, and only to count repeats.
    let digest = store.hash("prompt", prompt.trim());
    let times: i64 = store.db.query_row(
        "INSERT INTO prompts (task, digest, times, seen_ms) VALUES (?1, ?2, 1, ?3)
         ON CONFLICT (task, digest) DO UPDATE SET times = times + 1, seen_ms = ?3 RETURNING times",
        params![task, digest, now],
        |r| r.get(0),
    )?;
    let typed = times <= TYPED_REPEATS || idle.is_some_and(|r| r.recent(PROMPT_IDLE_MS));
    Ok(Some(if typed { Actor::Human } else { Actor::Unknown }))
}

/// Admission for senders without the plugin disposition protocol.
pub fn accept(store: &Store, source: &str, payload: &Value, now: i64) -> Result<bool> {
    let Some(id) = payload.get("tandem_receipt") else {
        return Ok(true);
    };
    let id = uuid::Uuid::parse_str(id.as_str().unwrap_or_default())?;
    let key = store.key("adapter-receipt", &format!("{source}:{id}"));
    let fingerprint = store.key("adapter-body", &payload.to_string());
    let fresh = store.db.execute(
        "INSERT OR IGNORE INTO receipts VALUES(?1,?2,?3)",
        params![key, fingerprint, now],
    )?;
    if fresh == 0 {
        let prior: String =
            store
                .db
                .query_row("SELECT fingerprint FROM receipts WHERE id=?1", [key], |r| {
                    r.get(0)
                })?;
        anyhow::ensure!(prior == fingerprint, "conflicting receipt");
    }
    Ok(fresh == 1)
}

/// One hook call from an agent harness. Unknown shapes are ignored.
pub fn hook(
    store: &Store,
    source: &str,
    payload: &Value,
    idle: Option<Reading>,
    now: i64,
) -> Result<()> {
    // While paused, the journal holds what follows apart until the person decides on it.
    if !payload.is_object() {
        return Ok(());
    }
    if machine::SOURCES.contains(&source) {
        return machine::record(store, source, payload, now);
    }
    if source == "adapter" {
        return adapter(store, payload, now);
    }
    let (found, session) = if PLUGINS.contains(&source) {
        let found = match text(payload, "event") {
            Some("prompt") if !matches!(source, "cline" | "amp") => Phase::Prompt,
            Some("start") => Phase::Start,
            Some("stop") => Phase::Stop,
            _ => return Ok(()),
        };
        (found, text(payload, "session_id"))
    } else if HOOKED.contains(&source) {
        let Some(found) = phase_of(source, payload) else {
            return Ok(());
        };
        (found, session_of(source, payload))
    } else {
        return Ok(());
    };
    let Some(session) = session.filter(|s| (1..=256).contains(&s.len())) else {
        return Ok(());
    };
    let turn_boundary = matches!(
        found,
        Phase::Prompt | Phase::Start | Phase::Stop | Phase::Interrupted | Phase::Failed
    );
    // A subagent's prompts and stops belong to the run that spawned it. Its tool calls are that run's work.
    if turn_boundary && from_subagent(payload) {
        return Ok(());
    }
    let task = task_id(store, source, session);
    // A delayed callback can only refer to its own generation. Keep the
    // session as the task so a follow-up can still refer to a prior run.
    let mut turn = None;
    let mut at = now;
    if PLUGINS.contains(&source) && payload.get("tandem_receipt").is_some() {
        if let Some(value) = payload.get("tandem_at_ms") {
            at = value
                .as_i64()
                .ok_or_else(|| anyhow::anyhow!("invalid adapter clock"))?;
            anyhow::ensure!(
                at >= 0 && at <= now && now - at <= receiver::FRESH_MS,
                "expired adapter callback"
            );
        }
        if let Some(id) = text(payload, "tandem_turn") {
            let id = uuid::Uuid::parse_str(id)?;
            turn = Some(turn_id(store, &task, id));
        }
    }
    // Input sampled on delivery cannot describe an earlier prompt.
    let delayed = now - at > 250;
    let idle = idle.filter(|_| !delayed);
    let now = at;
    let mut run = open_run(store, &task)?;
    if found == Phase::Stop
        && PLUGINS.contains(&source)
        && turn.is_none()
        && let Some(open) = &run
        && store.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM machine_turns WHERE turn=?1)",
            [&open.id],
            |r| r.get::<_, bool>(0),
        )?
    {
        // A generation-less callback cannot retire a generation-aware run.
        return Ok(());
    }
    if let (Some(open), Some(generation)) = (&run, &turn)
        && open.id != *generation
        && (found != Phase::Start || now < open.seen)
    {
        return Ok(());
    }
    if let Some(open) = &run {
        store.db.execute(
            "UPDATE sessions SET seen_ms = ?2 WHERE task = ?1",
            params![task, now.max(open.seen)],
        )?;
    }
    match found {
        Phase::Stop | Phase::Interrupted | Phase::Failed => {
            if let Some(run) = &mut run {
                usage::finish(store, &task, text(payload, "transcript_path"))?;
                let matched = PLUGINS.contains(&source) && turn.is_some();
                let summary = &payload["tandem_summary"];
                let status = match found {
                    Phase::Stop if matched && summary["version"] == 1 => {
                        match text(summary, "outcome") {
                            Some("failed") => "failed",
                            Some("completed") => "completed",
                            // Host interruption is not proof that a human
                            // intervened. Never trigger the policy exception.
                            _ => "unknown",
                        }
                    }
                    Phase::Interrupted => "interrupted",
                    Phase::Failed => "failed",
                    _ => "completed",
                };
                let words = text(payload, "last_assistant_message")
                    .map(|reply| reply.split_whitespace().count());
                if matched && !store.paused()? {
                    crate::recovery::machine_summary(store, source, &run.id, payload, now);
                }
                end_run(store, source, &task, run, status, words, now)?;
            }
        }
        Phase::ToolStart | Phase::ToolOk | Phase::ToolFailed | Phase::Waiting => {
            if let Some(run) = &mut run {
                tool(store, source, found, payload, &task, run, now, idle)?;
                if found == Phase::ToolFailed
                    && payload.get("is_interrupt").and_then(Value::as_bool) == Some(true)
                {
                    end_run(store, source, &task, run, "interrupted", None, now)?;
                }
            }
        }
        // Cursor reports an edit as an event of its own, between the tool calls that made it.
        Phase::FileChange => {
            if let Some(run) = &run {
                file_change(store, source, &task, run, payload, now)?;
            }
        }
        Phase::Prompt | Phase::Start => {
            if let Some(open) = &mut run {
                if now - open.seen > SILENT_RUN_MS || turn.as_ref().is_some_and(|id| id != &open.id)
                {
                    let last = open.seen;
                    end_run(store, source, &task, open, "unknown", None, last)?;
                    run = None;
                }
            }
            // A session can continue after a directory change. An explicit
            // folder on the next prompt takes precedence over the old run,
            // including when the new folder is ignored or ambiguous.
            let project = match source {
                "cursor" if payload.get("workspace_roots").is_some() => {
                    single_workspace(store, payload)?
                }
                _ if source != "cursor" && payload.get("cwd").is_some() => text(payload, "cwd")
                    .map(|cwd| store.locate(cwd))
                    .transpose()?
                    .flatten()
                    .map(|(p, _)| p.id),
                _ => run.as_ref().map(|r| r.project.clone()),
            };
            if let Some(open) = &mut run
                && Some(&open.project) != project.as_ref()
            {
                // A late callback cannot reassign a live generation. Nor
                // can we restart a receipt-aware turn with its previous ID.
                if now < open.seen || turn.is_some() {
                    return Ok(());
                }
                let last = open.seen;
                end_run(store, source, &task, open, "unknown", None, last)?;
                run = None;
            }
            let Some(project) = project else {
                if found == Phase::Prompt {
                    // One aggregate reason per callback. Never retain the path,
                    // project, tool or prompt in a private diagnostic.
                    let reason = match source {
                        "cursor" => "unresolved workspace",
                        _ if text(payload, "cwd").is_none() => "missing folder",
                        _ => "unmatched folder",
                    };
                    crate::recovery::hook(store, now, reason);
                }
                return Ok(());
            };
            let author = match found {
                Phase::Prompt => author(store, &task, payload, idle, now)?,
                _ => None,
            };
            if let Some(actor) = author {
                let mut draft = Draft::new(source, "human.prompt.submit", actor, now);
                draft.project = Some(&project);
                draft.task = Some(&task);
                draft.payload = json!({ "turn_id": uuid::Uuid::new_v4().simple().to_string() });
                if let Some(lately) = idle
                    .and_then(|r| r.lately)
                    .filter(|_| actor == Actor::Human)
                {
                    let words = text(payload, "prompt")
                        .map(|p| p.split_whitespace().count())
                        .or_else(|| {
                            if !PLUGINS.contains(&source) {
                                return None;
                            }
                            Some(payload.get("word_count")?.as_u64()?.min(10000) as usize)
                        });
                    let total = lately.typing.saturating_add(lately.engaged);
                    let free = free_typing(store, total, now)?;
                    let observed = free.min(lately.typing);
                    let typed_ms = composition_ms(observed, words.unwrap_or(0));
                    // Distinguish missing length from an empty prompt, and a
                    // binding cap from a genuine five-second observation.
                    draft.prompt_limit = Some(match (words, typed_ms < observed * 1000) {
                        (None, true) => "missing_capped",
                        (None, false) => "missing",
                        (Some(0), _) => "empty",
                        (Some(_), true) => "length_capped",
                        (Some(_), false) => "measured",
                    });
                    if !lately.held
                        && typed_ms >= 5_000
                        && typed_ms == lately.typing * 1000
                        && free == total
                        && lately.present >= total
                        && let Some((_, flag)) = tandem_events::ENGAGEMENT
                            .iter()
                            .find(|(s, _)| *s == lately.engaged)
                    {
                        draft
                            .coverage
                            .push(tandem_events::Slug::new(*flag).unwrap());
                    }
                    draft.payload["typed_ms"] = json!(typed_ms);
                    draft.payload["present_ms"] = json!(lately.present * 1000);
                }
                let timed = draft.prompt_limit.is_some();
                store.append(draft)?;
                crate::recovery::hook(
                    store,
                    now,
                    match (actor, timed) {
                        (Actor::Human, true) => "timed",
                        (Actor::Human, false) if delayed => "delayed callback",
                        (Actor::Human, false) if idle.is_none() => "input unavailable",
                        (Actor::Human, false) => "input history unavailable",
                        _ => "unknown",
                    },
                );
            } else if found == Phase::Prompt {
                let reason = if idle.is_some_and(|r| r.idle_ms > PROMPT_IDLE_MS) {
                    "idle"
                } else {
                    "automated"
                };
                crate::recovery::hook(store, now, reason);
            }
            // A plugin reports the start itself, right after the prompt.
            let starts_here = found == Phase::Start || !PLUGINS.contains(&source);
            let mut started = None;
            if run.is_none() && starts_here {
                started = start_run(
                    store,
                    source,
                    &task,
                    &project,
                    text(payload, "model"),
                    now,
                    turn,
                )?
                .into();
                usage::mark(store, &task, text(payload, "transcript_path"))?;
            }
            if author == Some(Actor::Human) && features::wants(store, source) {
                // Your own words, read once in this process. The record it makes holds labels and numbers, and
                // the text is dropped when this call ends, before anything is written.
                let open = run.as_ref().or(started.as_ref());
                if let Some(words) = text(payload, "prompt")
                    .or_else(|| text(payload, "instruction"))
                    .or_else(|| text(payload, "user_input"))
                {
                    if let Some(links) = Links::new(
                        store,
                        source,
                        &task,
                        &project,
                        open.map(|open| open.id.as_str()),
                        Actor::Human,
                        now,
                    ) {
                        features::prompt(store, words, &links);
                    }
                }
            }
        }
    }
    Ok(())
}

/// The one project all of Cursor's workspace folders belong to.
fn single_workspace(store: &Store, payload: &Value) -> Result<Option<String>> {
    let Some(roots) = payload.get("workspace_roots").and_then(Value::as_array) else {
        return Ok(None);
    };
    if roots.is_empty() || roots.len() > 16 {
        return Ok(None);
    }
    let mut ids = std::collections::BTreeSet::new();
    for root in roots {
        let found = root
            .as_str()
            .map(|r| store.locate(r))
            .transpose()?
            .flatten();
        ids.insert(found.map(|(p, _)| p.id));
    }
    Ok(if ids.len() == 1 {
        ids.pop_first().flatten()
    } else {
        None
    })
}

/// The generic adapter: `{version: 1, source, phase: start|stop, project_path, session}`. It reports an agent
/// only; nothing it sends counts as a person.
fn adapter(store: &Store, payload: &Value, now: i64) -> Result<()> {
    let fields = payload.as_object().map_or(0, |o| o.len());
    if fields != 5 || payload.get("version").and_then(Value::as_i64) != Some(1) {
        return Ok(());
    }
    let (Some(name), Some(phase), Some(path), Some(session)) = (
        text(payload, "source"),
        text(payload, "phase"),
        text(payload, "project_path"),
        text(payload, "session"),
    ) else {
        return Ok(());
    };
    let source = format!("adapter-{name}");
    if tandem_events::Slug::new(source.as_str()).is_none() || !(1..=256).contains(&session.len()) {
        return Ok(());
    }
    // Source/session alone is not a checkout. Bind both edges to a registered project.
    // Older outstanding v1 runs remain unresolved instead of joining unrelated projects.
    if phase == "start" {
        store.locate(path)?;
    }
    let Some((project, checkout)) = store.checkout(path)? else {
        return Ok(());
    };
    let task = task_id(
        store,
        &source,
        &serde_json::to_string(&(&project.id, checkout, session))?,
    );
    let run = open_run(store, &task)?;
    match (phase, run) {
        ("start", None) => {
            start_run(store, &source, &task, &project.id, None, now, None)?;
        }
        ("stop", Some(mut run)) if run.project == project.id => {
            // The v1 shape says it ended; it carries no completion outcome.
            end_run(store, &source, &task, &mut run, "unknown", None, now)?;
        }
        _ => {}
    }
    Ok(())
}

/// The agent task that changed this file recently, if any. This is the only way editor activity is tied to a
/// task: by the same file, never by being close in time.
fn linked_task(
    store: &Store,
    resource: &str,
    checkout: Option<&str>,
    now: i64,
) -> rusqlite::Result<Option<String>> {
    store
        .db
        .query_row(
            "SELECT min(task) FROM physical_touches WHERE resource = ?1 AND changed_ms BETWEEN ?2 AND ?3 AND checkout=?4 HAVING count(*)=1",
            params![resource, now - LINK_MS, now,checkout],
            |r| r.get(0),
        )
        .optional()
}

fn file_in_project(
    store: &Store,
    body: &Value,
    key: &str,
) -> Result<Option<(Project, std::path::PathBuf)>> {
    Ok(text(body, key)
        .map(|f| store.locate(f))
        .transpose()?
        .flatten())
}

/// Input in a focused editor, ending when it happened. Activity on a file an agent changed is tied to its task.
/// `typed` is how long the typing went on, zero for a key held down, when either is known.
fn interaction(
    store: &Store,
    project: &Project,
    inside: &Path,
    checkout: Option<&str>,
    activity: &str,
    (typed, ended): (Option<i64>, i64),
    now: i64,
) -> Result<()> {
    let task = linked_task(store, &resource(store, project, inside), checkout, now)?;
    let mut draft = Draft::new(
        "vscode",
        "human.activity.span",
        Actor::Human,
        ended - INTERACTION_MS,
    );
    draft.duration = Some(INTERACTION_MS as u64);
    // Looking through a file an agent changed is evaluating its work.
    let activity = if task.is_some() {
        draft.basis = ActorBasis::InferredCorrelation;
        if activity == "other" {
            "other"
        } else {
            "evaluate"
        }
    } else {
        activity
    };
    draft.payload = json!({ "surface": "editor", "activity": activity });
    if let Some(typed) = typed {
        draft.payload["typed_ms"] = json!(typed);
    }
    if let Some(label) = language(inside) {
        draft.payload["language"] = json!(label);
    }
    draft.project = Some(&project.id);
    draft.task = task.as_deref();
    store.append(draft)
}

/// Typing before your last prompt or change of place in a file went into that, whichever project it was in. Focus with
/// some input says nothing of where it went.
fn free_typing(store: &Store, seconds: u32, now: i64) -> Result<u32> {
    let last: Option<i64> = store.db.query_row(
        "SELECT max(occurred_at_ms + coalesce(json_extract(body, '$.duration_ms'), 0)) FROM events
         WHERE occurred_at_ms > ?1 AND occurred_at_ms <= ?2 AND ((source = 'vscode' AND
         event_type = 'human.activity.span' AND json_extract(body, '$.payload.activity') <> 'other') OR (event_type = 'human.prompt.submit' AND
         json_extract(body, '$.actor') = 'human'))",
        params![now - i64::from(seconds) * 1000, now],
        |r| r.get(0),
    )?;
    Ok(last.map_or(seconds, |end| {
        seconds.min(((now - end).max(1000) / 1000) as u32)
    }))
}

/// When the latest recent interaction in the editor ended, in one project.
fn last_interaction(store: &Store, project: &str, now: i64) -> Result<Option<i64>> {
    Ok(store.db.query_row(
        "SELECT max(occurred_at_ms + coalesce(json_extract(body, '$.duration_ms'), 0)) FROM events
         WHERE occurred_at_ms > ?1 AND source = 'vscode' AND event_type = 'human.activity.span'
         AND project = ?2",
        params![now - 2 * PRESENT_IDLE_MS, project],
        |r| r.get(0),
    )?)
}

/// A check that finished in a shell with Tandem's hook. An agent can type into one too, so the actor is unknown.
pub fn shell(
    store: &Store,
    found: checks::Check,
    folder: &str,
    idle: Option<Reading>,
    now: i64,
) -> Result<()> {
    let Some((project, _)) = store.locate(folder)? else {
        return Ok(());
    };
    let source = if unattended(idle) {
        "shell-unclear"
    } else {
        "shell"
    };
    check(
        store,
        source,
        found,
        Some(folder),
        &project.id,
        None,
        None,
        Actor::Unknown,
        now,
    )
}

/// What the Tandem VS Code extension sends to the local recorder. `idle` is the reading at this moment, if any.
pub fn editor(
    store: &Store,
    route: &str,
    body: &Value,
    idle: Option<Reading>,
    now: i64,
) -> Result<()> {
    // A key held down isn't typing, and neither is a click, however busy the clicking.
    let keys = idle
        .filter(|_| body["mouse"] != true)
        .and_then(|r| r.lately);
    let held = keys.filter(|l| l.held).map(|_| 0);
    let checkout = || -> Result<Option<String>> {
        Ok(match text(body, "file") {
            Some(f) => store.checkout(f)?.map(|(_, k)| k),
            None => None,
        })
    };
    match route {
        // A keyboard or mouse selection.
        "editor-activity" => match file_in_project(store, body, "file")? {
            Some((project, inside)) => {
                let typing = keys.map_or(0, |l| l.typing.min(LONGEST_TYPING_SECS));
                let typed = i64::from(free_typing(store, typing, now)?) * 1000;
                let typed = held.or(Some(typed).filter(|ms| *ms > INTERACTION_MS));
                interaction(
                    store,
                    &project,
                    &inside,
                    checkout()?.as_deref(),
                    "navigate",
                    (typed, now),
                    now,
                )
            }
            None => Ok(()),
        },
        "hand-edit" => {
            let Some((project, inside)) = file_in_project(store, body, "file")? else {
                return Ok(());
            };
            let id = resource(store, &project, &inside);
            let task = linked_task(store, &id, checkout()?.as_deref(), now)?;
            let mut draft = Draft::new("vscode", "artifact.change", Actor::Human, now);
            draft.payload = json!({ "category": file_category(&inside), "resource": id });
            if task.is_some() {
                draft.basis = ActorBasis::InferredCorrelation;
            }
            draft.project = Some(&project.id);
            draft.task = task.as_deref();
            store.append(draft)
        }
        // Sent every 10 s while the window is focused. Focus alone earns nothing; it supports the estimate of
        // time spent reading a reply. With input measured recently, it also shows you were there.
        "presence" => {
            let Some((project, inside)) = file_in_project(store, body, "file")? else {
                return Ok(());
            };
            let focus = |focused: bool| {
                let mut draft = Draft::new("vscode", "focus.sample", Actor::Unknown, now);
                draft.project = Some(&project.id);
                draft.payload = json!({ "surface": "editor", "focused": focused });
                store.append(draft)
            };
            // Sent once, as the window loses focus.
            if body.get("focused").and_then(Value::as_bool) == Some(false) {
                return focus(false);
            }
            let recent: bool = store.db.query_row(
                "SELECT EXISTS (SELECT 1 FROM events WHERE event_type = 'focus.sample' AND project = ?1
                 AND occurred_at_ms > ?2)",
                params![project.id, now - FOCUS_EVERY_MS],
                |r| r.get(0),
            )?;
            if !recent {
                focus(true)?;
            }
            let Some(idle) = idle.filter(|r| r.recent(PRESENT_IDLE_MS)) else {
                return Ok(());
            };
            // The same input is reported by several samples; it is stored once.
            let input = now - idle.idle_ms;
            let stored = last_interaction(store, &project.id, now)?
                .is_some_and(|end| end + INTERACTION_MS >= input);
            if stored {
                return Ok(());
            }
            // Someone was at the computer with this window in front. Nothing says they did anything in the file.
            interaction(
                store,
                &project,
                &inside,
                checkout()?.as_deref(),
                "other",
                (held, input),
                now,
            )
        }
        // The visible lines moved. A program can scroll too, so it counts only with input at that moment.
        "viewport" => {
            if !idle.is_some_and(|r| r.recent(SCROLL_IDLE_MS)) {
                return Ok(());
            }
            match file_in_project(store, body, "file")? {
                Some((project, inside)) => interaction(
                    store,
                    &project,
                    &inside,
                    checkout()?.as_deref(),
                    "read",
                    (held, now),
                    now,
                ),
                None => Ok(()),
            }
        }
        // A command that finished in an editor terminal. An agent can run these too, so the actor is unknown.
        "check" => {
            let (Some(command), Some(exit)) = (
                text(body, "command"),
                body.get("exit").and_then(Value::as_i64),
            ) else {
                return Ok(());
            };
            let Some(found) = checks::observed(command, Some(exit)) else {
                return Ok(());
            };
            if let Some((project, _)) = file_in_project(store, body, "folder")? {
                check(
                    store,
                    editor_source(idle),
                    found,
                    text(body, "folder"),
                    &project.id,
                    None,
                    None,
                    Actor::Unknown,
                    now,
                )?;
            }
            Ok(())
        }
        // An editor build or test task. Its name isn't sent, so one target stands for the whole group.
        "task-outcome" => {
            let (Some(group), Some(success)) = (
                text(body, "group").filter(|g| matches!(*g, "build" | "test")),
                body.get("success").and_then(Value::as_bool),
            ) else {
                return Ok(());
            };
            if let Some((project, _)) = file_in_project(store, body, "folder")? {
                let found = checks::Check {
                    tool: format!("{group} task"),
                    category: if group == "test" {
                        Category::Test
                    } else {
                        Category::Build
                    },
                    id: group.to_owned(),
                    broad: true,
                    outcome: if success {
                        checks::Outcome::Pass
                    } else {
                        checks::Outcome::Fail
                    },
                    into: Vec::new(),
                };
                check(
                    store,
                    editor_source(idle),
                    found,
                    None,
                    &project.id,
                    None,
                    None,
                    Actor::Unknown,
                    now,
                )?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// What the window check saw. The project is the one you had last prompted an agent in.
pub fn stay(store: &Store, report: Report) -> Result<()> {
    const PROMPTED_MS: i64 = 4 * 3_600_000;
    let (from, to) = match report {
        Report::Here { from, to } => (from * 1000, to * 1000),
        Report::Left(at) | Report::Back(at) => (at * 1000, at * 1000),
    };
    // Typing a password isn't work.
    if crate::lock::open_since(store)?.is_some_and(|since| since <= from) {
        return Ok(());
    }
    let mut prompts = store.db.prepare(
        "SELECT occurred_at_ms, project FROM events WHERE occurred_at_ms > ?1 AND occurred_at_ms <= ?2
         AND event_type = 'human.prompt.submit' AND project IS NOT NULL
         AND json_extract(body, '$.actor') = 'human' ORDER BY occurred_at_ms, seq",
    )?;
    let prompts: Vec<(i64, String)> = prompts
        .query_map(params![from - PROMPTED_MS, to], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let before = prompts.partition_point(|(at, _)| *at <= from);
    let mut project = before.checked_sub(1).map(|i| &prompts[i].1);
    let mut start = from;
    let turns = prompts[before..].iter().map(|(at, next)| (*at, Some(next)));
    for (end, next) in turns.chain([(to, None)]) {
        if next == project {
            continue;
        }
        if let Some(project) = project.filter(|_| end > start || from == to) {
            let mut draft = match report {
                Report::Here { .. } => {
                    let mut draft = Draft::new(
                        tandem_events::PRESENCE_SOURCE,
                        "human.activity.span",
                        Actor::Human,
                        start,
                    );
                    draft.duration = Some((end - start) as u64);
                    draft.payload = json!({ "surface": "other", "activity": "other" });
                    draft
                }
                Report::Left(_) | Report::Back(_) => {
                    let mut draft = Draft::new(
                        tandem_events::PRESENCE_SOURCE,
                        "focus.sample",
                        Actor::Unknown,
                        start,
                    );
                    draft.payload =
                        json!({ "surface": "other", "focused": matches!(report, Report::Back(_)) });
                    draft
                }
            };
            draft.project = Some(project);
            store.append(draft)?;
        }
        (start, project) = (end, next);
    }
    Ok(())
}

/// The editor name from a WakaTime user agent such as `wakatime/v1.90 (linux) go1.22 vscode/1.99 vscode-wakatime/25`.
fn waka_editor(agent: &str) -> Option<String> {
    let name = agent
        .split_whitespace()
        .rev()
        .find_map(|part| part.split('/').next()?.strip_suffix("-wakatime"))?
        .to_ascii_lowercase();
    tandem_events::Slug::new(name).map(|s| s.as_str().to_owned())
}

/// One heartbeat from a WakaTime plugin, sanitized before it is stored.
/// `idle` is the reading at `now`.
pub fn wakatime(
    store: &Store,
    heartbeat: &Value,
    user_agent: &str,
    idle: Option<Reading>,
    now: i64,
) -> Result<()> {
    if text(heartbeat, "type") != Some("file") {
        return Ok(());
    }
    // wakatime-cli reads agent transcripts and reports the agent's edits as file heartbeats.
    let ai = text(heartbeat, "category") == Some("ai coding")
        || [
            "ai_session",
            "ai_line_changes",
            "ai_input_tokens",
            "ai_output_tokens",
            "ai_prompt_length",
        ]
        .iter()
        .any(|k| match heartbeat.get(*k) {
            None | Some(Value::Null) => false,
            Some(Value::Number(n)) => n.as_f64() != Some(0.0),
            Some(Value::String(s)) => !s.is_empty(),
            Some(_) => true,
        });
    let Some(seconds) = heartbeat.get("time").and_then(Value::as_f64) else {
        return Ok(());
    };
    let at = (seconds * 1000.0) as i64;
    if ai || at > now + CLOCK_TOLERANCE_MS || at < now - RETENTION_MS {
        return Ok(());
    }
    // Nobody had touched the computer for a minute: a program saved that file.
    if idle.is_some_and(|r| r.idle_ms - (now - at) > PROMPT_IDLE_MS) {
        return Ok(());
    }
    let Some((project, inside)) = file_in_project(store, heartbeat, "entity")? else {
        return Ok(());
    };
    let id = resource(store, &project, &inside);
    let source = "wakatime";
    // A plugin keeps retrying its queue until it hears back; the same heartbeat is stored once.
    let seen: bool = store.db.query_row(
        "SELECT EXISTS (SELECT 1 FROM events WHERE source = ?1 AND occurred_at_ms = ?2 AND project = ?3
         AND instr(body, ?4) > 0)",
        params![source, at, project.id, id],
        |r| r.get(0),
    )?;
    if seen {
        return Ok(());
    }
    let write = heartbeat.get("is_write").and_then(Value::as_bool) == Some(true);
    let mut payload = json!({ "entity": id, "write": write });
    if let Some(editor) = waka_editor(user_agent) {
        payload["editor"] = json!(editor);
    }
    if let Some(language) = text(heartbeat, "language").and_then(tandem_events::Label::new) {
        payload["language"] = json!(language);
    }
    let category = match text(heartbeat, "category") {
        Some("coding") => Some("coding"),
        Some("debugging") => Some("debugging"),
        Some("building") => Some("building"),
        Some("designing") => Some("designing"),
        Some("browsing" | "researching") => Some("browsing"),
        Some("writing docs" | "writing tests") => Some("writing"),
        Some("code reviewing") => Some("reviewing"),
        Some(_) => Some("other"),
        None => None,
    };
    if let Some(category) = category {
        payload["category"] = json!(category);
    }
    let mut draft = Draft::new(source, "editor.heartbeat", Actor::Unknown, at);
    draft.project = Some(&project.id);
    draft.payload = payload;
    store.append(draft)
}

#[cfg(test)]
mod tests {
    //! What the recorder produces, run through the real engine on chosen timestamps.
    use super::*;
    use std::time::Instant;
    use tandem_engine::{Ledger, Policy, Reason, Span, Totals, compute};
    use tandem_events::Event;
    use uuid::Uuid;

    const START: i64 = 1_795_903_200_000;
    const SECOND: i64 = 1_000;
    const MINUTE: i64 = 60 * SECOND;

    #[test]
    fn shell_verdicts_respect_status_across_hook_formats() {
        use checks::Outcome::*;
        let result = |response: Value, output: Value| {
            shell_outcome(
                "cursor",
                &json!({
                    "tool_input": {"command": "vitest run"},
                    "tool_response": response,
                    "tool_output": output,
                }),
                Phase::ToolOk,
            )
            .map(|(check, _)| check.outcome)
        };
        for status in [
            json!({"exitCode": 0, "timedOut": true}),
            json!({"exit_code": 1, "timed_out": true}),
            json!({"exitCode": 0, "interrupted": true}),
            json!({"exitCode": 0, "backgroundTaskId": "pending"}),
            json!({"metadata": {"exit_code": 0, "timed_out": true}}),
        ] {
            assert_eq!(result(Value::Null, json!(status.to_string())), None);
            assert_eq!(result(Value::Null, status.clone()), None);
            assert_eq!(result(status, Value::Null), None);
        }
        let passed = json!({"exitCode": 0, "stdout": "Test Files 1 passed (1)"});
        for output in [
            json!({"exit_code": 1}),
            json!({"is_error": true}),
            json!({"success": false}),
        ] {
            assert_eq!(result(passed.clone(), json!(output.to_string())), Some(Ran));
        }
        assert_eq!(result(passed, json!({"exit_code": 0})), Some(Pass));
        assert_eq!(result(Value::Null, json!({"exitCode": 1})), Some(Fail));
        assert_eq!(
            result(Value::Null, json!({"exitCode": 0, "exit_code": 1})),
            Some(Ran)
        );
        assert_eq!(
            result(Value::Null, json!({"stdout": "Test Files 1 passed (1)"})),
            Some(Ran)
        );
    }

    #[test]
    fn shell_verdicts_require_an_exit_code_or_an_unambiguous_runner_report() {
        use checks::Outcome::*;
        let result = |cmd: &str, response: Value| {
            shell_outcome(
                "codex",
                &json!({"tool_input":{"command":cmd},"tool_response":response}),
                Phase::ToolOk,
            )
            .map(|(c, _)| c.outcome)
        };
        assert_eq!(result("cargo test", json!({"exit_code":101})), Some(Fail));
        assert_eq!(
            result("cargo build", json!({"metadata":{"exit_code":0}})),
            Some(Pass)
        );
        assert_eq!(result("cargo check", json!({"exitCode":130})), Some(Ran));
        assert_eq!(result("cargo check", json!({"success":true})), Some(Ran));
        assert_eq!(
            result("cargo test", json!({"interrupted":true,"exit_code":0})),
            None
        );
        assert_eq!(
            result(
                "cargo test",
                json!({"stdout":"test result: ok. 9 passed; 0 failed;"})
            ),
            Some(Ran)
        );
        assert_eq!(
            result(
                "cargo test | tail",
                json!({"stdout":"test result: FAILED. 9 passed; 1 failed;"})
            ),
            Some(Fail)
        );
        let summary = json!({"stdout":"  Test Files  \u{1b}[32m2 passed\u{1b}[0m (2)\n"});
        assert_eq!(
            result("cd web && pnpm vitest run | tail -n 10", summary.clone()),
            Some(Pass)
        );
        assert_eq!(result("vitest | tail file", summary.clone()), Some(Ran));
        assert_eq!(result("vitest && vitest", summary), Some(Ran));
        assert_eq!(
            result(
                "vitest",
                json!({"stdout":"Test Files 1 failed | 2 passed (3)"})
            ),
            Some(Fail)
        );
        assert_eq!(
            result(
                "vitest",
                json!({"stdout":"Test Files 1 failed (1)\nTest Files 1 passed (1)"})
            ),
            Some(Ran)
        );
        assert_eq!(
            result("bun test", json!({"stderr":"2 pass\n0 fail"})),
            Some(Pass)
        );
        assert_eq!(
            result(
                "python -m unittest",
                json!({"stderr":"Ran 3 tests in 1.0s\n\nFAILED (errors=1)"})
            ),
            Some(Fail)
        );
        assert_eq!(
            result("python -m unittest", json!({"stderr":"OK"})),
            Some(Ran)
        );
        assert_eq!(shell_outcome("claude",&json!({"tool_input":{"command":"vitest run | tail"},"tool_response":{"stdout":"Test Files 1 failed (1)"}}),Phase::ToolOk).unwrap().0.outcome,Fail);
        assert_eq!(
            shell_outcome(
                "claude",
                &json!({"tool_input":{"command":"cargo test"},"tool_response":{}}),
                Phase::ToolOk
            )
            .unwrap()
            .0
            .outcome,
            Ran
        );
        assert_eq!(
            result("pytest", json!({"exit_code":2,"stdout":"FAILED"})),
            Some(Ran)
        );
        assert_eq!(result("pytest", json!({"exit_code":1})), Some(Fail));
        assert_eq!(
            result("timeout 5 cargo test", json!({"exit_code":124})),
            Some(Ran)
        );
        assert_eq!(
            result("cargo test", json!({"timed_out":true,"exit_code":0})),
            None
        );
        assert_eq!(
            result(
                "vitest",
                json!({"success":false,"stdout":"Test Files 1 passed (1)"})
            ),
            Some(Ran)
        );
    }

    #[test]
    fn reported_playwright_results_are_private_and_require_the_entire_suite() {
        let header = "Running 2 tests using 1 worker";
        let summary = |command: &str, output: &str| {
            let (check, diagnostic) = shell_outcome(
                "codex",
                &json!({
                    "tool_input":{"command":command},"tool_response":output
                }),
                Phase::ToolOk,
            )
            .unwrap();
            assert_eq!(check.outcome, checks::Outcome::Ran);
            diagnostic.unwrap()
        };
        let cmd = "pnpm exec playwright test";
        let all = format!(
            "{header}\n  ✓ 1 file › one\n  ✓ 2 file › two\n  \x1b[32m2 passed\x1b[0m (498ms)"
        );
        assert_eq!(summary(cmd, &all), "Playwright summary passed");
        assert_eq!(
            summary(
                cmd,
                &format!("{header}\n  1 failed\n    file:3:1 › second\n  1 passed (2.1s)")
            ),
            "Playwright summary failed"
        );
        for partial in [
            "2 passed (498ms)".to_owned(),
            format!("{header}\n1 passed (2.1s)"),
            format!("{header}\n1 failed\n1 passed (2.1s)"),
            format!("{header}\n1 skipped\n1 passed (1s)"),
            format!("{header}\n2 failed"),
            format!("{header}\n1 interrupted\n2 passed (1s)"),
            format!("{all}\n1 error was not a part of any test"),
            format!("{all}\n{all}"),
            format!("{header}\n2 passed (oops)"),
            format!("{header}\ntruncated output\n2 passed (1s)"),
        ] {
            assert_eq!(summary(cmd, &partial), "Playwright summary unresolved");
        }
        assert_eq!(
            summary("echo hi && playwright test", &all),
            "Playwright summary unresolved"
        );
        assert_eq!(
            summary("playwright test | tail file", &all),
            "Playwright summary unresolved"
        );
        let (verified, local) = shell_outcome(
            "codex",
            &json!({"tool_input":{"command":cmd},
            "tool_response":{"exit_code":1, "stdout":all}}),
            Phase::ToolOk,
        )
        .unwrap();
        assert_eq!(verified.outcome, checks::Outcome::Fail);
        assert_eq!(local, None);
    }

    #[test]
    fn an_open_chat_cannot_assign_new_prompts_to_a_previous_project() {
        let session = Session::new();
        let send = |at, folder: &str| {
            hook(
                &session.store,
                "claude",
                &json!({
                    "session_id":"session","hook_event_name":"UserPromptSubmit",
                    "cwd":session.folder.join("home").join(folder), "prompt":"continue"
                }),
                None,
                START + at,
            )
            .unwrap();
        };
        std::fs::create_dir_all(session.folder.join("home/other/.git")).unwrap();
        send(1, "app");
        send(2, "app/src");
        send(3, "other");
        send(4, "untracked");
        let projects = |kind: &str| {
            session
                .store
                .db
                .prepare("SELECT project FROM events WHERE event_type=?1 ORDER BY seq")
                .unwrap()
                .query_map([kind], |r| r.get::<_, String>(0))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
        };
        let prompts = projects("human.prompt.submit");
        assert_eq!(prompts.len(), 3);
        assert_eq!(prompts[0], prompts[1]);
        assert_ne!(prompts[0], prompts[2]);
        assert_eq!(
            projects("agent.run.start"),
            [prompts[0].clone(), prompts[2].clone()]
        );
        assert_eq!(projects("agent.run.end"), projects("agent.run.start"));
    }

    #[test]
    fn a_tool_workdir_cannot_link_another_projects_check_to_the_open_task() {
        let session = Session::new();
        session.claude(0, "UserPromptSubmit", json!({"prompt":"go"}));
        let other = session.folder.join("home/other");
        std::fs::create_dir_all(other.join(".git")).unwrap();
        session
            .store
            .locate(other.to_str().unwrap())
            .unwrap()
            .unwrap();
        for (i, folder) in [other, session.folder.join("home/app")]
            .into_iter()
            .enumerate()
        {
            let tool = json!({"tool_name":"Bash","tool_use_id":format!("u{i}"),
                "tool_input":{"workdir":folder,"command":"cargo test"},"tool_response":{"exit_code":i}});
            session.claude(3 * i as i64 + 1, "PreToolUse", tool.clone());
            session.claude(3 * i as i64 + 2, "PostToolUse", tool);
        }
        let results = bodies(&session, "test.result");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0]["payload"]["outcome"], "fail");
    }

    #[test]
    fn a_printed_summary_is_a_revocable_daily_count_only() {
        let session = Session::new();
        session.claude(0, "UserPromptSubmit", json!({"prompt":"go"}));
        let run = |i| {
            let tool = json!({"tool_name":"Bash","tool_use_id":format!("u{i}"),
                "tool_input":{"command":"pnpm exec playwright test private-case"},
                "tool_response":"Running 1 test using 1 worker\nprivate-output\n1 passed (5ms)"});
            session.claude(i, "PreToolUse", tool.clone());
            session.claude(i + 1, "PostToolUse", tool);
        };
        let count = || {
            session.store.db.query_row(
            "SELECT coalesce(sum(n),0) FROM recovery_hooks WHERE outcome='Playwright summary passed'",
            [],|row| row.get::<_, i64>(0)).unwrap()
        };
        run(1);
        assert_eq!(count(), 0);
        crate::recovery::consent(&session.store, true).unwrap();
        run(3);
        assert_eq!(count(), 1);
        let report =
            crate::recovery::report(&session.folder.join("state"), Span::new(START, START + 4))
                .unwrap();
        assert!(
            report.contains("0 passed, 0 failed, 1 without a result"),
            "{report}"
        );
        let checks = bodies(&session, "test.result");
        assert_eq!(checks.len(), 2);
        for row in checks {
            assert_eq!(row["payload"]["outcome"], "ran");
            assert!(!row.to_string().contains("private-"));
        }
        crate::recovery::consent(&session.store, false).unwrap();
        assert_eq!(count(), 0);
    }

    struct Session {
        store: Store,
        folder: std::path::PathBuf,
        file: String,
    }

    impl Drop for Session {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }

    impl Session {
        fn new() -> Self {
            let folder = std::env::temp_dir().join(format!("tandem-{}", Uuid::new_v4().simple()));
            let project = folder.join("home/app");
            std::fs::create_dir_all(project.join(".git")).unwrap();
            let file = project.join("lib.rs").to_string_lossy().into_owned();
            let store = Store::open(&folder.join("state"), &folder.join("home")).unwrap();
            Session {
                store,
                folder,
                file,
            }
        }

        /// A payload as one harness documents it, replayed at a chosen moment.
        fn replay(&self, harness: &str, name: &str, at: i64, idle: Option<Reading>) -> Value {
            let payload = fixture(harness, name, &self.folder);
            hook(&self.store, harness, &payload, idle, START + at).unwrap();
            payload
        }

        fn claude(&self, at: i64, event: &str, payload: Value) {
            self.claude_idle(at, event, payload, None);
        }

        /// A report with the desktop's input reading at that moment.
        fn claude_idle(&self, at: i64, event: &str, mut payload: Value, idle: Option<Reading>) {
            payload["hook_event_name"] = json!(event);
            payload["session_id"] = json!("s");
            payload["cwd"] = json!(self.folder.join("home/app"));
            hook(&self.store, "claude", &payload, idle, START + at).unwrap();
        }

        /// A tool call that takes five seconds. Each has different arguments.
        fn tool(&self, at: i64, name: &str) {
            let call = json!({"tool_name": name, "tool_use_id": format!("u{at}"),
                "tool_input": {"file_path": self.file, "n": at}});
            self.claude(at, "PreToolUse", call.clone());
            self.claude(at + 5 * SECOND, "PostToolUse", call);
        }

        /// You, composing a prompt, then an agent working for `minutes` with a call every five.
        fn agent_works(&self, minutes: i64) {
            self.claude(0, "UserPromptSubmit", json!({"prompt": "build it"}));
            for i in 0..minutes / 5 {
                let name = if i % 2 == 0 { "Edit" } else { "Read" };
                self.tool(i * 5 * MINUTE + MINUTE, name);
            }
            self.claude(minutes * MINUTE, "Stop", json!({}));
        }

        /// A file inside the project the fixtures name as their working directory.
        fn project_file(&self, inside: &str) -> String {
            self.folder
                .join("home/app")
                .join(inside)
                .to_string_lossy()
                .into_owned()
        }

        /// You reading through a file in the editor for two minutes.
        fn you_review(&self, from: i64, file: &str) {
            for i in 0..=12 {
                let body = json!({ "file": file });
                let at = START + from + i * 10 * SECOND;
                editor(&self.store, "editor-activity", &body, None, at).unwrap();
            }
        }

        fn totals(&self, policy: &Policy) -> Totals {
            let window = Span::new(START - MINUTE, START + 300 * MINUTE);
            self.ledger(policy).totals(None, window)
        }

        fn ledger(&self, policy: &Policy) -> Ledger {
            let mut statement = self
                .store
                .db
                .prepare("SELECT seq, project, body FROM events ORDER BY seq")
                .unwrap();
            let events: Vec<Event> = statement
                .query_map([], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })
                .unwrap()
                .map(|row| {
                    let (seq, project, body) = row.unwrap();
                    let project = project.and_then(|p| Uuid::parse_str(&p).ok());
                    let envelope = Store::envelope(&body, seq, Uuid::nil(), project).unwrap();
                    Event::check(envelope).unwrap()
                })
                .collect();
            compute(&events, policy, START + 300 * MINUTE)
        }

        /// The journal's event types, oldest first.
        fn kinds(&self, kind: &str) -> Vec<Value> {
            let mut statement = self
                .store
                .db
                .prepare("SELECT body FROM events WHERE event_type = ?1 ORDER BY seq")
                .unwrap();
            statement
                .query_map([kind], |r| r.get::<_, String>(0))
                .unwrap()
                .map(|body| {
                    serde_json::from_str::<Value>(&body.unwrap())
                        .unwrap()
                        .get("payload")
                        .cloned()
                        .unwrap_or(Value::Null)
                })
                .collect()
        }
    }

    /// A recorded payload, with this test's folders in place of the paths the documents show.
    fn fixture(harness: &str, name: &str, folder: &Path) -> Value {
        let raw = std::fs::read_to_string(format!(
            "{}/tests/fixtures/{harness}/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        // A path goes into JSON text, so its backslashes and quotes are escaped the way a harness sends them.
        let quoted = |path: std::path::PathBuf| {
            let text = serde_json::to_string(&path.to_string_lossy()).unwrap();
            text[1..text.len() - 1].to_string()
        };
        let text = raw
            .replace("__PROJECT__", &quoted(folder.join("home/app")))
            .replace("__HOME__", &quoted(folder.join("home")));
        serde_json::from_str(&text).unwrap()
    }

    /// The fixtures recorded for one harness.
    fn fixtures(harness: &str) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(format!(
            "{}/tests/fixtures/{harness}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
        .map(|entry| {
            entry
                .unwrap()
                .path()
                .file_stem()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| name != "SOURCE")
        .collect();
        names.sort();
        names
    }

    #[test]
    fn reviewing_the_files_an_agent_changed_lets_its_run_count_under_delegated_v2() {
        let session = Session::new();
        session.agent_works(30);
        let policy = Policy::diminishing();
        // Nothing yet: nobody has looked at the work.
        assert_eq!(session.totals(&policy).allowance_ms, 0);
        session.you_review(40 * MINUTE, &session.file);
        let totals = session.totals(&policy);
        assert!(totals.allowance_ms > 0, "{totals:?}");
        // Never more than three times your own time on the task.
        assert!(totals.allowance_ms <= 3 * (totals.direct_ms + totals.inferred_ms));
        // The published policy credits only your own time.
        assert_eq!(session.totals(&Policy::strict()).allowance_ms, 0);
    }

    #[test]
    fn working_in_an_unrelated_file_is_not_an_evaluation() {
        let session = Session::new();
        session.agent_works(30);
        let unrelated = session.file.replace("lib.rs", "notes.md");
        session.you_review(40 * MINUTE, &unrelated);
        assert_eq!(session.totals(&Policy::diminishing()).allowance_ms, 0);
    }

    #[test]
    fn waiting_at_a_permission_prompt_is_not_agent_runtime() {
        let session = Session::new();
        session.claude(0, "UserPromptSubmit", json!({"prompt": "run it"}));
        let call = json!({"tool_name": "Bash", "tool_use_id": "u",
            "tool_input": {"command": "./deploy.sh"}});
        session.claude(MINUTE, "PreToolUse", call.clone());
        session.claude(MINUTE, "PermissionRequest", call.clone());
        // Allowed three hours later.
        session.claude(181 * MINUTE, "PostToolUse", call);
        session.claude(182 * MINUTE, "Stop", json!({}));
        let wall = session.totals(&Policy::strict()).agent_wall_ms;
        assert_eq!(wall, 2 * MINUTE);
    }

    #[test]
    fn a_prompt_nobody_was_there_to_type_is_not_yours() {
        let session = Session::new();
        let mut payload = json!({"hook_event_name": "UserPromptSubmit", "session_id": "s",
            "cwd": session.folder.join("home/app"), "prompt": "nightly run"});
        assert!(is_prompt("claude", &payload));
        let idle = |idle_ms| {
            Some(Reading {
                idle_ms,
                proves_input: true,
                lately: None,
            })
        };
        hook(&session.store, "claude", &payload, idle(10 * MINUTE), START).unwrap();
        assert_eq!(session.totals(&Policy::strict()).credit_ms, 0);
        // Typed a moment ago.
        payload["session_id"] = json!("t");
        hook(&session.store, "claude", &payload, idle(0), START + MINUTE).unwrap();
        assert!(session.totals(&Policy::strict()).credit_ms > 0);
    }

    #[test]
    fn a_focused_editor_counts_only_with_input_that_is_proven() {
        let here = |idle_ms, proves_input| {
            Some(Reading {
                idle_ms,
                proves_input,
                lately: None,
            })
        };
        let credit = |route: &str, reading: Option<Reading>| {
            let session = Session::new();
            let body = json!({ "file": session.file });
            // Ten minutes of the extension reporting every 10 s.
            for i in 0..60 {
                editor(
                    &session.store,
                    route,
                    &body,
                    reading,
                    START + i * 10 * SECOND,
                )
                .unwrap();
            }
            session.totals(&Policy::strict()).credit_ms
        };
        // No reading, an unproven one, or input long ago: focus and scrolling earn nothing.
        for reading in [None, here(0, false), here(5 * MINUTE, true)] {
            assert_eq!(credit("presence", reading), 0);
            assert_eq!(credit("viewport", reading), 0);
        }
        assert!(credit("presence", here(500, true)) > 9 * MINUTE);
        assert!(credit("viewport", here(500, true)) > 9 * MINUTE);
        // Input 10 s ago shows presence, but not that this scroll was yours.
        assert!(credit("presence", here(10 * SECOND, true)) > 9 * MINUTE);
        assert_eq!(credit("viewport", here(10 * SECOND, true)), 0);
    }

    #[test]
    fn one_input_seen_by_several_samples_is_stored_once() {
        let session = Session::new();
        let body = json!({ "file": session.file });
        // One keypress, then three samples as it ages.
        for i in 0..3 {
            let reading = Some(Reading {
                idle_ms: i * 10 * SECOND + 500,
                proves_input: true,
                lately: None,
            });
            let at = START + i * 10 * SECOND;
            editor(&session.store, "presence", &body, reading, at).unwrap();
        }
        let spans: i64 = session
            .store
            .db
            .query_row(
                "SELECT count(*) FROM events WHERE event_type = 'human.activity.span'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(spans, 1);
    }

    #[test]
    fn a_denied_permission_prompt_leaves_no_tool_running() {
        let session = Session::new();
        session.claude(0, "UserPromptSubmit", json!({"prompt": "run it"}));
        let call = json!({"tool_name": "Bash", "tool_use_id": "u",
            "tool_input": {"command": "./deploy.sh"}});
        session.claude(MINUTE, "PreToolUse", call.clone());
        // PermissionRequest carries no tool_use_id.
        let mut asking = call;
        asking.as_object_mut().unwrap().remove("tool_use_id");
        session.claude(MINUTE, "PermissionRequest", asking);
        session.claude(2 * MINUTE, "Stop", json!({}));
        let open: i64 = session
            .store
            .db
            .query_row(
                "SELECT sum(CASE event_type WHEN 'agent.tool.start' THEN 1 WHEN 'agent.tool.end' THEN -1 END)
                 FROM events",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(open, 0);
    }

    #[test]
    fn a_prompt_sent_over_and_over_stops_counting_as_you() {
        let session = Session::new();
        for i in 0..60 {
            session.claude(
                i * MINUTE,
                "UserPromptSubmit",
                json!({"prompt": "check the build"}),
            );
            session.claude(i * MINUTE + 10 * SECOND, "Stop", json!({}));
        }
        // The first two bridge into about a minute and a half; the other 58 add nothing.
        let credit = session.totals(&Policy::strict()).credit_ms;
        assert!(credit <= 2 * MINUTE, "{credit}");
    }

    /// M13: saying the same thing again is not proof of software. With the desktop showing input it stays yours;
    /// without that it is kept, with no author.
    #[test]
    fn a_repeated_request_is_never_thrown_away() {
        for (idle, mine) in [(live(2 * SECOND), 5), (None, 2)] {
            let session = Session::new();
            for i in 0..5 {
                session.claude_idle(
                    i * 10 * MINUTE,
                    "UserPromptSubmit",
                    json!({"prompt": "run the tests again"}),
                    idle,
                );
                session.claude(i * 10 * MINUTE + SECOND, "Stop", json!({}));
            }
            let count = |actor: &str| -> i64 {
                session
                    .store
                    .db
                    .query_row(
                        "SELECT count(*) FROM events WHERE event_type = 'human.prompt.submit'
                         AND json_extract(body, '$.actor') = ?1",
                        [actor],
                        |r| r.get(0),
                    )
                    .unwrap()
            };
            assert_eq!((count("human"), count("unknown")), (mine, 5 - mine));
        }
    }

    #[test]
    fn plugin_occurrence_is_preserved_and_an_old_stop_cannot_close_a_new_generation() {
        let s = Session::new();
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        for (event, turn, offset) in [
            ("start", first, 0),
            ("stop", first, 150),
            ("start", second, 300),
            ("stop", first, 350),
            ("stop", second, 400),
        ] {
            let payload = json!({"session_id":"session", "cwd": s.folder.join("home/app"),"tandem_turn":turn,"tandem_at_ms":START+offset,
                                "tandem_receipt":Uuid::new_v4(), "event":event});
            hook(&s.store, "opencode", &payload, None, START + 700).unwrap();
        }
        let mut rows = s
            .store
            .db
            .prepare("SELECT occurred_at_ms FROM events ORDER BY seq")
            .unwrap();
        let times: Vec<i64> = rows
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(times, [START, START + 150, START + 300, START + 400]);
    }
    #[test]
    fn a_run_that_went_silent_is_closed_where_it_was_last_heard() {
        let session = Session::new();
        session.claude(0, "UserPromptSubmit", json!({"prompt": "one"}));
        session.tool(MINUTE, "Read");
        // Interrupted without a Stop; the next prompt comes two hours later.
        session.claude(121 * MINUTE, "UserPromptSubmit", json!({"prompt": "two"}));
        session.claude(122 * MINUTE, "Stop", json!({}));
        let wall = session.totals(&Policy::strict()).agent_wall_ms;
        assert_eq!(wall, MINUTE + 5 * SECOND + MINUTE);
    }

    fn call() -> Value {
        json!({"tool_name": "Bash", "tool_use_id": "u", "tool_input": {"command": "./deploy.sh"}})
    }

    fn live(idle_ms: i64) -> Option<Reading> {
        Some(Reading {
            idle_ms,
            proves_input: true,
            lately: None,
        })
    }

    /// The permission prompt for a call, as the default mode shows it.
    fn asks(session: &Session, at: i64, call: &Value) {
        let mut asking = call.clone();
        asking["permission_mode"] = json!("default");
        session.claude(at, "PermissionRequest", asking);
    }

    /// The human decisions in the journal: when each was recorded and what it was.
    fn decisions(session: &Session) -> Vec<(i64, String)> {
        let mut statement = session
            .store
            .db
            .prepare("SELECT occurred_at_ms, body FROM events WHERE event_type = 'human.intervention' ORDER BY seq")
            .unwrap();
        statement
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
            .unwrap()
            .map(|row| {
                let (at, body) = row.unwrap();
                let value: Value = serde_json::from_str(&body).unwrap();
                (at, value["payload"]["kind"].as_str().unwrap().to_owned())
            })
            .collect()
    }

    fn prompt(session: &Session) {
        session.claude(0, "UserPromptSubmit", json!({"prompt": "deploy it"}));
    }

    #[test]
    fn a_prompt_you_allow_is_your_approval_at_your_last_input_after_it() {
        let session = Session::new();
        prompt(&session);
        session.claude(MINUTE, "PreToolUse", call());
        asks(&session, MINUTE, &call());
        // You clicked Allow 10 s after the prompt. The command ran for three minutes, so the last input the desktop
        // saw is that click.
        session.claude_idle(
            4 * MINUTE,
            "PostToolUse",
            call(),
            live(3 * MINUTE - 10 * SECOND),
        );
        session.claude(5 * MINUTE, "Stop", json!({}));
        assert_eq!(
            decisions(&session),
            [(START + MINUTE + 10 * SECOND, "approve".to_owned())]
        );
    }

    #[test]
    fn a_tool_that_ran_without_asking_is_nobodys_decision() {
        let session = Session::new();
        prompt(&session);
        session.claude(MINUTE, "PreToolUse", call());
        // Allowed by a rule, so no prompt came: the input seen afterwards decided nothing.
        session.claude_idle(2 * MINUTE, "PostToolUse", call(), live(5 * SECOND));
        session.claude(3 * MINUTE, "Stop", json!({}));
        assert!(decisions(&session).is_empty());
    }

    #[test]
    fn a_prompt_decided_by_a_policy_or_classifier_is_not_yours() {
        for mode in [
            json!("auto"),
            json!("bypassPermissions"),
            json!("dontAsk"),
            json!("plan"),
            Value::Null,
        ] {
            let session = Session::new();
            prompt(&session);
            session.claude(MINUTE, "PreToolUse", call());
            let mut asking = call();
            asking["permission_mode"] = mode.clone();
            session.claude(MINUTE, "PermissionRequest", asking);
            session.claude_idle(2 * MINUTE, "PostToolUse", call(), live(5 * SECOND));
            session.claude(3 * MINUTE, "Stop", json!({}));
            assert!(decisions(&session).is_empty(), "{mode}");
        }
    }

    #[test]
    fn input_that_came_before_the_prompt_or_cannot_be_proven_records_nothing() {
        // The last input was before the prompt appeared.
        let before = Session::new();
        prompt(&before);
        before.claude(MINUTE, "PreToolUse", call());
        asks(&before, MINUTE, &call());
        before.claude_idle(2 * MINUTE, "PostToolUse", call(), live(2 * MINUTE));
        before.claude(3 * MINUTE, "Stop", json!({}));
        assert!(decisions(&before).is_empty());

        // A reading that doesn't prove input (an older Wayland protocol, say).
        let unproven = Session::new();
        prompt(&unproven);
        unproven.claude(MINUTE, "PreToolUse", call());
        asks(&unproven, MINUTE, &call());
        let unproven_reading = Some(Reading {
            idle_ms: 10 * SECOND,
            proves_input: false,
            lately: None,
        });
        unproven.claude_idle(2 * MINUTE, "PostToolUse", call(), unproven_reading);
        unproven.claude(3 * MINUTE, "Stop", json!({}));
        assert!(decisions(&unproven).is_empty());

        // No daemon answered, so there is no reading at all.
        let unknown = Session::new();
        prompt(&unknown);
        unknown.claude(MINUTE, "PreToolUse", call());
        asks(&unknown, MINUTE, &call());
        unknown.claude_idle(2 * MINUTE, "PostToolUse", call(), None);
        unknown.claude(3 * MINUTE, "Stop", json!({}));
        assert!(decisions(&unknown).is_empty());
    }

    #[test]
    fn a_prompt_you_deny_records_no_decision_it_cannot_show() {
        let session = Session::new();
        prompt(&session);
        session.claude(MINUTE, "PreToolUse", call());
        asks(&session, MINUTE, &call());
        // Nothing ran, and the hooks don't say whether the denial was yours, so nothing is recorded.
        session.claude(2 * MINUTE, "Stop", json!({}));
        assert!(decisions(&session).is_empty());
    }

    #[test]
    fn an_aborted_tool_is_your_interrupt_only_with_input_just_before_it() {
        let aborted = json!({"tool_name": "Bash", "tool_use_id": "u", "is_interrupt": true,
            "tool_input": {"command": "./deploy.sh"}});
        let session = Session::new();
        prompt(&session);
        session.claude(MINUTE, "PreToolUse", call());
        session.claude_idle(
            MINUTE + 10 * SECOND,
            "PostToolUseFailure",
            aborted.clone(),
            live(2 * SECOND),
        );
        assert_eq!(
            decisions(&session),
            [(START + MINUTE + 8 * SECOND, "interrupt".to_owned())]
        );

        let idle = Session::new();
        prompt(&idle);
        idle.claude(MINUTE, "PreToolUse", call());
        idle.claude_idle(
            MINUTE + 10 * SECOND,
            "PostToolUseFailure",
            aborted,
            live(60 * SECOND),
        );
        assert!(decisions(&idle).is_empty());
    }

    #[test]
    fn a_single_approval_does_not_satisfy_delegated_v2_evaluation() {
        let session = Session::new();
        session.agent_works(10);
        // A follow-up prompt starts a second run in the same session. Its one command asks two minutes later and is
        // allowed. The approval is more than two minutes after the prompt, so no bridge joins them: the only task time
        // after the first run is the prompt's own 20 s and the approval's 20 s, under the 60 s minimum.
        session.claude(
            12 * MINUTE,
            "UserPromptSubmit",
            json!({"prompt": "now deploy"}),
        );
        session.claude(14 * MINUTE, "PreToolUse", call());
        asks(&session, 14 * MINUTE, &call());
        session.claude_idle(15 * MINUTE, "PostToolUse", call(), live(30 * SECOND));
        session.claude(16 * MINUTE, "Stop", json!({}));
        assert_eq!(decisions(&session).len(), 1);
        assert_eq!(session.totals(&Policy::diminishing()).allowance_ms, 0);
        let ledger = session.ledger(&Policy::diminishing());
        assert!(
            ledger
                .findings
                .iter()
                .any(|f| f.reason == Reason::TaskPendingEval)
        );
    }

    #[test]
    fn a_prompt_and_an_approval_within_two_minutes_leave_the_agent_wait_uncredited() {
        let session = Session::new();
        session.agent_works(10);
        session.claude(
            12 * MINUTE,
            "UserPromptSubmit",
            json!({"prompt": "now deploy"}),
        );
        session.claude(13 * MINUTE, "PreToolUse", call());
        asks(&session, 13 * MINUTE, &call());
        session.claude_idle(14 * MINUTE, "PostToolUse", call(), live(30 * SECOND));
        session.claude(15 * MINUTE, "Stop", json!({}));
        assert_eq!(decisions(&session).len(), 1);
        assert_eq!(session.totals(&Policy::diminishing()).allowance_ms, 0);
    }

    /// The wait between a prompt and an approval is the agent's: only the two moments of yours count.
    #[test]
    fn strict_credits_only_the_prompt_and_the_approval_themselves() {
        let session = Session::new();
        prompt(&session);
        session.claude(10 * SECOND, "PreToolUse", call());
        asks(&session, 10 * SECOND, &call());
        session.claude_idle(110 * SECOND, "PostToolUse", call(), live(10 * SECOND));
        session.claude(200 * SECOND, "Stop", json!({}));
        assert_eq!(decisions(&session).len(), 1);
        // 20 s from the prompt and 20 s from the approval.
        assert_eq!(session.totals(&Policy::strict()).credit_ms, 40 * SECOND);
    }

    /// "Continue" and two approvals add up to 60 s, but bare clicks don't count toward an evaluation (PRD 8.1).
    #[test]
    fn a_follow_up_prompt_and_two_approvals_are_not_an_evaluation() {
        let session = Session::new();
        session.agent_works(10);
        session.claude(
            12 * MINUTE,
            "UserPromptSubmit",
            json!({"prompt": "now deploy"}),
        );
        session.claude(13 * MINUTE, "PreToolUse", call());
        asks(&session, 13 * MINUTE, &call());
        session.claude_idle(14 * MINUTE, "PostToolUse", call(), live(30 * SECOND));
        session.claude(15 * MINUTE, "PreToolUse", call());
        asks(&session, 15 * MINUTE, &call());
        session.claude_idle(16 * MINUTE, "PostToolUse", call(), live(30 * SECOND));
        session.claude(17 * MINUTE, "Stop", json!({}));
        assert_eq!(decisions(&session).len(), 2);
        assert_eq!(session.totals(&Policy::diminishing()).allowance_ms, 0);
    }

    #[test]
    fn interruption_window_boundaries_and_proof() {
        let now = START + 10 * MINUTE;
        let live = |idle_ms| {
            Some(Reading {
                idle_ms,
                proves_input: true,
                lately: None,
            })
        };
        // Input just now, or exactly at the 5 s edge, is an interruption at the input's own time.
        assert_eq!(interrupt_at(now, live(0)), Some(now));
        assert_eq!(interrupt_at(now, live(5_000)), Some(now - 5_000));
        // One millisecond past the window, unproven input, and no reading: none is.
        assert_eq!(interrupt_at(now, live(5_001)), None);
        assert_eq!(
            interrupt_at(
                now,
                Some(Reading {
                    idle_ms: 0,
                    proves_input: false,
                    lately: None,
                })
            ),
            None
        );
        assert_eq!(interrupt_at(now, None), None);
    }

    #[test]
    fn approval_must_follow_the_prompt_and_not_the_future() {
        let asked = START;
        let now = asked + 10 * SECOND;
        let live = |idle_ms| {
            Some(Reading {
                idle_ms,
                proves_input: true,
                lately: None,
            })
        };
        // Input after the prompt and up to now is the approval, placed at the input's own time.
        assert_eq!(approval_at(asked, now, live(0)), Some(now));
        assert_eq!(approval_at(asked, now, live(9_999)), Some(asked + 1));
        // Input exactly when the prompt appeared is not after it.
        assert_eq!(approval_at(asked, now, live(10_000)), None);
        // Input before the prompt, or timestamped in the future, is not an approval.
        assert_eq!(approval_at(asked, now, live(10_001)), None);
        assert_eq!(approval_at(asked, now, live(-1)), None);
        assert_eq!(approval_at(asked, now, None), None);
    }

    /// Codex reports each call before and after it, so a run's tools, its wait and the files its patches named are
    /// all there, with nothing about the calls themselves kept.
    #[test]
    fn a_codex_run_reports_its_calls_and_the_files_it_patched() {
        let session = Session::new();
        session.replay("codex", "session_start", 0, None);
        session.replay("codex", "user_prompt_submit", MINUTE, live(0));
        session.replay("codex", "pre_tool_use_bash", 2 * MINUTE, None);
        session.replay("codex", "permission_request", 2 * MINUTE, None);
        // Allowed at the keyboard five minutes later.
        session.replay("codex", "post_tool_use_bash", 7 * MINUTE, live(0));
        session.replay("codex", "pre_tool_use_patch", 8 * MINUTE, None);
        // A review records a call that never runs: no timing, and no PostToolUse follows it.
        session.replay("codex", "pre_tool_use_review", 8 * MINUTE, None);
        session.replay("codex", "post_tool_use_patch", 9 * MINUTE, None);
        let stop = session.replay("codex", "stop", 10 * MINUTE, None);

        let started = session.kinds("agent.tool.start");
        let ended = session.kinds("agent.tool.end");
        assert_eq!(started.len(), 2, "{started:?}");
        // The call that asked for permission is closed when it waits, and again when it finishes.
        assert_eq!(ended.len(), 3, "{ended:?}");
        assert_eq!(
            started
                .iter()
                .map(|p| p["tool"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["shell", "edit"]
        );
        // Codex documents no result for a finished call, so it says only that the call ended.
        for end in &ended {
            assert_eq!(end["result"].as_str(), Some("unknown"));
        }
        // Every call that started is the same call that ended, by its own id.
        let ids = |rows: &[Value]| -> Vec<String> {
            let mut out: Vec<String> = rows
                .iter()
                .map(|p| p["operation_id"].as_str().unwrap().to_owned())
                .collect();
            out.sort();
            out.dedup();
            out
        };
        assert_eq!(ids(&started), ids(&ended));
        assert_eq!(session.kinds("agent.wait.start").len(), 1);
        // The wait closes once, when the call it blocked runs.
        assert_eq!(session.kinds("agent.wait.end").len(), 1);
        let changed = session.kinds("artifact.change");
        // The patch renames lib.rs and adds a note: the file it was, the file it becomes, and the new one.
        assert_eq!(changed.len(), 3, "{changed:?}");
        let mut resources: Vec<&str> = changed
            .iter()
            .map(|c| c["resource"].as_str().unwrap())
            .collect();
        resources.sort();
        resources.dedup();
        assert_eq!(resources.len(), 3, "{changed:?}");
        for change in &changed {
            assert!(change.get("lines_added").is_none(), "{change:?}");
        }
        // A command with no reported exit code is a run command, never a passed check.
        let checks = session.kinds("test.result");
        assert_eq!(checks.len(), 1, "{checks:?}");
        assert_eq!(checks[0]["outcome"].as_str(), Some("ran"));
        assert_eq!(
            session.kinds("human.intervention"),
            [json!({ "kind": "approve" })]
        );
        let ends = session.kinds("agent.run.end");
        assert_eq!(ends[0]["status"].as_str(), Some("completed"));
        assert_eq!(
            ends[0]["visible_words"].as_u64(),
            Some(
                stop["last_assistant_message"]
                    .as_str()
                    .unwrap()
                    .split_whitespace()
                    .count() as u64
            )
        );
        // Your reading of the file the patch renamed its work into is the evaluation that lets the run qualify.
        let policy = Policy::diminishing();
        assert_eq!(session.totals(&policy).allowance_ms, 0);
        session.you_review(12 * MINUTE, &session.project_file("src/kernel.rs"));
        assert!(session.totals(&policy).allowance_ms > 0);
    }

    /// An interrupted Codex turn ends as yours to stop, and nothing after it counts as runtime.
    #[test]
    fn an_interrupted_codex_turn_ends_the_run() {
        let session = Session::new();
        session.replay("codex", "user_prompt_submit", MINUTE, live(0));
        session.replay("codex", "interrupt", 3 * MINUTE, None);
        let ends = session.kinds("agent.run.end");
        assert_eq!(ends.len(), 1);
        assert_eq!(ends[0]["status"].as_str(), Some("interrupted"));
        // Codex's SessionEnd then has no run left to close.
        session.replay("codex", "session_end", 4 * MINUTE, None);
        assert_eq!(session.kinds("agent.run.end").len(), 1);
    }

    #[test]
    fn shell_verdicts_keep_cursor_tool_activity_when_a_check_times_out() {
        let session = Session::new();
        session.replay("cursor", "before_submit_prompt", MINUTE, live(0));
        let mut payload = fixture("cursor", "post_tool_use_shell", &session.folder);
        payload["tool_output"] = json!(r#"{"exitCode":0,"timedOut":true}"#);
        hook(&session.store, "cursor", &payload, None, START + 5 * MINUTE).unwrap();
        assert_eq!(session.kinds("agent.tool.end").len(), 1);
        assert!(session.kinds("test.result").is_empty());
    }

    /// Cursor says nothing before a call runs, but hands over its length, its exit code and its edits.
    #[test]
    fn a_cursor_run_places_its_calls_and_records_its_edits() {
        let session = Session::new();
        session.replay("cursor", "before_submit_prompt", MINUTE, live(0));
        session.replay("cursor", "post_tool_use_shell", 5 * MINUTE, None);
        session.replay("cursor", "post_tool_use_write", 7 * MINUTE, None);
        session.replay("cursor", "after_file_edit", 7 * MINUTE, None);
        session.replay("cursor", "post_tool_use_failure", 9 * MINUTE, None);
        session.replay(
            "cursor",
            "post_tool_use_denied",
            9 * MINUTE + 30 * SECOND,
            None,
        );
        session.replay("cursor", "stop", 10 * MINUTE, None);

        let started = session.kinds("agent.tool.start");
        let ended = session.kinds("agent.tool.end");
        assert_eq!(ended.len(), 4, "{ended:?}");
        assert_eq!(started.len(), 4);
        // Cursor reports a call only once it has ended, so each start is the documented duration before it.
        let at = |kind: &str| -> Vec<i64> {
            let mut statement = session
                .store
                .db
                .prepare("SELECT occurred_at_ms FROM events WHERE event_type = ?1 ORDER BY seq")
                .unwrap();
            statement
                .query_map([kind], |r| r.get(0))
                .unwrap()
                .map(|v| v.unwrap())
                .collect()
        };
        let (start_ms, end_ms) = (at("agent.tool.start"), at("agent.tool.end"));
        let durations = [14200, 32000, 30000, 200];
        for ((start, end), ms) in start_ms.iter().zip(&end_ms).zip(&durations) {
            assert_eq!(end - start, *ms, "a call of {ms} ms");
        }
        for (start, end) in started.iter().zip(&ended) {
            assert_eq!(start["operation_id"], end["operation_id"]);
        }
        assert_eq!(
            ended
                .iter()
                .map(|e| e["result"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["ok", "ok", "error", "unknown"]
        );
        // The exit code Cursor reports for the shell call is the check.
        let checks = session.kinds("test.result");
        assert_eq!(
            checks.first().and_then(|c| c["outcome"].as_str()),
            Some("pass"),
            "{checks:?}"
        );
        assert_eq!(checks.len(), 1);
        // One file, reported twice: by the write and by the edit event that followed it.
        let changed = session.kinds("artifact.change");
        assert_eq!(changed.len(), 2, "{changed:?}");
        // Cursor's permission hooks fail closed on an unexpected reply, so Tandem registers none: no waits.
        assert!(session.kinds("agent.wait.start").is_empty());
        assert_eq!(
            session.kinds("agent.run.end")[0]["status"].as_str(),
            Some("completed")
        );
        let policy = Policy::diminishing();
        session.you_review(12 * MINUTE, &session.file);
        assert!(session.totals(&policy).allowance_ms > 0);
    }

    /// A cancelled Cursor call is yours to have stopped, and closes the run.
    #[test]
    fn a_cancelled_cursor_call_is_your_interrupt() {
        let session = Session::new();
        session.replay("cursor", "before_submit_prompt", MINUTE, live(0));
        session.replay("cursor", "post_tool_use_interrupted", 4 * MINUTE, live(0));
        assert_eq!(
            session.kinds("human.intervention"),
            [json!({ "kind": "interrupt" })]
        );
        assert_eq!(
            session.kinds("agent.run.end")[0]["status"].as_str(),
            Some("interrupted")
        );
    }

    /// A session that closes without a stop says how it ended, in the one event it has.
    #[test]
    fn a_cursor_session_end_says_how_the_run_ended() {
        for (fixture_name, status) in [
            ("session_end", "completed"),
            ("session_end_aborted", "interrupted"),
        ] {
            let session = Session::new();
            session.replay("cursor", "before_submit_prompt", MINUTE, live(0));
            session.replay("cursor", fixture_name, 3 * MINUTE, None);
            let ends = session.kinds("agent.run.end");
            assert_eq!(ends.len(), 1, "{fixture_name}");
            assert_eq!(ends[0]["status"].as_str(), Some(status), "{fixture_name}");
        }
    }

    /// The same run, reported by two harnesses with the same names for the same moments, earns the same. Codex and
    /// Claude Code are the case: the brand on the event must not change the credit.
    #[test]
    fn which_harness_reported_a_run_does_not_change_the_credit() {
        let run = |source: &str| {
            let session = Session::new();
            let folder = session.folder.clone();
            let call = |name: &str, at: i64, idle: Option<Reading>| {
                let payload = fixture("codex", name, &folder);
                hook(&session.store, source, &payload, idle, START + at).unwrap();
            };
            call("user_prompt_submit", MINUTE, live(0));
            call("pre_tool_use_bash", 2 * MINUTE, None);
            call("permission_request", 2 * MINUTE, None);
            call("post_tool_use_bash", 7 * MINUTE, live(0));
            call("pre_tool_use_patch", 8 * MINUTE, None);
            call("post_tool_use_patch", 9 * MINUTE, None);
            call("stop", 10 * MINUTE, None);
            session.you_review(12 * MINUTE, &session.file);
            (
                session.totals(&Policy::strict()),
                session.totals(&Policy::diminishing()),
            )
        };
        let codex = run("codex");
        let claude = run("claude");
        assert_eq!(codex.0.credit_ms, claude.0.credit_ms);
        assert_eq!(codex.0.agent_wall_ms, claude.0.agent_wall_ms);
        assert_eq!(codex.1.allowance_ms, claude.1.allowance_ms);
        assert!(codex.1.allowance_ms > 0);
    }

    /// Text planted in every free-text field of the recorded payloads. None of it may be kept.
    const CANARIES: [&str; 7] = [
        "PROMPT-SECRET",
        "__TEST_SECRET__",
        "__PATCH_SECRET__",
        "__REPLY_SECRET__",
        "__EDIT_SECRET__",
        "__FAIL_SECRET__",
        "__USER_EMAIL__",
    ];

    /// Every payload each harness documents, replayed: what reaches the journal is a closed type, a hash and a
    /// bounded number, so a canary in a prompt, a command, a reply, an email or a patch appears nowhere.
    #[test]
    fn no_reported_payload_leaves_a_canary_behind() {
        for harness in ["codex", "cursor"] {
            let session = Session::new();
            for (index, name) in fixtures(harness).into_iter().enumerate() {
                let payload = fixture(harness, &name, &session.folder);
                // Each harness's session is separate, so its journal rows are not hidden by the other's.
                let at = START
                    + if harness == "codex" { 0 } else { 60 * MINUTE }
                    + index as i64 * MINUTE;
                hook(&session.store, harness, &payload, live(0), at).unwrap();
                // The editor reports one of the files these payloads name, as a hook would.
                editor(
                    &session.store,
                    "editor-activity",
                    &json!({ "file": session.file }),
                    None,
                    at + SECOND,
                )
                .unwrap();
            }
            let rows: Vec<String> = session
                .store
                .db
                .prepare("SELECT body FROM events")
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .map(|row| row.unwrap())
                .collect();
            let journal = std::fs::read(session.store.state.join("recorder.sqlite3")).unwrap();
            for canary in CANARIES {
                for row in &rows {
                    assert!(!row.contains(canary), "{harness}/{canary} sits in {row}");
                }
                assert!(
                    journal
                        .windows(canary.len())
                        .all(|window| window != canary.as_bytes()),
                    "{harness}/{canary} sits in the journal file"
                );
            }
        }
    }

    /// Ids, times, durations and hashes change every run, so a golden compares the shape of what was written:
    /// every field name, event type, closed label and number stays, and every long run of hex digits, which is
    /// what an id, a hash or a time looks like, becomes `#`.
    fn blanked(text: &str) -> String {
        let volatile = |c: char| c.is_ascii_hexdigit() || c == '-';
        let mut out = String::with_capacity(text.len());
        let mut run = String::new();
        for c in text.chars() {
            if volatile(c) {
                run.push(c);
                continue;
            }
            if run.len() >= 12 {
                out.push('#');
            } else {
                out.push_str(&run);
            }
            run.clear();
            out.push(c);
        }
        if run.len() >= 12 {
            out.push('#');
        } else {
            out.push_str(&run);
        }
        out
    }

    /// Only strings hold ids. Numbers are the times and counts the replay fixes, so they are kept as written.
    fn blanked_value(value: Value) -> Value {
        match value {
            Value::String(text) => Value::String(blanked(&text)),
            Value::Array(items) => Value::Array(items.into_iter().map(blanked_value).collect()),
            Value::Object(fields) => Value::Object(
                fields
                    .into_iter()
                    .map(|(key, item)| (key, blanked_value(item)))
                    .collect(),
            ),
            other => other,
        }
    }

    /// The events one replay wrote, in the order they were stored.
    fn written(store: &Store) -> Vec<Value> {
        store
            .db
            .prepare("SELECT event_type, body FROM events ORDER BY seq")
            .unwrap()
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .unwrap()
            .map(|row| {
                let (kind, body) = row.unwrap();
                json!({
                    "type": kind,
                    "body": blanked_value(serde_json::from_str(&body).unwrap()),
                })
            })
            .collect()
    }

    /// What the fixtures produce with nothing switched on, kept as a file per harness. A run of them is one
    /// session, so the list holds the whole conversation: a prompt, the calls, the patched files, the editor's
    /// own report of one of them. The extractor may only ever add `feature.record` rows to this.
    #[test]
    fn a_replay_writes_the_events_on_record() {
        let write = std::env::var("TANDEM_GOLDEN").is_ok();
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden");
        for harness in ["codex", "cursor"] {
            let session = Session::new();
            let names = fixtures(harness);
            for (index, name) in names.iter().enumerate() {
                let payload = fixture(harness, name, &session.folder);
                // Each harness's session is separate, so one run's rows are not hidden by the other's.
                let at = START
                    + if harness == "codex" { 0 } else { 60 * MINUTE }
                    + index as i64 * MINUTE;
                hook(&session.store, harness, &payload, live(0), at).unwrap();
                editor(
                    &session.store,
                    "editor-activity",
                    &json!({ "file": session.file }),
                    None,
                    at + SECOND,
                )
                .unwrap();
            }
            let found = written(&session.store);
            assert!(
                !found.iter().any(|row| row["type"] == "feature.record"),
                "{harness} wrote a feature record while nothing was switched on"
            );
            let path = folder.join(format!("{harness}.json"));
            let text = serde_json::to_string_pretty(&found).unwrap() + "\n";
            if write {
                std::fs::create_dir_all(&folder).unwrap();
                std::fs::write(&path, &text).unwrap();
            } else {
                let want = std::fs::read_to_string(&path)
                    .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
                assert_eq!(
                    want.replace('\r', "").trim(),
                    text.trim(),
                    "{harness} writes other events than the ones on record"
                );
            }
            assert!(!found.is_empty(), "{harness} wrote nothing at all");
        }
    }

    /// One prompt and the edits that follow it, each harness in the shape it documents. Every text field holds a
    /// canary, including the ones the extractor reads: a reply to a prompt is not a record's business.
    fn conversation(store: &Store, harness: &str, root: &str, file: &str, at: i64) {
        let report = |step: i64, payload: Value| {
            hook(store, harness, &payload, live(0), at + step * SECOND).unwrap();
        };
        match harness {
            "claude" => {
                report(
                    0,
                    json!({"hook_event_name": "UserPromptSubmit", "session_id": "s", "cwd": root,
                           "prompt": "the login redirect PROMPT-SECRET sends twice: fix it and test"}),
                );
                let edit = json!({"hook_event_name": "PreToolUse", "session_id": "s", "cwd": root,
                                  "tool_name": "Edit", "tool_use_id": "u1",
                                  "tool_input": {"file_path": file,
                                                 "old_string": "let old = 1; // __EDIT_SECRET__"}});
                report(1, edit.clone());
                let mut done = edit;
                done["hook_event_name"] = json!("PostToolUse");
                done["tool_response"] = json!({"structuredPatch": [{
                    "oldStart": 3, "oldLines": 2, "newStart": 3, "newLines": 3,
                    "lines": [" kept", "-let old = 1; // __PATCH_SECRET__",
                              "+let new = 2;", "+let third = 3;"]}]});
                report(2, done);
            }
            "codex" => {
                report(
                    0,
                    json!({"hook_event_name": "UserPromptSubmit", "session_id": "cx", "cwd": root,
                           "model": "gpt-5.3-codex",
                           "prompt": "PROMPT-SECRET again: move the kernel and write it down, then test"}),
                );
                report(
                    1,
                    json!({"hook_event_name": "PostToolUse", "session_id": "cx", "cwd": root,
                           "tool_name": "apply_patch", "tool_use_id": "cx-1",
                           "tool_input": {"command": "*** Begin Patch\n\
                                *** Update File: src/lib.rs\n*** Move to: src/kernel.rs\n@@\n\
                                -let old = 1; // __PATCH_SECRET__\n+let new = 2;\n\
                                *** Add File: docs/notes.md\n+A note mentioning __REPLY_SECRET__.\n\
                                *** End Patch"},
                           "tool_response": {"output": "Success"}}),
                );
            }
            _ => {
                report(
                    0,
                    json!({"hook_event_name": "beforeSubmitPrompt", "conversation_id": "cr",
                           "workspace_roots": [root], "cursor_version": "1.7.2",
                           "prompt": "PROMPT-SECRET: the redirect is wrong twice over"}),
                );
                report(
                    1,
                    json!({"hook_event_name": "afterFileEdit", "conversation_id": "cr",
                           "workspace_roots": [root], "file_path": file,
                           "edits": [{"old_string": "let old = 1; // __EDIT_SECRET__",
                                      "new_string": "let new = 2; // __FAIL_SECRET__"}]}),
                );
            }
        }
    }

    /// Every string a value holds, however deep. A record is only private if all of them are closed names.
    fn leaves(value: &Value, out: &mut Vec<String>) {
        match value {
            Value::String(text) => out.push(text.clone()),
            Value::Array(items) => items.iter().for_each(|item| leaves(item, out)),
            Value::Object(fields) => fields.values().for_each(|item| leaves(item, out)),
            _ => {}
        }
    }

    /// In-process p95 with the real 25 ms extractor default, excluding binary startup. Keep timed
    /// reports separate from semantic and privacy assertions, which must be deterministic under load.
    #[test]
    #[cfg_attr(
        windows,
        ignore = "hosted Windows runners take 150 ms and more; measure on a real machine"
    )]
    fn a_hook_answers_within_its_bound_with_extraction_on() {
        let rounds = 120usize;
        let body = "Trace the request through the router, then the cookie signing, then the callback handler. ";
        let took = |session: &Session, on: bool| -> Vec<u128> {
            session
                .store
                .set_meta(crate::features::SWITCH, on.then_some("on"))
                .unwrap();
            let mut spent = Vec::with_capacity(rounds);
            for round in 0..rounds {
                let payload = json!({
                    "hook_event_name": "UserPromptSubmit",
                    "session_id": format!("bound-{round}"),
                    "cwd": session.folder.join("home/app"),
                    "prompt": format!("{}Why does the login redirect loop back to itself on the second attempt, and what would the cheapest check be in the session middleware? Note {round}.", body.repeat(6)),
                });
                let began = Instant::now();
                // Include the CLI's single durable commit per report in the timing.
                crate::atomically(&session.store, || {
                    hook(
                        &session.store,
                        "claude",
                        &payload,
                        None,
                        START + (round as i64 + 1) * (MINUTE + SECOND),
                    )
                })
                .unwrap();
                spent.push(began.elapsed().as_micros());
            }
            spent.sort_unstable();
            spent
        };
        let p95 = |spent: &[u128]| spent[spent.len() * 95 / 100];
        let made = |store: &Store, event_type: &str| -> i64 {
            store
                .db
                .query_row(
                    "SELECT count(*) FROM events WHERE event_type = ?1",
                    [event_type],
                    |r| r.get(0),
                )
                .unwrap()
        };

        let quiet = Session::new();
        let off = took(&quiet, false);
        let busy = Session::new();
        let on = features::with_default_hook_budget(|| took(&busy, true));
        let read = made(&busy.store, "feature.record");
        eprintln!(
            "hook: {rounds} calls/mode, p95 off={} us on={} us; feature records {read}/{rounds}; {} ms extractor budget, 50 ms in-process p95 limit",
            p95(&off),
            p95(&on),
            features::DEFAULT_EXTRACTION_BUDGET.as_millis()
        );
        assert!(
            read as usize > rounds / 2,
            "extraction wrote {read} records out of {rounds} reports"
        );
        assert_eq!(
            made(&quiet.store, "feature.record"),
            0,
            "the switch off still read text"
        );
        for session in [&quiet, &busy] {
            assert_eq!(
                made(&session.store, "human.prompt.submit"),
                rounds as i64,
                "fast because ordinary prompt events were dropped"
            );
        }
        assert!(
            p95(&off) < 50_000 && p95(&on) < 50_000,
            "p95 was {} us with nothing switched on and {} us with extraction on, over {rounds} reports each",
            p95(&off),
            p95(&on)
        );
    }

    /// With the switch on, only valid local feature records are added, not the input text.
    #[test]
    fn switching_it_on_adds_records_and_writes_no_text() {
        for harness in ["claude", "codex", "cursor"] {
            let off = Session::new();
            let root = off.folder.join("home/app").to_string_lossy().into_owned();
            conversation(&off.store, harness, &root, &off.file, START);
            let mut plain = written(&off.store);
            plain.retain(|row| row["type"] != "feature.record");

            let on = Session::new();
            let root = on.folder.join("home/app").to_string_lossy().into_owned();
            on.store.set_meta(features::SWITCH, Some("on")).unwrap();
            conversation(&on.store, harness, &root, &on.file, START);
            let every = written(&on.store);
            let mut other = every.clone();
            other.retain(|row| row["type"] != "feature.record");
            assert_eq!(
                plain, other,
                "{harness} changed an event that was already written with the switch off"
            );
            assert!(
                !every.iter().any(|row| row["type"] == "source.health"),
                "{harness} reported a fault while extracting"
            );

            let rows: Vec<Value> = on
                .store
                .db
                .prepare("SELECT body FROM events WHERE event_type = 'feature.record' ORDER BY seq")
                .unwrap()
                .query_map([], |r| r.get::<_, String>(0))
                .unwrap()
                .map(|row| serde_json::from_str(&row.unwrap()).unwrap())
                .collect();
            // One record per prompt and per file a patch moved: Codex moves two.
            let moved = if harness == "codex" { 2 } else { 1 };
            assert_eq!(rows.len(), 1 + moved, "{harness} wrote {rows:?}");
            let rows_text: Vec<String> = rows
                .iter()
                .map(|row| row.to_string())
                .chain(every.iter().map(|row| row.to_string()))
                .collect();
            let mut words = Vec::new();
            let mut structural: Vec<String> = Vec::new();
            for body in &rows {
                let record = &body["payload"];
                assert_eq!(
                    record["event_id"], body["event_id"],
                    "a record names an event other than itself"
                );
                assert_eq!(
                    record["project_id"], body["project_id"],
                    "a record names a project other than its envelope's"
                );
                assert!(
                    record["source_event_ids"].is_null(),
                    "a record claims sources it cannot name"
                );
                let mut held = Vec::new();
                leaves(record, &mut held);
                for text in held {
                    let closed = text.len() <= 48
                        && text.chars().all(|c| {
                            c.is_ascii_lowercase()
                                || c.is_ascii_digit()
                                || matches!(c, '-' | '_' | '.' | ':')
                        })
                        && !text.contains("__");
                    let made_here = Uuid::parse_str(&text).is_ok()
                        || text.strip_prefix("sha256:").is_some_and(|hex| {
                            hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())
                        });
                    assert!(
                        closed || made_here,
                        "{harness} put an open string in a record: {text}"
                    );
                    assert!(
                        !CANARIES.iter().any(|canary| text.contains(canary)),
                        "{harness} kept a canary in a record"
                    );
                    words.push(text);
                }
                if let Value::Array(labels) = &record["features"]["structural"] {
                    structural = labels
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect();
                }
            }
            assert!(
                words.iter().any(|text| text == "local-intent-v1")
                    && words.iter().any(|text| text == "local-diff-v1"),
                "{harness} ran only one of the two extractors: {words:?}"
            );
            // The patch's structure survives: a note under docs/ is a docs change, whatever its path was.
            if harness == "codex" {
                assert!(
                    structural.contains(&"docs_changed".to_owned()),
                    "the docs note was not read as docs: {structural:?}"
                );
            }
            let journal = std::fs::read(on.store.state.join("recorder.sqlite3")).unwrap();
            for canary in CANARIES {
                for row in rows_text.iter() {
                    assert!(!row.contains(canary), "{harness}/{canary} sits in {row}");
                }
                assert!(
                    journal
                        .windows(canary.len())
                        .all(|window| window != canary.as_bytes()),
                    "{harness}/{canary} sits in the journal file"
                );
            }
        }
    }

    /// The work a hook does, timed in this process: the same call the binary makes, without its own start-up.
    #[test]
    #[cfg_attr(
        windows,
        ignore = "hosted Windows runners take 150 ms and more; measure on a real machine"
    )]
    fn a_hook_answers_within_its_bound() {
        let session = Session::new();
        let mut took: Vec<u128> = Vec::new();
        let mut at = START;
        for harness in ["codex", "cursor"] {
            for name in fixtures(harness) {
                let payload = fixture(harness, &name, &session.folder);
                at += MINUTE;
                let started = Instant::now();
                crate::atomically(&session.store, || {
                    hook(&session.store, harness, &payload, live(0), at)
                })
                .unwrap();
                took.push(started.elapsed().as_micros());
            }
        }
        took.sort_unstable();
        // The 95th percentile of every documented payload, in microseconds against the 50 ms the hook must fit in.
        let p95 = took[took.len() * 19 / 20];
        assert!(
            p95 < 50_000,
            "{p95} us of 50000 over {} calls: {took:?}",
            took.len()
        );
    }

    /// The desktop just saw input, and `typing` and `present` say what the seconds before it held.
    fn after(typing: u32, present: u32) -> Option<Reading> {
        Some(Reading {
            idle_ms: 200,
            proves_input: true,
            lately: Some(crate::composing::Lately {
                typing,
                present,
                held: false,
                engaged: 0,
            }),
        })
    }

    fn bodies(session: &Session, event_type: &str) -> Vec<Value> {
        let mut statement = session
            .store
            .db
            .prepare("SELECT body FROM events WHERE event_type = ?1 ORDER BY seq")
            .unwrap();
        statement
            .query_map([event_type], |r| r.get::<_, String>(0))
            .unwrap()
            .map(|body| serde_json::from_str(&body.unwrap()).unwrap())
            .collect()
    }

    #[test]
    fn a_prompt_carries_how_long_it_was_typed_and_only_when_that_is_known() {
        let session = Session::new();
        let send = |at, words: usize, idle| {
            let prompt = json!({ "prompt": format!("{at} {}", vec!["word"; words - 1].join(" ")) });
            session.claude_idle(at, "UserPromptSubmit", prompt, idle);
        };
        let mut active = after(40, 300).unwrap();
        active.lately.as_mut().unwrap().engaged = 30;
        send(0, 20, Some(active));
        send(MINUTE, 2, after(40, 300));
        send(2 * MINUTE, 20, after(0, 1));
        send(3 * MINUTE, 20, None);
        let prompts = bodies(&session, "human.prompt.submit");
        let said = |i: usize| {
            let payload = &prompts[i]["payload"];
            (payload["typed_ms"].as_i64(), payload["present_ms"].as_i64())
        };
        assert_eq!(said(0), (Some(40_000), Some(300_000)));
        assert_eq!(prompts[0]["coverage"], json!(["engaged_30s"]));
        assert!(prompts[1]["coverage"].as_array().is_none_or(Vec::is_empty));
        assert_eq!(
            said(1),
            (Some(10_000), Some(300_000)),
            "two words take no longer"
        );
        assert_eq!(said(2), (Some(0), Some(1_000)), "nobody was seen typing");
        assert_eq!(said(3), (None, None));
        assert!(
            prompts
                .iter()
                .all(|p| p["payload"]["composition_ms"].is_null()),
            "a policy that never asked for it must not count it"
        );
    }

    #[test]
    fn opt_in_diagnostics_partition_missing_signals_without_recording_contents() {
        let s = Session::new();
        let mut payload = json!({"hook_event_name":"UserPromptSubmit","session_id":"separate","prompt":"private words"});
        let attempt = |p: &Value| hook(&s.store, "claude", p, None, START).unwrap();
        attempt(&payload);
        crate::recovery::consent(&s.store, true).unwrap();
        attempt(&payload);
        payload["cwd"] = json!(s.folder.join("home/private-folder"));
        attempt(&payload);
        s.claude(10, "UserPromptSubmit", json!({"tandem_automated":true}));
        s.claude(20, "UserPromptSubmit", json!({"prompt":"private words"}));
        let mut idle = after(10, 40).unwrap();
        idle.idle_ms = PROMPT_IDLE_MS + 1;
        s.claude_idle(30, "UserPromptSubmit", json!({}), Some(idle));
        crate::pause::pause(&s.store, START + 35, None).unwrap();
        attempt(&payload);
        let rows = || {
            s.store
                .db
                .prepare("SELECT outcome,n FROM recovery_hooks ORDER BY outcome")
                .unwrap()
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
        };
        assert_eq!(
            rows(),
            [
                "automated",
                "idle",
                "input unavailable",
                "missing folder",
                "unmatched folder"
            ]
            .map(|name| (name.to_owned(), 1))
        );
        crate::recovery::consent(&s.store, false).unwrap();
        assert!(rows().is_empty());
    }

    #[test]
    fn local_prompt_diagnostics_distinguish_missing_from_zero_and_respect_pause() {
        let s = Session::new();
        let stats = || crate::report::prompt_coverage(&s.store, START + 10 * MINUTE).unwrap();
        let send =
            |n, prompt: Value, idle| s.claude_idle(n * MINUTE, "UserPromptSubmit", prompt, idle);
        send(0, json!({}), after(30, 60));
        send(1, json!({}), after(5, 60));
        send(2, json!({"prompt":"  "}), after(30, 60));
        send(3, json!({"prompt":"private words"}), after(0, 30));
        send(4, json!({}), None);
        let rows = bodies(&s, "human.prompt.submit");
        assert_eq!(rows[0]["payload"]["typed_ms"], 5000);
        assert_eq!(rows[1]["payload"]["typed_ms"], 5000);
        assert!(rows.iter().all(|r| !r.to_string().contains("private words")
            && !r.to_string().contains("prompt_limit")
            && !r.to_string().contains("missing_capped")));
        assert_eq!(
            stats(),
            [
                "claude: 4/5 timed, 1 zero input, 2 missing length (1 capped), 1 empty, 0 length capped"
            ]
        );
        crate::pause::pause(&s.store, START + 5 * MINUTE, None).unwrap();
        send(6, json!({}), after(12, 60));
        assert!(stats()[0].contains("4/5 timed"));
        crate::pause::resume(
            &s.store,
            START + 7 * MINUTE,
            Some(crate::pause::Choice::Add),
        )
        .unwrap();
        assert!(stats()[0].contains("3 missing length (2 capped)"));
        assert!(
            crate::report::prompt_coverage(&s.store, START + 8 * crate::store::DAY_MS)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn typing_two_prompts_in_a_row_is_shared_out_between_them() {
        let session = Session::new();
        let words = json!({ "prompt": vec!["word"; 40].join(" ") });
        session.claude_idle(0, "UserPromptSubmit", words.clone(), after(30, 300));
        session.claude_idle(30 * SECOND, "UserPromptSubmit", words, after(60, 330));
        let prompts = bodies(&session, "human.prompt.submit");
        let typed: Vec<_> = prompts
            .iter()
            .map(|p| p["payload"]["typed_ms"].as_i64())
            .collect();
        assert_eq!(typed, [Some(30_000), Some(30_000)]);
    }

    #[test]
    fn typing_in_a_file_is_measured_and_never_counted_twice() {
        let session = Session::new();
        let file = json!({ "file": session.file });
        let report = |route: &str, at: i64, idle| {
            editor(&session.store, route, &file, idle, START + at).unwrap();
        };
        report("editor-activity", MINUTE, after(300, 300));
        report("editor-activity", MINUTE + 5 * SECOND, after(305, 305));
        report("editor-activity", 3 * MINUTE, after(0, 1));
        report("presence", 3 * MINUTE + SECOND, after(0, 1));
        report("presence", 4 * MINUTE, after(0, 1));
        let click = json!({ "file": session.file, "mouse": true });
        let at = START + 6 * MINUTE;
        editor(&session.store, "editor-activity", &click, after(60, 60), at).unwrap();
        let spans: Vec<_> = bodies(&session, "human.activity.span")
            .iter()
            .map(|b| {
                let from = b["occurred_at_ms"].as_i64().unwrap() - START;
                (
                    from,
                    b["duration_ms"].as_i64().unwrap(),
                    b["payload"]["typed_ms"].as_i64(),
                    b["payload"]["activity"].clone(),
                )
            })
            .collect();
        assert_eq!(
            spans,
            [
                (MINUTE - SECOND, SECOND, Some(20_000), json!("navigate")),
                (MINUTE + 4 * SECOND, SECOND, Some(5_000), json!("navigate")),
                (3 * MINUTE - SECOND, SECOND, None, json!("navigate")),
                (4 * MINUTE - 200 - SECOND, SECOND, None, json!("other")),
                (6 * MINUTE - SECOND, SECOND, None, json!("navigate")),
            ]
        );
    }

    #[test]
    fn one_package_passing_does_not_settle_another() {
        let session = Session::new();
        let root = session.folder.join("home/app");
        for package in ["front", "worker"] {
            std::fs::create_dir_all(root.join(package).join("src")).unwrap();
            std::fs::write(root.join(package).join("package.json"), "{}").unwrap();
        }
        let run = |at: i64, command: &str, folder: &str, exit| {
            let found = checks::observed(command, Some(exit)).unwrap();
            let folder = root.join(folder);
            shell(
                &session.store,
                found,
                folder.to_str().unwrap(),
                None,
                START + at * MINUTE,
            )
            .unwrap();
        };
        run(0, "npm test", "front", 1);
        run(1, "npm test", "worker", 0);
        run(2, "cd worker && npm test", "", 0);
        run(3, "cd front/src && npm test", "", 1);
        run(4, "npm test", "", 0);
        run(5, "npm test", "docs", 0);
        let said: Vec<_> = bodies(&session, "test.result")
            .iter()
            .map(|b| {
                (
                    b["payload"]["target"].clone(),
                    b["payload"]["broad"].clone(),
                )
            })
            .collect();
        let (front, worker, whole) = (&said[0], &said[1], &said[4]);
        assert_eq!((&front.1, &worker.1), (&json!(false), &json!(false)));
        assert_ne!(front.0, worker.0);
        assert_eq!(worker, &said[2]);
        assert_eq!(front, &said[3]);
        assert_eq!(whole.1, json!(true));
        assert_eq!(whole, &said[5], "a folder without a package is the project");
        assert!(!format!("{said:?}").contains("front"));
    }

    #[test]
    fn a_check_in_a_shell_is_recorded_without_its_words() {
        let session = Session::new();
        let folder = Path::new(&session.file).parent().unwrap();
        let folder = folder.to_string_lossy();
        let away = Reading {
            idle_ms: 2 * MINUTE,
            proves_input: true,
            lately: None,
        };
        for (exit, idle) in [(101, None), (0, Some(away))] {
            let found = checks::observed("cargo test secret_plan", Some(exit)).unwrap();
            shell(&session.store, found, &folder, idle, START).unwrap();
        }
        let results = bodies(&session, "test.result");
        let said = |i: usize| (&results[i]["source_id"], &results[i]["payload"]["outcome"]);
        assert_eq!(said(0), (&json!("shell"), &json!("fail")));
        assert_eq!(said(1), (&json!("shell-unclear"), &json!("pass")));
        assert!(!results[0].to_string().contains("secret_plan"));
    }

    #[test]
    fn a_key_held_down_in_a_file_is_marked() {
        let session = Session::new();
        let mut down = after(0, 900);
        down.as_mut().unwrap().lately.as_mut().unwrap().held = true;
        for (at, route, mouse) in [
            (1, "editor-activity", false),
            (2, "editor-activity", true),
            (3, "viewport", false),
            (4, "presence", false),
        ] {
            let body = json!({ "file": session.file, "mouse": mouse });
            editor(&session.store, route, &body, down, START + at * MINUTE).unwrap();
        }
        let typed: Vec<_> = bodies(&session, "human.activity.span")
            .iter()
            .map(|b| b["payload"]["typed_ms"].as_i64())
            .collect();
        assert_eq!(typed, [Some(0), None, Some(0), Some(0)], "a click is one");
    }

    #[test]
    fn leaving_the_editor_is_recorded_at_once() {
        let session = Session::new();
        let left = json!({ "file": session.file, "focused": false });
        editor(&session.store, "presence", &left, after(5, 5), START).unwrap();
        let focus = bodies(&session, "focus.sample");
        assert_eq!(focus.len(), 1);
        assert_eq!(focus[0]["payload"]["focused"], json!(false));
        assert!(bodies(&session, "human.activity.span").is_empty());
    }

    #[test]
    fn a_save_with_nobody_there_is_not_yours() {
        let session = Session::new();
        let save = |at: i64, idle_ms: i64, sent_after: i64| {
            let reading = Reading {
                idle_ms,
                proves_input: false,
                lately: None,
            };
            let beat = json!({ "type": "file", "entity": session.file, "is_write": true,
                "time": (START + at) as f64 / 1000.0 });
            wakatime(
                &session.store,
                &beat,
                "vim/9",
                Some(reading),
                START + at + sent_after,
            )
            .unwrap();
            bodies(&session, "editor.heartbeat").len()
        };
        assert_eq!(save(0, 5 * SECOND, 0), 1);
        assert_eq!(save(MINUTE, 5 * MINUTE, 0), 1, "a script saved it");
        // Sent late: you were there when it happened, and left since.
        assert_eq!(save(2 * MINUTE, 5 * MINUTE, 5 * MINUTE), 2);
    }

    #[test]
    fn a_stay_belongs_to_the_project_you_last_prompted_in() {
        let session = Session::new();
        let other = session.folder.join("home/other");
        std::fs::create_dir_all(other.join(".git")).unwrap();
        let at = |ms: i64| (START + ms) / 1000;
        let here = |from, to| Report::Here {
            from: at(from),
            to: at(to),
        };
        // Nothing was prompted yet, so nothing says what this was.
        stay(&session.store, here(0, MINUTE)).unwrap();
        session.claude(2 * MINUTE, "UserPromptSubmit", json!({"prompt": "one"}));
        let elsewhere = json!({"hook_event_name": "UserPromptSubmit", "session_id": "o", "cwd": other, "prompt": "two"});
        hook(
            &session.store,
            "claude",
            &elsewhere,
            None,
            START + 4 * MINUTE,
        )
        .unwrap();
        stay(&session.store, here(3 * MINUTE, 6 * MINUTE)).unwrap();
        stay(&session.store, Report::Left(at(6 * MINUTE))).unwrap();
        let spans = bodies(&session, "human.activity.span");
        let length = |i: usize| {
            (
                spans[i]["occurred_at_ms"].as_i64().unwrap() - START,
                spans[i]["duration_ms"].as_i64(),
            )
        };
        assert_eq!(spans.len(), 2);
        assert!(spans.iter().all(|span| span["project_basis"] == "inferred"));
        assert_eq!(length(0), (3 * MINUTE, Some(MINUTE)));
        assert_eq!(length(1), (4 * MINUTE, Some(2 * MINUTE)));
        assert_eq!(bodies(&session, "focus.sample").len(), 1);
        // The screen was locked, and someone typed.
        crate::lock::set(&session.store, true, START + 7 * MINUTE).unwrap();
        stay(&session.store, here(8 * MINUTE, 9 * MINUTE)).unwrap();
        assert_eq!(bodies(&session, "human.activity.span").len(), 2);
    }
}
