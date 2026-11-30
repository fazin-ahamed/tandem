// SPDX-License-Identifier: AGPL-3.0-only
//! The local journal: a private SQLite database holding normalized events until, and for 30 days after, upload.
//! Folder paths live only in the `projects` table here and are never sent.

use crate::projects;
use anyhow::{Context, Result};
use hmac::{Hmac, Mac};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::Value;
use sha2::Sha256;
use std::path::{Path, PathBuf};
use tandem_events::{Actor, ActorBasis, Envelope, Event, Label, Opaque, ProjectBasis, Slug};
use uuid::Uuid;

pub const DAY_MS: i64 = 86_400_000;
/// The server accepts events this old, so older ones are dropped.
pub const RETENTION_MS: i64 = 30 * DAY_MS;
/// About 100 MB of events (PRD §14.3).
const MAX_EVENTS: i64 = 200_000;
const MAX_PROJECTS: i64 = 200;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS projects (id TEXT PRIMARY KEY, root TEXT NOT NULL UNIQUE, name TEXT NOT NULL, server_id TEXT);
CREATE TABLE IF NOT EXISTS ignored (root TEXT PRIMARY KEY);
CREATE TABLE IF NOT EXISTS sessions (task TEXT PRIMARY KEY, run TEXT NOT NULL, project TEXT NOT NULL,
    waiting INTEGER NOT NULL DEFAULT 0, seen_ms INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS prompts (task TEXT NOT NULL, digest TEXT NOT NULL, times INTEGER NOT NULL,
    seen_ms INTEGER NOT NULL, PRIMARY KEY (task, digest));
CREATE TABLE IF NOT EXISTS touched (resource TEXT PRIMARY KEY, task TEXT NOT NULL, changed_ms INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS events (seq INTEGER PRIMARY KEY AUTOINCREMENT, occurred_at_ms INTEGER NOT NULL,
    source TEXT NOT NULL, event_type TEXT NOT NULL, project TEXT, body TEXT NOT NULL,
    sent INTEGER NOT NULL DEFAULT 0, rejected TEXT);
CREATE INDEX IF NOT EXISTS events_unsent ON events (seq) WHERE sent = 0;
";

#[derive(Clone, Debug)]
pub struct Project {
    pub id: String,
    pub root: PathBuf,
    pub name: String,
}

/// An event before it is numbered and stored.
pub struct Draft<'a> {
    pub source: &'a str,
    pub event_type: &'static str,
    pub actor: Actor,
    pub basis: ActorBasis,
    pub project: Option<&'a str>,
    pub task: Option<&'a str>,
    pub run: Option<&'a str>,
    pub at: i64,
    pub duration: Option<u64>,
    pub payload: Value,
}

impl<'a> Draft<'a> {
    pub fn new(source: &'a str, event_type: &'static str, actor: Actor, at: i64) -> Self {
        let basis = match actor {
            Actor::Human => ActorBasis::ObservedInteraction,
            Actor::Agent => ActorBasis::NativeAgentEvent,
            Actor::Unknown => ActorBasis::Unknown,
        };
        Draft {
            source,
            event_type,
            actor,
            basis,
            project: None,
            task: None,
            run: None,
            at,
            duration: None,
            payload: Value::Object(Default::default()),
        }
    }
}

pub struct Store {
    pub db: Connection,
    pub state: PathBuf,
    /// The user's home folder. Nothing above or equal to it becomes a project.
    pub home: PathBuf,
    /// A random secret that never leaves this computer. It keys every hash and the local API.
    pub secret: String,
    boot: Uuid,
}

fn private_folder(path: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)
}

/// Creates a file only this user can read, unless it exists.
fn private_file(path: &Path) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path).map(drop)
}

impl Store {
    pub fn open(state: &Path, home: &Path) -> Result<Self> {
        private_folder(state).context("could not create the state folder")?;
        let file = state.join("recorder.sqlite3");
        private_file(&file).context("could not create the journal")?;
        let mut db = Connection::open(&file)?;
        // Several short-lived hook processes write at once.
        db.busy_timeout(std::time::Duration::from_millis(1_500))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "secure_delete", true)?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version == 0 {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute_batch(SCHEMA)?;
            tx.execute(
                "INSERT OR IGNORE INTO meta VALUES ('secret', ?1), ('boot', ?2)",
                params![Uuid::new_v4().to_string(), Uuid::new_v4().to_string()],
            )?;
            tx.pragma_update(None, "user_version", 1)?;
            tx.commit()?;
        }
        let read = |key: &str| {
            db.query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| {
                r.get::<_, String>(0)
            })
        };
        let secret = read("secret")?;
        // A boot epoch (PRD §14.3). Linux names each boot; elsewhere one per installation.
        let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
            .ok()
            .and_then(|s| Uuid::parse_str(s.trim()).ok())
            .map_or_else(|| read("boot"), |id| Ok(id.to_string()))?;
        let boot = Uuid::parse_str(&boot)?;
        let home = home.canonicalize().unwrap_or_else(|_| home.to_owned());
        Ok(Store {
            db,
            state: state.to_owned(),
            home,
            secret,
            boot,
        })
    }

    pub fn meta(&self, key: &str) -> rusqlite::Result<Option<String>> {
        self.db
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()
    }

    pub fn set_meta(&self, key: &str, value: Option<&str>) -> rusqlite::Result<()> {
        match value {
            Some(value) => self.db.execute(
                "INSERT INTO meta VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = ?2",
                params![key, value],
            )?,
            None => self.db.execute("DELETE FROM meta WHERE key = ?1", [key])?,
        };
        Ok(())
    }

    /// A 256-bit key derived from this computer's secret, as hex.
    pub fn key(&self, domain: &str, text: &str) -> String {
        let mut mac = Hmac::<Sha256>::new_from_slice(self.secret.as_bytes())
            .expect("HMAC accepts any key length");
        mac.update(domain.as_bytes());
        mac.update(&[0]);
        mac.update(text.as_bytes());
        mac.finalize()
            .into_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// A short keyed hash, so equal things can be matched without their contents leaving this computer.
    pub fn hash(&self, domain: &str, text: &str) -> String {
        let mut hex = self.key(domain, text);
        hex.truncate(32);
        hex
    }

    pub fn projects(&self) -> rusqlite::Result<Vec<Project>> {
        let mut statement = self
            .db
            .prepare("SELECT id, root, name FROM projects ORDER BY length(root) DESC")?;
        let rows = statement.query_map([], |r| {
            Ok(Project {
                id: r.get(0)?,
                root: PathBuf::from(r.get::<_, String>(1)?),
                name: r.get(2)?,
            })
        })?;
        rows.collect()
    }

    /// The project a path belongs to and the path inside it, adding a git project the first time a tool reports
    /// from it. A file in a worktree resolves to the same inner path as in its main checkout.
    pub fn locate(&self, raw: &str) -> rusqlite::Result<Option<(Project, PathBuf)>> {
        let Some(path) = projects::resolve(raw) else {
            return Ok(None);
        };
        let checkout = projects::git_root(&path, &self.home);
        let main = checkout.as_deref().and_then(projects::worktree_main);
        // The same file as it would sit in the main checkout.
        let mirrored = match (&checkout, &main) {
            (Some(checkout), Some(main)) => path.strip_prefix(checkout).ok().map(|p| main.join(p)),
            _ => None,
        };
        let known = self.projects()?;
        for candidate in [Some(&path), mirrored.as_ref()].into_iter().flatten() {
            if let Some(found) = known.iter().find(|p| candidate.starts_with(&p.root)) {
                let inside = candidate.strip_prefix(&found.root).expect("just matched");
                return Ok(
                    (!projects::excluded(inside)).then(|| (found.clone(), inside.to_owned()))
                );
            }
        }
        let Some(checkout) = checkout else {
            return Ok(None);
        };
        let root = main.unwrap_or_else(|| checkout.clone());
        let Ok(inside) = path.strip_prefix(&checkout) else {
            return Ok(None);
        };
        if self.meta("auto_projects")?.as_deref() == Some("off")
            || known.len() as i64 >= MAX_PROJECTS
            || projects::excluded(inside)
            || !projects::discoverable(&root, &self.home)
            || self.is_ignored(&root)?
        {
            return Ok(None);
        }
        let found = self.add_project(&root)?;
        Ok(Some((found, inside.to_owned())))
    }

    pub fn is_ignored(&self, root: &Path) -> rusqlite::Result<bool> {
        self.db.query_row(
            "SELECT EXISTS (SELECT 1 FROM ignored WHERE root = ?1)",
            [root.to_string_lossy()],
            |r| r.get(0),
        )
    }

    pub fn add_project(&self, root: &Path) -> rusqlite::Result<Project> {
        let name: String = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
            .chars()
            .filter(|c| !c.is_control())
            .take(80)
            .collect();
        let name = match name.trim() {
            "" => "project",
            trimmed => trimmed,
        };
        let text = root.to_string_lossy();
        // Another hook may add the same folder at the same moment.
        self.db.execute(
            "INSERT OR IGNORE INTO projects (id, root, name) VALUES (?1, ?2, ?3)",
            params![Uuid::new_v4().to_string(), text, name],
        )?;
        self.db.query_row(
            "SELECT id, name FROM projects WHERE root = ?1",
            [text],
            |r| {
                Ok(Project {
                    id: r.get(0)?,
                    root: root.to_owned(),
                    name: r.get(1)?,
                })
            },
        )
    }

    /// Forgets a folder and what was recorded there, and never adds it again. Returns the project's name.
    pub fn ignore(&mut self, root: &Path) -> rusqlite::Result<Option<String>> {
        let text = root.to_string_lossy().into_owned();
        let tx = self.db.transaction()?;
        tx.execute("INSERT OR IGNORE INTO ignored VALUES (?1)", [&text])?;
        let found: Option<(String, String)> = tx
            .query_row(
                "SELECT id, name FROM projects WHERE root = ?1",
                [&text],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((id, _)) = &found {
            for sql in [
                "DELETE FROM events WHERE project = ?1",
                "DELETE FROM sessions WHERE project = ?1",
                "DELETE FROM projects WHERE id = ?1",
            ] {
                tx.execute(sql, [id])?;
            }
        }
        tx.commit()?;
        Ok(found.map(|(_, name)| name))
    }

    pub fn paused(&self) -> rusqlite::Result<bool> {
        Ok(self.meta("paused")?.is_some())
    }

    /// Checks an event against the shared schema and appends it. The device and server project IDs are filled in
    /// at upload.
    pub fn append(&self, draft: Draft) -> Result<()> {
        let envelope = Envelope {
            schema_version: tandem_events::SCHEMA_VERSION,
            event_id: Uuid::new_v4(),
            device_id: Uuid::nil(),
            boot_id: self.boot,
            source_id: Slug::new(draft.source).context("invalid source name")?,
            source_version: Label::new(env!("CARGO_PKG_VERSION")).context("invalid version")?,
            sequence: 0,
            event_type: draft.event_type.to_owned(),
            actor: draft.actor,
            actor_basis: draft.basis,
            // Stands in for the server's project ID, so the schema check sees that there is one.
            project_id: draft.project.map(|_| Uuid::nil()),
            project_basis: if draft.project.is_some() {
                ProjectBasis::LocalRoot
            } else {
                ProjectBasis::Unknown
            },
            session_id: None,
            root_task_id: draft.task.and_then(Opaque::new),
            run_id: draft.run.and_then(Opaque::new),
            parent_run_id: None,
            occurred_at_ms: draft.at,
            monotonic_ms: None,
            duration_ms: draft.duration,
            coverage: Vec::new(),
            payload: draft.payload,
        };
        let event = Event::check(envelope)?;
        self.db.execute(
            "INSERT INTO events (occurred_at_ms, source, event_type, project, body) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                draft.at,
                draft.source,
                draft.event_type,
                draft.project,
                serde_json::to_string(&event.envelope)?
            ],
        )?;
        Ok(())
    }

    /// A stored envelope, numbered, with this device and the given project filled in.
    pub fn envelope(body: &str, seq: i64, device: Uuid, project: Option<Uuid>) -> Result<Envelope> {
        let mut envelope: Envelope = serde_json::from_str(body)?;
        envelope.sequence = seq.max(0) as u64;
        envelope.device_id = device;
        envelope.project_id = project;
        Ok(envelope)
    }

    /// Drops what is too old to send or to count, and the oldest events if the journal grows too large.
    pub fn prune(&self, now: i64) -> rusqlite::Result<()> {
        self.db.execute(
            "DELETE FROM events WHERE occurred_at_ms < ?1",
            [now - RETENTION_MS],
        )?;
        self.db.execute(
            "DELETE FROM events WHERE seq <= (SELECT max(seq) FROM events) - ?1",
            [MAX_EVENTS],
        )?;
        self.db
            .execute("DELETE FROM sessions WHERE seen_ms < ?1", [now - DAY_MS])?;
        self.db
            .execute("DELETE FROM prompts WHERE seen_ms < ?1", [now - DAY_MS])?;
        self.db.execute(
            "DELETE FROM touched WHERE changed_ms < ?1",
            [now - 2 * DAY_MS],
        )?;
        Ok(())
    }
}
