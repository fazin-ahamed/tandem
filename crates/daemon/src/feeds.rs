// SPDX-License-Identifier: AGPL-3.0-only
//! Read-only host metadata. The scanner never holds the journal lock. Only a
//! fresh, terminal observation in a registered checkout can cross into it.
use crate::{
    setup::Context,
    store::{Draft, Store},
};
use anyhow::Result;
use chrono::{DateTime, NaiveDateTime};
use rusqlite::{Connection, OpenFlags, params};
use serde::Deserialize;
use serde_json::json;
use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::Duration,
};
use tandem_events::Actor;

pub const NAMES: &[&str] = &[
    "freebuff",
    "freebuff-desktop",
    "t3code",
    "warp",
    "zed-agent",
];
const WINDOW: i64 = 15 * 60 * 1000;
const LIMIT: u64 = 8 << 20;

pub fn path(ctx: &Context, name: &str) -> PathBuf {
    let folder = |key: &str, default: &str| {
        std::env::var_os(key)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| ctx.home.join(default))
    };
    match name {
        "freebuff" => folder("FREEBUFF_CONFIG_DIR",".config/manicode").join("projects"),
        "freebuff-desktop" => folder("XDG_CONFIG_HOME",".config").join("freebuff-desktop/projects"),
        "t3code" => folder("T3CODE_HOME",".t3").join("userdata/statev2.sqlite"),
        "warp" if cfg!(windows) => folder("LOCALAPPDATA","AppData/Local").join("warp/Warp/data/warp.sqlite"),
        "warp" if cfg!(target_os="macos") => ctx.home.join("Library/Group Containers/2BBY89MBSN.dev.warp/Library/Application Support/dev.warp.Warp-Stable/warp.sqlite"),
        "warp" => folder("XDG_STATE_HOME",".local/state").join("warp-terminal/warp.sqlite"),
        "zed-agent" if cfg!(windows) => folder("LOCALAPPDATA","AppData/Local").join("Zed"),
        "zed-agent" if cfg!(target_os="macos") => ctx.home.join("Library/Application Support/Zed"),
        "zed-agent" => folder("XDG_DATA_HOME",".local/share").join("zed"),
        _ => unreachable!(),
    }
}

pub fn marker(ctx: &Context, name: &str) -> PathBuf {
    ctx.data.join("connections").join(name)
}

pub fn enrolled(ctx: &Context, name: &str) -> Option<i64> {
    let file = marker(ctx, name);
    if file.is_symlink() || file.metadata().ok()?.len() > 64 {
        return None;
    }
    fs::read_to_string(file)
        .ok()?
        .strip_prefix("tandem-v1 ")?
        .parse()
        .ok()
}

struct Run {
    source: &'static str,
    folder: String,
    id: String,
    start: i64,
    end: i64,
    status: &'static str,
    // Local hooks for an underlying provider take precedence over its host.
    provider: Option<String>,
    root: Option<String>,
}

impl Run {
    fn save(&self, store: &Store, now: i64, since: i64) -> Result<()> {
        if self.start < since.max(now - WINDOW)
            || self.end > now
            || self.start > self.end
            || self.id.is_empty()
            || self.id.len() > 512
            || !Path::new(&self.folder).is_absolute()
        {
            return Ok(());
        }
        let key = store.key(
            "host-run",
            &format!("{}:{}:{}", self.source, self.id, self.start),
        );
        let kept = |key: &str| {
            store.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM receipts WHERE id=?1)",
                [key],
                |r| r.get::<_, bool>(0),
            )
        };
        if kept(&key)? {
            return Ok(());
        }
        let Some((project, checkout)) = store.checkout(&self.folder)? else {
            return Ok(());
        };
        // Two projects can hold the same thread id and start. The check above still recognizes turns kept before
        // the project was part of the key.
        let mut key = key;
        if self.source == "freebuff-desktop" {
            let name = json!([self.source, project.id, checkout, self.id, self.start]);
            key = store.key("host-run-v2", &name.to_string());
            if kept(&key)? {
                return Ok(());
            }
        }
        if let Some(root) = &self.root
            && store
                .checkout(root)?
                .is_none_or(|(p, _)| p.id != project.id)
        {
            return Ok(());
        }
        if let Some(provider) = &self.provider {
            let native = match provider.as_str() {
                "claudeAgent" | "claude-code" => "claude",
                "codexAgent" => "codex",
                other => other,
            };
            if store.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM events WHERE project=?1 AND source=?2
                AND event_type='agent.run.start' AND occurred_at_ms BETWEEN ?3 AND ?4)",
                params![project.id, native, self.start - 2000, self.end],
                |r| r.get::<_, bool>(0),
            )? {
                return Ok(());
            }
        }
        store
            .db
            .execute("INSERT INTO receipts VALUES(?1,?1,?2)", params![key, now])?;
        let run = format!("r-{}", store.hash("host-run", &key));
        let task = format!("t-{}", store.hash("host-task", &key));
        for (kind, time, payload) in [
            (
                "agent.run.start",
                self.start,
                json!({"harness":self.source}),
            ),
            ("agent.run.end", self.end, json!({"status":self.status})),
        ] {
            let mut event = Draft::new(self.source, kind, Actor::Agent, time);
            event.task = Some(&task);
            event.run = Some(&run);
            event.project = Some(&project.id);
            event.payload = payload;
            store.append(event)?;
        }
        Ok(())
    }
}

fn database(path: &Path) -> Result<Connection> {
    anyhow::ensure!(
        path.is_file() && !path.is_symlink(),
        "missing host database"
    );
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    db.busy_timeout(Duration::from_millis(30))?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON;")?;
    Ok(db)
}

fn timestamp(raw: &str) -> Option<i64> {
    if let Ok(stamp) = DateTime::parse_from_rfc3339(raw) {
        return Some(stamp.timestamp_millis());
    }
    NaiveDateTime::parse_from_str(raw, "%Y-%m-%d %H:%M:%S%.f")
        .ok()
        .map(|v| v.and_utc().timestamp_millis())
}

fn t3(path: &Path, out: &mut Vec<Run>) -> Result<()> {
    let db = database(path)?;
    // Public v2 projection schema only. No events, message nodes, titles or provider logs.
    let mut query = db.prepare(
        "SELECT r.run_id,r.provider,r.requested_at,r.completed_at,r.status,
        p.workspace_root,json_extract(t.payload_json,'$.worktreePath')
        FROM orchestration_v2_projection_runs r
        JOIN orchestration_v2_projection_threads t ON t.thread_id=r.thread_id
        JOIN projection_projects p ON p.project_id=t.project_id
        WHERE r.completed_at IS NOT NULL AND t.deleted_at IS NULL AND t.archived_at IS NULL
        AND p.deleted_at IS NULL AND p.archived_at IS NULL
        AND json_type(t.payload_json,'$.worktreePath') IN ('null','text')
        ORDER BY r.rowid DESC LIMIT 64",
    )?;
    let rows = query.query_map([], |r| {
        let root: String = r.get(5)?;
        let status: String = r.get(4)?;
        Ok(Run {
            source: "t3code",
            id: r.get(0)?,
            provider: Some(r.get(1)?),
            start: timestamp(&r.get::<_, String>(2)?).unwrap_or(-1),
            end: timestamp(&r.get::<_, String>(3)?).unwrap_or(-1),
            folder: r
                .get::<_, Option<String>>(6)?
                .unwrap_or_else(|| root.clone()),
            root: Some(root),
            status: match status.as_str() {
                "completed" | "succeeded" => "completed",
                "failed" => "failed",
                _ => "unknown",
            },
        })
    })?;
    out.extend(rows.flatten());
    Ok(())
}

fn warp(path: &Path, out: &mut Vec<Run>) -> Result<()> {
    let db = database(path)?;
    // This schema has no completion time. A terminal row records a point,
    // never an inferred duration from the next query or the polling clock.
    let mut query = db.prepare(
        "SELECT exchange_id,working_directory,start_ts,output_status FROM ai_queries
        WHERE working_directory IS NOT NULL ORDER BY id DESC LIMIT 64",
    )?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let status = match row.get::<_, String>(3)?.trim_matches('"') {
            "Completed" => "completed",
            "Failed" => "failed",
            "Cancelled" | "Canceled" => "unknown",
            _ => continue,
        };
        let Some(at) = timestamp(&row.get::<_, String>(2)?) else {
            continue;
        };
        out.push(Run {
            source: "warp",
            id: row.get(0)?,
            folder: row.get(1)?,
            start: at,
            end: at,
            status,
            provider: None,
            root: None,
        });
    }
    Ok(())
}

// Deserialize only the metadata fields. Unrecognized values (including content,
// responses, attachments, tool arguments and source files) are skipped by serde.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct State {
    session_state: Session,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Session {
    file_context: Folder,
    main_agent_state: Agent,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Folder {
    project_root: Option<String>,
    cwd: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Agent {
    last_activity_at: i64,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Bubble {
    id: String,
    variant: String,
    is_complete: Option<bool>,
    user_error: Option<serde::de::IgnoredAny>,
}

fn metadata<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    let info = path.symlink_metadata().ok()?;
    if !info.is_file() || info.len() > LIMIT {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > LIMIT as usize {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

fn freebuff(chat: &Path) -> Option<Run> {
    let msgs: Vec<Bubble> = metadata(&chat.join("chat-messages.json"))?;
    // A system notice can have its own sponsored AI reply. Only a fresh
    // user/reply pair can use the current run's last-activity timestamp.
    let [.., user, reply] = msgs.as_slice() else {
        return None;
    };
    if user.variant != "user" || reply.variant != "ai" || reply.is_complete != Some(true) {
        return None;
    }
    let (ms, suffix) = reply.id.strip_prefix("ai-")?.split_once('-')?;
    let sent = user.id.strip_prefix("user-")?;
    let start = ms.parse().ok()?;
    if ms.len() != 13 || suffix.is_empty() || sent.len() != 13 || sent.parse::<i64>().ok()? > start
    {
        return None;
    }
    let state: State = metadata(&chat.join("run-state.json"))?;
    let folder = state.session_state.file_context;
    Some(Run {
        source: "freebuff",
        folder: folder.project_root.or(folder.cwd)?,
        id: reply.id.clone(),
        start,
        end: state.session_state.main_agent_state.last_activity_at,
        status: if reply.user_error.is_some() {
            "failed"
        } else {
            "completed"
        },
        provider: None,
        root: None,
    })
}

fn dirs(path: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    (!path.is_symlink())
        .then(|| fs::read_dir(path).ok())
        .flatten()
        .into_iter()
        .flatten()
        .flatten()
        .take(4096)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
}

// A separate connection from the CLI. Only the last finished turn in a thread
// is measurable. Never read the messages, credentials or serialized agent state.
fn desktop_turns(path: &Path, since: i64, out: &mut Vec<Run>) -> Result<()> {
    let db = database(path)?;
    let mut query = db.prepare(
        "SELECT t.id, p.root_path, coalesce(t.worktree_path,t.project_path),
                t.last_prompt_at, t.last_turn_finished_at, t.last_turn_outcome
         FROM threads t JOIN projects p ON p.id=t.project_id
         WHERE t.turn_state='idle' AND t.last_prompt_at>=?1
           AND t.last_turn_finished_at>t.last_prompt_at AND t.last_turn_outcome IS NOT NULL
           AND t.sponsored IS NULL AND t.auto_run=0 AND t.coordinator=0
           AND t.execution_target IN ('local','cloud')
           AND (t.project_path=p.root_path OR t.project_path=t.worktree_path)
         ORDER BY t.last_turn_finished_at DESC LIMIT 64",
    )?;
    let rows = query.query_map([since], |r| {
        let outcome: String = r.get(5)?;
        Ok(Run {
            source: "freebuff-desktop",
            id: r.get(0)?,
            root: Some(r.get(1)?),
            folder: r.get(2)?,
            start: r.get(3)?,
            end: r.get(4)?,
            status: match outcome.as_str() {
                "completed" | "succeeded" | "success" => "completed",
                "failed" | "error" => "failed",
                _ => "unknown",
            },
            provider: None,
        })
    })?;
    out.extend(rows.flatten());
    Ok(())
}

fn modified(path: &Path) -> Option<i64> {
    let info = path.symlink_metadata().ok()?;
    if !info.is_file() {
        return None;
    }
    let at = info
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    Some(at.as_millis() as i64)
}

fn desktop_projects(path: &Path, since: i64, changed_since: i64, out: &mut Vec<Run>) {
    // A running desktop may have written only the WAL. Ignore unrelated or stale stores.
    for project in dirs(path) {
        let db = project.join("desktop-v2.db");
        let Some(at) = modified(&db) else { continue };
        if at >= changed_since
            || modified(&project.join("desktop-v2.db-wal")).is_some_and(|t| t >= changed_since)
        {
            let _ = desktop_turns(&db, since, out);
        }
    }
}

fn chats(path: &Path, since: i64, out: &mut Vec<Run>) {
    let mut changed = Vec::new();
    for chat in dirs(path).flat_map(|p| dirs(&p.join("chats"))).take(4096) {
        if let Some(at) = modified(&chat.join("chat-messages.json"))
            && at >= since
        {
            changed.push((at, chat));
        }
    }
    changed.sort_unstable_by_key(|entry| std::cmp::Reverse(entry.0));
    out.extend(changed.iter().take(8).filter_map(|(_, p)| freebuff(p)));
}

fn zed(ctx: &Context, path: &Path, out: &mut Vec<Run>) -> Result<()> {
    let log = if cfg!(target_os = "macos") {
        ctx.home.join("Library/Logs/Zed")
    } else {
        path.join("logs")
    }
    .join("Zed.log");
    let info = log.symlink_metadata()?;
    anyhow::ensure!(info.is_file(), "invalid Zed log");
    let mut file = fs::File::open(log)?;
    file.seek(SeekFrom::Start(info.len().saturating_sub(512 * 1024)))?;
    let mut data = Vec::new();
    file.take(512 * 1024).read_to_end(&mut data)?;
    let db = database(&path.join("threads/threads.db"))?;
    let mut starts = std::collections::HashMap::new();
    for line in String::from_utf8_lossy(&data).lines() {
        let Some((stamp, event)) =
            line.split_once(" TRACE [client::telemetry] Flexible(FlexibleEvent { event_type: ")
        else {
            continue;
        };
        let Some(at) = timestamp(stamp) else { continue };
        if !event.contains("\"agent\": String(\"zed\")")
            || event.contains("\"parent_session_id\": String(")
        {
            continue;
        }
        let Some((_, tail)) = event.split_once("\"session\": String(\"") else {
            continue;
        };
        let Some((id, _)) = tail.split_once("\")") else {
            continue;
        };
        if id.is_empty() || id.len() > 256 {
            continue;
        }
        if event.starts_with("\"Agent Message Sent\",") {
            starts.insert(id.to_owned(), at);
        }
        if !event.starts_with("\"Agent Turn Completed\",") {
            continue;
        }
        let Some(start) = starts.remove(id) else {
            continue;
        };
        if let Ok(folder) = db.query_row(
            "SELECT folder_paths FROM threads WHERE id=?1 AND parent_id IS NULL",
            [id],
            |r| r.get::<_, String>(0),
        ) && folder.lines().count() == 1
        {
            out.push(Run {
                source: "zed-agent",
                id: id.to_owned(),
                folder,
                start,
                end: at,
                status: "unknown",
                provider: None,
                root: None,
            });
        }
    }
    Ok(())
}

#[derive(Default)]
pub struct Scanner {
    epoch: Option<String>,
    since: i64,
    last: i64,
    runs: Vec<Run>,
}

impl Scanner {
    pub fn has_reports(&self) -> bool {
        !self.runs.is_empty()
    }
    pub fn scan(&mut self, ctx: &Context, epoch: Option<String>, now: i64) {
        self.runs.clear();
        if self.epoch != epoch {
            self.epoch = epoch;
            self.since = now;
        }
        if self.epoch.is_none() {
            return;
        }
        for &name in NAMES {
            let Some(since) = enrolled(ctx, name) else {
                continue;
            };
            let file = path(ctx, name);
            let since = since.max(self.since).max(now - WINDOW);
            let mut found = Vec::new();
            match name {
                "freebuff" => chats(&file, since.max(self.last - 10_000), &mut found),
                "freebuff-desktop" => {
                    desktop_projects(&file, since, since.max(self.last - 10_000), &mut found)
                }
                "t3code" => {
                    let _ = t3(&file, &mut found);
                }
                "warp" => {
                    let _ = warp(&file, &mut found);
                }
                "zed-agent" => {
                    let _ = zed(ctx, &file, &mut found);
                }
                _ => unreachable!(),
            }
            self.runs.extend(
                found
                    .into_iter()
                    .filter(|r| r.start >= since && r.end <= now),
            );
        }
        self.last = now;
    }
    pub fn save(&mut self, ctx: &Context, store: &Store, now: i64) -> Result<()> {
        if self.epoch.is_none() || store.paused()? || store.meta("review_epoch")? != self.epoch {
            return Ok(());
        }
        // Recheck consent once per source under the journal lock. Disconnect
        // can race the filesystem scan, as can reconnecting with a new grant.
        for group in self.runs.chunk_by(|a, b| a.source == b.source) {
            if let Some(since) = enrolled(ctx, group[0].source) {
                for run in group {
                    run.save(store, now, since.max(self.since))?;
                }
            }
        }
        self.runs.clear();
        Ok(())
    }
}

/// Aider's documented local analytics log has no working directory. Give each
/// child its own private file and bind to the launch checkout. Don't change the
/// user's remote analytics preference or read the LLM history.
pub fn aider(ctx: Context, args: &[std::ffi::OsString]) -> Result<std::process::ExitStatus> {
    use std::io::{BufRead, BufReader};
    #[derive(Deserialize)]
    struct Entry {
        event: String,
        time: i64,
    }
    let folder = std::env::current_dir()?.to_string_lossy().into_owned();
    let store = Store::open(&ctx.state, &ctx.home)?;
    anyhow::ensure!(
        store.checkout(&folder)?.is_some(),
        "Track this checkout with tandem add first."
    );
    anyhow::ensure!(
        std::env::var_os("AIDER_ANALYTICS_LOG").is_none()
            && !args
                .iter()
                .any(|v| v.to_string_lossy().starts_with("--analytics-log")),
        "Aider already has an analytics log. Tandem won't replace it."
    );
    let log = tempfile::NamedTempFile::new()?;
    let mut lines = BufReader::new(log.reopen()?);
    let mut epoch = store.meta("review_epoch")?;
    let mut child = std::process::Command::new("aider")
        .args(args)
        .env("AIDER_ANALYTICS_LOG", log.path())
        .spawn()?;
    let mut start = None;
    let mut line = String::new();
    loop {
        let status = child.try_wait()?;
        let current = store.meta("review_epoch").ok().flatten();
        if epoch != current || store.paused().unwrap_or(true) {
            epoch = current;
            start = None;
            // Don't replay records buffered on the other side of a pause.
            line.clear();
            let _ = lines.seek(SeekFrom::End(0));
        }
        while let Ok(n) = lines.by_ref().take(65536).read_line(&mut line) {
            if n == 0 {
                break;
            }
            if line.len() >= 65536 {
                line.clear();
                start = None;
                continue;
            }
            if !line.ends_with('\n') {
                break;
            }
            let entry = serde_json::from_str::<Entry>(&line);
            line.clear();
            let Ok(entry) = entry else { continue };
            let Some(at) = entry.time.checked_mul(1000) else {
                continue;
            };
            match entry.event.as_str() {
                "message_send_starting" if !store.paused().unwrap_or(true) => start = Some(at),
                "message_send" | "message_send_exception" => {
                    let Some(start) = start.take() else { continue };
                    let run = Run {
                        source: "aider",
                        folder: folder.clone(),
                        id: uuid::Uuid::new_v4().to_string(),
                        start,
                        end: at,
                        status: if entry.event == "message_send" {
                            "completed"
                        } else {
                            "failed"
                        },
                        provider: None,
                        root: None,
                    };
                    let _ = crate::atomically(&store, || {
                        if !store.paused()?
                            && epoch.is_some()
                            && epoch == store.meta("review_epoch")?
                        {
                            run.save(&store, crate::now_ms(), 0)?;
                        }
                        Ok(())
                    });
                }
                _ => {}
            }
        }
        if let Some(status) = status {
            return Ok(status);
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::atomically;
    #[test]
    fn closed_native_runs_are_private_scoped_and_idempotent() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let home = dir.path();
        let project = home.join("canary");
        fs::create_dir_all(project.join(".git"))?;
        let store = Store::open(&home.join("state"), home)?;
        store.add_project(&project.canonicalize()?)?;
        let now = crate::now_ms();
        let begin = now - 8000;
        let iso = |at| DateTime::from_timestamp_millis(at).unwrap().to_rfc3339();
        let db_path = home.join("source.db");
        let db = Connection::open(&db_path)?;
        db.execute_batch("CREATE TABLE orchestration_v2_projection_runs (run_id,thread_id,provider,status,requested_at,completed_at);
            CREATE TABLE orchestration_v2_projection_threads (thread_id,project_id,payload_json,deleted_at,archived_at);
            CREATE TABLE projection_projects (project_id,workspace_root,deleted_at,archived_at);
            CREATE TABLE ai_queries(id,exchange_id,working_directory,start_ts,output_status);
            INSERT INTO orchestration_v2_projection_threads VALUES('canary',1,'{\"worktreePath\":null}',NULL,NULL);")?;
        db.execute(
            "INSERT INTO projection_projects VALUES(1,?1,NULL,NULL)",
            [project.to_str()],
        )?;
        db.execute("INSERT INTO orchestration_v2_projection_runs VALUES('canary','canary','codex','completed',?1,?2)",params![iso(begin),iso(now)])?;
        db.execute(
            "INSERT INTO ai_queries VALUES(1,'canary',?1,?2,'\"Completed\"')",
            params![project.to_str(), iso(begin)],
        )?;
        let mut reports = Vec::new();
        t3(&db_path, &mut reports)?;
        warp(&db_path, &mut reports)?;
        assert_eq!(reports[1].start, reports[1].end);
        let chat = home.join("projects/proj/chats/session");
        fs::create_dir_all(&chat)?;
        let bubbles = chat.join("chat-messages.json");
        fs::write(&bubbles, "[")?;
        assert!(freebuff(&chat).is_none());
        let mut data = json!([{"id":format!("user-{}",begin-100),"variant":"user","content":"canary"},
            {"id":format!("ai-{begin}-abcdef"),"variant":"ai","content":"canary","isComplete":false}]);
        fs::write(&bubbles, data.to_string())?;
        fs::write(
            chat.join("run-state.json"),
            json!({"sessionState":{"fileContext":{"projectRoot":project},
            "mainAgentState":{"lastActivityAt":now,"messageHistory":[{"text":"canary"}]}}})
            .to_string(),
        )?;
        assert!(freebuff(&chat).is_none());
        data[1]["isComplete"] = json!(true);
        data[0]["variant"] = json!("system");
        fs::write(&bubbles, data.to_string())?;
        assert!(freebuff(&chat).is_none());
        data[0]["variant"] = json!("user");
        fs::write(&bubbles, data.to_string())?;
        chats(&home.join("projects"), begin, &mut reports);
        let ctx = Context::new(home.into(), home.join("data"), home.join("state"));
        let logs = if cfg!(target_os = "macos") {
            home.join("Library/Logs/Zed")
        } else {
            home.join("logs")
        };
        fs::create_dir_all(&logs)?;
        fs::create_dir_all(home.join("threads"))?;
        let zdb = Connection::open(home.join("threads/threads.db"))?;
        zdb.execute_batch("CREATE TABLE threads(id,parent_id,folder_paths);")?;
        zdb.execute(
            "INSERT INTO threads VALUES('canary',NULL,?1)",
            [project.to_str()],
        )?;
        let log = |at, kind| {
            format!(
                "{} TRACE [client::telemetry] Flexible(FlexibleEvent {{ event_type: \"{kind}\", event_properties: {{\"agent\": String(\"zed\"), \"session\": String(\"canary\"), \"parent_session_id\": Null}} }})\n",
                iso(at)
            )
        };
        fs::write(
            logs.join("Zed.log"),
            log(begin, "Agent Message Sent") + &log(now, "Agent Turn Completed"),
        )?;
        zed(&ctx, home, &mut reports)?;
        assert_eq!(reports.len(), 4);
        let count = || {
            store
                .db
                .query_row("SELECT count(*) FROM events", [], |r| r.get::<_, i64>(0))
        };
        for run in &reports {
            run.save(&store, now, begin + 1)?;
        }
        assert_eq!(count()?, 0);
        let mut scanner = Scanner {
            epoch: store.meta("review_epoch")?,
            since: begin,
            last: now,
            runs: reports,
        };
        fs::create_dir_all(ctx.data.join("connections"))?;
        for name in NAMES {
            fs::write(marker(&ctx, name), format!("tandem-v1 {begin}"))?;
        }
        store.set_meta("paused", Some("1"))?;
        store.set_meta("paused", None)?;
        scanner.save(&ctx, &store, now)?;
        assert_eq!(count()?, 0);
        scanner.epoch = store.meta("review_epoch")?;
        fs::remove_file(marker(&ctx, "warp"))?;
        let runs = std::mem::take(&mut scanner.runs);
        for run in &runs {
            if let Some(from) = enrolled(&ctx, run.source) {
                for _ in 0..2 {
                    atomically(&store, || run.save(&store, now, from))?;
                }
            }
        }
        assert_eq!(count()?, 6);
        let leaked:bool=store.db.query_row("SELECT EXISTS(SELECT 1 FROM events WHERE body LIKE '%canary%' OR json_extract(body,'$.actor')!='agent')",[],|r|r.get(0))?;
        assert!(!leaked);
        // Two projects can hold the same thread, begun at the same moment.
        let other = home.join("other");
        fs::create_dir_all(other.join(".git"))?;
        store.add_project(&other.canonicalize()?)?;
        for folder in [&project, &other, &other] {
            Run {
                source: "freebuff-desktop",
                folder: folder.to_str().unwrap().to_owned(),
                id: "same".to_owned(),
                start: begin,
                end: now,
                status: "completed",
                provider: None,
                root: None,
            }
            .save(&store, now, begin)?;
        }
        assert_eq!(count()?, 10);
        Ok(())
    }
}
