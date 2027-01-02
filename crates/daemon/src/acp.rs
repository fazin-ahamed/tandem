// SPDX-License-Identifier: AGPL-3.0-only
//! Opt-in stdio relay for an ACP host or MCP server without a native Tandem integration.
//! Forward original bytes. Observe only protocol boundaries on a bounded queue.
use crate::{
    atomically, now_ms, setup,
    store::{Draft, Store},
};
use anyhow::Result;
use serde::Deserialize;
use std::{
    collections::HashMap,
    ffi::OsString,
    io::{self, Read, Write},
    path::Path,
    process::{Command, ExitStatus, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{SyncSender, sync_channel},
    },
    thread,
};
use tandem_events::Actor;
use uuid::Uuid;

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Fields {
    capabilities: Option<Capabilities>,
    protocol_version: serde_json::Value,
    is_error: Option<bool>,
    result_type: Option<String>,
    #[serde(rename = "_meta")]
    meta: Option<McpMeta>,
    session_id: Option<String>,
    cwd: Option<String>,
    additional_directories: Vec<String>,
    stop_reason: Option<String>,
    update: Option<Update>,
}

#[derive(Deserialize)]
struct McpMeta {
    // Anything else in `_meta` is ignored.
    #[serde(default, rename = "io.modelcontextprotocol/protocolVersion")]
    version: Option<String>,
    #[serde(default, rename = "io.modelcontextprotocol/clientInfo")]
    info: Option<McpPresence>,
    #[serde(default, rename = "io.modelcontextprotocol/clientCapabilities")]
    caps: Option<McpPresence>,
}
#[derive(Deserialize)]
struct McpPresence {}

#[derive(Deserialize)]
struct Capabilities {
    sampling: Option<serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
struct Update {
    #[serde(rename = "sessionUpdate")]
    kind: String,
    state: Option<String>,
    #[serde(rename = "stopReason")]
    reason: Option<String>,
}

#[derive(Deserialize)]
struct Message {
    id: Option<serde_json::Value>,
    method: Option<String>,
    #[serde(default)]
    params: Fields,
    result: Option<Fields>,
    error: Option<serde::de::IgnoredAny>,
    jsonrpc: String,
}

impl Message {
    // Keep streamed text and permission traffic off the database queue.
    // Request ids are independent in the two directions of JSON-RPC.
    fn relevant(&self, client: bool, mcp: bool) -> bool {
        if mcp {
            return self.id.is_some()
                && matches!(
                    (client, self.method.as_deref()),
                    (_, None)
                        | (true, Some("initialize" | "tools/call"))
                        | (false, Some("sampling/createMessage"))
                );
        }
        match (client, self.method.as_deref()) {
            (
                true,
                Some(
                    "initialize" | "session/new" | "session/load" | "session/resume"
                    | "session/prompt",
                ),
            ) => self.id.is_some(),
            (false, None) => self.id.is_some(),
            (false, Some("session/update")) => self
                .params
                .update
                .as_ref()
                .is_some_and(|u| u.kind == "state_update"),
            _ => false,
        }
    }
}

enum Request {
    Init,
    Bind(String, Option<String>),
    Prompt(String),
}

struct Session {
    folder: String,
    project: String,
    checkout: String,
    task: String,
    start: Option<i64>,
    source: &'static str,
    epoch: Option<String>,
}

impl Session {
    fn finish(&mut self, store: &Store, at: i64, reason: &str) -> Result<()> {
        let Some(start) = self.start.take() else {
            return Ok(());
        };
        if at <= start {
            return Ok(());
        }
        let source = self.source;
        let status = match reason {
            "end_turn" => "completed",
            "cancelled" => "interrupted",
            "error" => "failed",
            _ => "unknown",
        };
        let run = Uuid::new_v4().to_string();
        atomically(store, || {
            let Some((project, checkout)) = store.checkout(&self.folder)? else {
                return Ok(());
            };
            if project.id != self.project
                || checkout != self.checkout
                || store.paused()?
                || store.meta("review_epoch")? != self.epoch
            {
                return Ok(());
            }
            for (kind, time, body) in [
                (
                    "agent.run.start",
                    start,
                    serde_json::json!({"harness":source}),
                ),
                ("agent.run.end", at, serde_json::json!({"status":status})),
            ] {
                let mut draft = Draft::new(source, kind, Actor::Agent, time);
                draft.project = Some(&self.project);
                draft.run = Some(&run);
                draft.task = Some(&self.task);
                draft.payload = body;
                store.append(draft)?;
            }
            Ok(())
        })
    }
}

#[derive(Default)]
struct Observer {
    version: u8,
    pending: HashMap<String, Request>,
    sessions: HashMap<String, Session>,
}

impl Observer {
    fn handle(&mut self, store: &Store, client: bool, msg: Message, at: i64) -> Result<()> {
        if msg.jsonrpc != "2.0" {
            return Ok(());
        }
        let p = msg.params;
        let id = msg
            .id
            .filter(|id| id.as_str().is_some_and(|s| s.len() <= 512) || id.is_number())
            .map(|id| id.to_string());
        let method = msg.method.as_deref();
        if client {
            let Some(id) = id else { return Ok(()) };
            if self.pending.len() >= 256 || self.pending.contains_key(&id) {
                anyhow::bail!("ambiguous request");
            }
            let request = match method {
                Some("initialize") => {
                    *self = Self::default();
                    Request::Init
                }
                Some("session/new" | "session/load" | "session/resume") if self.version != 0 => {
                    // Reloading the view of a session keeps the turn that is still running in it.
                    if self.version == 1
                        && matches!(method, Some("session/load" | "session/resume"))
                        && p.additional_directories.is_empty()
                        && let (Some(sid), Some(folder)) = (&p.session_id, &p.cwd)
                        && folder.len() <= 4096
                        && Path::new(folder).is_absolute()
                        && self
                            .pending
                            .values()
                            .any(|req| matches!(req, Request::Prompt(k) if k == sid))
                        && let Some(old) = self.sessions.get(sid)
                        && old.start.is_some()
                        && !store.paused()?
                        && store.meta("review_epoch")? == old.epoch
                        && store.checkout(folder)?.is_some_and(|(proj, chk)| {
                            proj.id == old.project && chk == old.checkout
                        })
                    {
                        return Ok(());
                    }
                    if let Some(sid) = &p.session_id {
                        self.sessions.remove(sid);
                    }
                    let Some(folder) = p
                        .cwd
                        .filter(|s| s.len() <= 4096 && Path::new(s).is_absolute())
                    else {
                        return Ok(());
                    };
                    if !p.additional_directories.is_empty() || self.sessions.len() >= 128 {
                        return Ok(());
                    }
                    Request::Bind(folder, p.session_id)
                }
                Some("session/prompt") if self.version == 1 => {
                    let Some(sid) = p.session_id else {
                        return Ok(());
                    };
                    let Some(session) = self.sessions.get_mut(&sid) else {
                        return Ok(());
                    };
                    if session.start.is_some() {
                        self.sessions.remove(&sid);
                        return Ok(());
                    }
                    session.start = Some(at);
                    Request::Prompt(sid)
                }
                _ => return Ok(()),
            };
            self.pending.insert(id, request);
        } else if method.is_none() {
            let Some(request) = id.and_then(|id| self.pending.remove(&id)) else {
                return Ok(());
            };
            let result = msg.result.unwrap_or_default();
            match request {
                Request::Init if msg.error.is_none() => {
                    if let Some(v @ (1 | 2)) = result.protocol_version.as_u64() {
                        self.version = v as u8
                    }
                }
                Request::Bind(folder, expected) if msg.error.is_none() => {
                    if result.session_id.is_some()
                        && expected.is_some()
                        && result.session_id != expected
                    {
                        return Ok(());
                    }
                    let Some(sid) = result
                        .session_id
                        .or(expected)
                        .filter(|s| !s.is_empty() && s.len() <= 512)
                    else {
                        return Ok(());
                    };
                    if self.sessions.remove(&sid).is_some() {
                        return Ok(());
                    }
                    if let Some((project, checkout)) = store.checkout(&folder)? {
                        self.sessions.insert(
                            sid,
                            Session {
                                folder,
                                checkout,
                                project: project.id,
                                task: Uuid::new_v4().to_string(),
                                start: None,
                                source: if self.version == 1 {
                                    "acp-v1"
                                } else {
                                    "acp-v2"
                                },
                                epoch: store.meta("review_epoch")?,
                            },
                        );
                    }
                }
                Request::Prompt(sid) => {
                    if let Some(session) = self.sessions.get_mut(&sid) {
                        if msg.error.is_some() {
                            session.finish(store, at, "error")?;
                        } else if let Some(reason) = result.stop_reason.filter(|reason| {
                            matches!(
                                reason.as_str(),
                                "end_turn"
                                    | "max_tokens"
                                    | "max_turn_requests"
                                    | "refusal"
                                    | "cancelled"
                            )
                        }) {
                            session.finish(store, at, &reason)?;
                        } else {
                            session.start = None;
                        }
                    }
                }
                _ => {}
            }
        } else if self.version == 2
            && method == Some("session/update")
            && let Some(update) = p.update.filter(|u| u.kind == "state_update")
            && let Some(s) = p.session_id.and_then(|sid| self.sessions.get_mut(&sid))
        {
            match update.state.as_deref() {
                Some("running") => {
                    s.start.get_or_insert(at);
                }
                Some("idle" | "requires_action") => {
                    s.finish(store, at, update.reason.as_deref().unwrap_or(""))?
                }
                _ => s.start = None,
            }
        }
        Ok(())
    }
}

type Notice = Option<(bool, Message, i64)>;
fn relay(
    mut input: impl Read,
    mut output: impl Write,
    tx: SyncSender<Notice>,
    client: bool,
    mcp: bool,
    listening: &AtomicBool,
) -> io::Result<()> {
    let mut line = Vec::new();
    let mut block = [0; 16384];
    loop {
        let n = input.read(&mut block)?;
        if n == 0 {
            return Ok(());
        }
        if listening.load(Ordering::Relaxed) {
            for chunk in block[..n].split_inclusive(|&c| c == b'\n') {
                if line.len() + chunk.len() > 4 * 1024 * 1024 {
                    listening.store(false, Ordering::Relaxed);
                    break;
                }
                line.extend_from_slice(chunk);
                if line.last() == Some(&b'\n') {
                    if let Ok(msg) = serde_json::from_slice::<Message>(&line)
                        && msg.relevant(client, mcp)
                        && tx.try_send(Some((client, msg, now_ms()))).is_err()
                    {
                        listening.store(false, Ordering::Relaxed);
                        break;
                    }
                    line.clear();
                }
            }
        }
        output.write_all(&block[..n])?;
        output.flush()?;
    }
}

/// The version without a handshake that has been checked against real peers.
const MCP_MODERN: &str = "2026-07-28";

// MCP has no general chat-turn event. Measure only completed tool and
// sampling exchanges. Peers may use the same ID at the same time.
#[derive(Default)]
struct Mcp {
    handshake: Option<String>,
    initialized: bool,
    sampling: bool,
    pending: HashMap<(bool, String), (Session, bool)>,
}

impl Mcp {
    fn handle(
        &mut self,
        store: &Store,
        folder: &str,
        client: bool,
        msg: Message,
        at: i64,
    ) -> Result<()> {
        if msg.jsonrpc != "2.0" {
            return Ok(());
        }
        let Some(id) = msg
            .id
            .filter(|id| id.is_number() || id.as_str().is_some_and(|s| s.len() <= 512))
            .map(|v| v.to_string())
        else {
            return Ok(());
        };
        // Newer peers skip the handshake and name their version on every request. Older ones also
        // send `_meta`, for progress, so only a version there says which kind this is.
        let meta = msg.params.meta.as_ref();
        let named = meta.is_some_and(|m| m.version.is_some());
        let modern = client
            && meta.is_some_and(|m| {
                m.version.as_deref() == Some(MCP_MODERN) && m.info.is_some() && m.caps.is_some()
            });
        match (client, msg.method.as_deref()) {
            (true, Some("initialize")) => {
                *self = Self::default();
                self.handshake = Some(id);
                self.sampling = msg
                    .params
                    .capabilities
                    .is_some_and(|c| c.sampling.is_some());
            }
            (false, None) if self.handshake.as_ref() == Some(&id) => {
                self.handshake = None;
                self.initialized = msg.error.is_none()
                    && msg.result.is_some_and(|r| r.protocol_version.is_string());
            }
            (true, Some("tools/call")) | (false, Some("sampling/createMessage"))
                if modern || (!named && self.initialized && (client || self.sampling)) =>
            {
                let key = (client, id);
                anyhow::ensure!(
                    self.pending.len() < 256 && !self.pending.contains_key(&key),
                    "ambiguous MCP request"
                );
                let Some((project, checkout)) = store.checkout(folder)? else {
                    return Ok(());
                };
                self.pending.insert(
                    key,
                    (
                        Session {
                            source: "mcp",
                            project: project.id,
                            checkout,
                            folder: folder.to_owned(),
                            task: Uuid::new_v4().to_string(),
                            start: Some(at),
                            epoch: store.meta("review_epoch")?,
                        },
                        modern,
                    ),
                );
            }
            (_, None) => {
                if let Some((mut session, modern)) = self.pending.remove(&(!client, id)) {
                    // It may also answer that it needs input or has queued the work. Neither is done.
                    let complete = |r: &Fields| r.result_type.as_deref() == Some("complete");
                    if modern && !(msg.error.is_none() && msg.result.as_ref().is_some_and(complete))
                    {
                        return Ok(());
                    }
                    if msg.error.is_some()
                        || msg
                            .result
                            .as_ref()
                            .is_some_and(|r| r.is_error == Some(true))
                    {
                        session.finish(store, at, "error")?;
                    } else if msg.result.is_some() {
                        session.finish(store, at, "end_turn")?;
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

pub fn run(
    ctx: setup::Context,
    command: &[OsString],
    project: Option<String>,
) -> Result<ExitStatus> {
    let mut child = Command::new(&command[0])
        .args(&command[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let label = Path::new(&command[0])
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    let (tx, rx) = sync_channel::<Notice>(64);
    let listening = Arc::new(AtomicBool::new(true));
    let observing = listening.clone();
    let is_mcp = project.is_some();
    let observer = thread::spawn(move || -> Result<()> {
        if project.is_none()
            && setup::TOOLS
                .iter()
                .any(|t| t.name == label && t.installed(&ctx))
        {
            return Ok(());
        }
        let store = Store::open(&ctx.state, &ctx.home)?;
        let scope = || {
            Ok::<_, anyhow::Error>((
                store.meta("review_epoch")?,
                store.meta("device")?,
                store.meta("server")?,
            ))
        };
        let initial = scope()?;
        let mut observer = Observer::default();
        let mut mcp = Mcp::default();
        while let Ok(Some((client, msg, at))) = rx.recv() {
            if !observing.load(Ordering::Relaxed) || scope()? != initial || store.paused()? {
                break;
            }
            if let Some(folder) = &project {
                mcp.handle(&store, folder, client, msg, at)?;
            } else {
                observer.handle(&store, client, msg, at)?;
            }
        }
        Ok(())
    });
    let stdin = child.stdin.take().unwrap();
    let upstream = tx.clone();
    let sending = listening.clone();
    thread::spawn(move || {
        let _ = relay(io::stdin().lock(), stdin, upstream, true, is_mcp, &sending);
    });
    if relay(
        child.stdout.take().unwrap(),
        io::stdout().lock(),
        tx.clone(),
        false,
        is_mcp,
        &listening,
    )
    .is_err()
    {
        let _ = child.kill();
    }
    let status = child.wait()?;
    let _ = tx.send(None);
    let _ = observer.join();
    Ok(status)
}
