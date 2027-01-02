// SPDX-License-Identifier: AGPL-3.0-only
//! The local journal: a private SQLite database holding normalized events until, and for 30 days after, upload.
//! Folder paths live only in the `projects` table here and are never sent.

use crate::projects;
use crate::secrets::Keeping;
use anyhow::{Context, Result};
use hmac::{Hmac, Mac};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};
use sha2::Sha256;
use std::path::{Path, PathBuf};
use tandem_events::{Actor, ActorBasis, Envelope, Event, Label, Opaque, ProjectBasis, Slug};
use uuid::Uuid;

pub const DAY_MS: i64 = 86_400_000;
/// The server accepts events this old, so older ones are dropped.
pub const RETENTION_MS: i64 = 30 * DAY_MS;
/// The queue's size limit (PRD §14.3, 100 MB), measured in the bytes of stored events.
const MAX_BYTES: i64 = 100 * 1024 * 1024;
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
CREATE TABLE IF NOT EXISTS run_usage (task TEXT PRIMARY KEY, from_byte INTEGER NOT NULL, input_tokens INTEGER,
    output_tokens INTEGER);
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
    pub coverage: Vec<Slug>,
    /// Local diagnostic only. Never part of the uploaded envelope.
    pub checkout: Option<String>,
    pub prompt_limit: Option<&'static str>,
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
            coverage: Vec::new(),
            checkout: None,
            prompt_limit: None,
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
    /// Where the device key is kept. See `secrets`.
    pub keep: Keeping,
    /// The device key already read from the system store, with the device it belongs to.
    pub key: std::cell::RefCell<Option<(String, String)>>,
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
pub fn private_file(path: &Path) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path).map(drop)
}

/// Brings the schema up to version 14. Each step runs once, under a lock, however many hooks open the journal.
fn migrate(db: &mut Connection) -> Result<()> {
    // Hooks open the journal on every call, so a current schema is read without taking the write lock.
    let current: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if current >= 14 {
        return Ok(());
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let version: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version < 1 {
        tx.execute_batch(SCHEMA)?;
        tx.execute(
            "INSERT OR IGNORE INTO meta VALUES ('secret', ?1), ('boot', ?2)",
            params![Uuid::new_v4().to_string(), Uuid::new_v4().to_string()],
        )?;
    }
    if version < 2 {
        // Repository links (PRD §14.3 and the project link rules): what this computer reads, what the server holds,
        // a link the owner refused, and when the link was last read.
        tx.execute_batch(
            "ALTER TABLE projects ADD COLUMN repo TEXT;
             ALTER TABLE projects ADD COLUMN repo_on_server TEXT;
             ALTER TABLE projects ADD COLUMN repo_refused TEXT;
             ALTER TABLE projects ADD COLUMN repo_checked_ms INTEGER;",
        )?;
        tx.pragma_update(None, "user_version", 2)?;
    }
    if version < 3 {
        // The permission prompt a run is waiting on: when it appeared, and which tool call it was for.
        tx.execute_batch(
            "ALTER TABLE sessions ADD COLUMN asked_ms INTEGER;
             ALTER TABLE sessions ADD COLUMN asked_op TEXT;",
        )?;
        tx.pragma_update(None, "user_version", 3)?;
    }
    if version < 4 {
        // The keyed digest of each touched file as the agent left it, so a later change names its parent and a check
        // names the changes it could have evaluated.
        tx.execute_batch("ALTER TABLE touched ADD COLUMN revision TEXT;")?;
        tx.pragma_update(None, "user_version", 4)?;
    }
    if version < 5 {
        // One row per file and task, not per file: two agents changing the same file keep a revision each, so the
        // one that changed it first can still name its own change in a check.
        tx.execute_batch(
            "CREATE TABLE touched_by_task (resource TEXT NOT NULL, task TEXT NOT NULL, changed_ms INTEGER NOT NULL,
                 revision TEXT, PRIMARY KEY (resource, task));
             INSERT INTO touched_by_task SELECT resource, task, changed_ms, revision FROM touched;
             DROP TABLE touched;
             ALTER TABLE touched_by_task RENAME TO touched;
             CREATE INDEX touched_by_task_idx ON touched (task, changed_ms);",
        )?;
        tx.pragma_update(None, "user_version", 5)?;
    }
    if version < 6 {
        // When the server last turned an event away only because it could not read it yet, so the event is held and
        // tried again later instead of being counted as sent.
        tx.execute_batch("ALTER TABLE events ADD COLUMN held_ms INTEGER;")?;
        tx.pragma_update(None, "user_version", 6)?;
    }
    if version < 7 {
        // Work seen while recording was paused. It stays on this computer and is never sent unless the person adds it
        // when they resume. Otherwise it is deleted.
        tx.execute_batch(
            "CREATE TABLE paused_work (seq INTEGER PRIMARY KEY AUTOINCREMENT, occurred_at_ms INTEGER NOT NULL,
                 source TEXT NOT NULL, event_type TEXT NOT NULL, project TEXT, body TEXT NOT NULL);",
        )?;
        tx.pragma_update(None, "user_version", 7)?;
    }
    if version < 8 {
        // Leave existing rows unknown. A five-second observation alone
        // cannot tell us whether the adapter supplied a prompt length.
        tx.execute_batch(
            "ALTER TABLE events ADD COLUMN prompt_limit TEXT;
             ALTER TABLE paused_work ADD COLUMN prompt_limit TEXT;
             CREATE INDEX events_composition ON events(occurred_at_ms)
                 WHERE event_type = 'human.prompt.submit' OR event_type = 'human.activity.span';",
        )?;
        tx.pragma_update(None, "user_version", 8)?;
    }
    if version < 9 {
        // Local checkout identity is never serialized into an event. Rotate the
        // review epoch in the same SQLite transaction as each consent or mapping
        // change, including pause/resume between consecutive editor probes.
        tx.execute_batch(
            "ALTER TABLE events ADD COLUMN checkout TEXT;
             ALTER TABLE paused_work ADD COLUMN checkout TEXT;
             CREATE INDEX events_handoff ON events(project, checkout, seq) WHERE event_type='artifact.change';
             INSERT INTO meta VALUES ('review_epoch','0');",
        )?;
        for (table, op, condition) in [
            ("meta", "INSERT", "NEW.key='paused'"),
            ("meta", "UPDATE", "NEW.key='paused'"),
            ("meta", "DELETE", "OLD.key='paused'"),
            ("projects", "INSERT", "1"),
            ("projects", "DELETE", "1"),
            (
                "projects",
                "UPDATE",
                "OLD.server_id IS NOT NEW.server_id OR OLD.root<>NEW.root OR OLD.id<>NEW.id",
            ),
        ] {
            tx.execute_batch(&format!(
                "CREATE TRIGGER review_{table}_{op} AFTER {op} ON {table} WHEN {condition}
                 BEGIN UPDATE meta SET value=hex(randomblob(16)) WHERE key='review_epoch'; END;"
            ))?;
        }
        tx.pragma_update(None, "user_version", 9)?;
    }
    if version < 10 {
        // Deliberately separate from events and paused_work. No upload or project foreign key.
        tx.execute_batch(
            "CREATE TABLE recovery (id TEXT PRIMARY KEY, start_ms INTEGER NOT NULL,
              end_ms INTEGER NOT NULL, kind TEXT NOT NULL, active_ms INTEGER NOT NULL);
             CREATE INDEX recovery_end ON recovery(end_ms);
             CREATE TABLE recovery_hooks (day INTEGER NOT NULL, outcome TEXT NOT NULL,
              n INTEGER NOT NULL, PRIMARY KEY(day, outcome));",
        )?;
        tx.pragma_update(None, "user_version", 10)?;
    }
    if version < 11 {
        // Do not infer why an old project disappeared, or relink by name.
        // Keep unknown rows outside both the uploader and the resume path.
        tx.execute_batch(
            "CREATE TABLE quarantine (origin TEXT NOT NULL, seq INTEGER NOT NULL,
               occurred_at_ms INTEGER NOT NULL, project TEXT NOT NULL, body TEXT NOT NULL,
               PRIMARY KEY(origin,seq));
             CREATE TABLE physical_touches (checkout TEXT NOT NULL, resource TEXT NOT NULL, task TEXT NOT NULL,
               changed_ms INTEGER NOT NULL, revision TEXT, PRIMARY KEY(checkout,resource,task));
             CREATE INDEX checked_task ON physical_touches(checkout, task, changed_ms);
             CREATE TABLE checked_inputs (attempt TEXT PRIMARY KEY, change_seq INTEGER NOT NULL, config TEXT NOT NULL,
               revision TEXT NOT NULL, passed INTEGER NOT NULL, at_ms INTEGER NOT NULL);
             CREATE INDEX checked_by_change ON checked_inputs(change_seq,at_ms);
             CREATE TRIGGER forget_checked AFTER DELETE ON events BEGIN DELETE FROM checked_inputs WHERE change_seq=OLD.seq; END;
             CREATE TABLE receipts (id TEXT PRIMARY KEY, fingerprint TEXT NOT NULL, at_ms INTEGER NOT NULL);
             CREATE TABLE pane_scope (id TEXT PRIMARY KEY REFERENCES recovery(id) ON DELETE CASCADE,
               project TEXT NOT NULL, checkout TEXT NOT NULL, task TEXT NOT NULL, epoch TEXT NOT NULL, subject TEXT NOT NULL,submitted_ms INTEGER);
             CREATE TABLE input_scope (id TEXT PRIMARY KEY, epoch TEXT NOT NULL);
             CREATE TRIGGER drop_input AFTER DELETE ON recovery BEGIN DELETE FROM input_scope WHERE id=OLD.id; END;
             CREATE TRIGGER drop_pane AFTER DELETE ON recovery BEGIN DELETE FROM pane_scope WHERE id=OLD.id; END;
             CREATE TRIGGER drop_scope BEFORE DELETE ON projects BEGIN
               DELETE FROM recovery WHERE id IN (SELECT id FROM pane_scope WHERE project=OLD.id);
             END;"
        )?;
        for table in ["events", "paused_work"] {
            tx.execute_batch(&format!(
                "INSERT INTO quarantine SELECT '{table}',seq,occurred_at_ms,project,body FROM {table}
                   WHERE project IS NOT NULL AND NOT EXISTS (SELECT 1 FROM projects WHERE id={table}.project);
                 DELETE FROM {table} WHERE seq IN (SELECT seq FROM quarantine WHERE origin='{table}');
                 CREATE TRIGGER live_{table} BEFORE INSERT ON {table}
                   WHEN NEW.project IS NOT NULL AND NOT EXISTS (SELECT 1 FROM projects WHERE id=NEW.project)
                   BEGIN SELECT RAISE(ABORT,'project no longer tracked'); END;"
            ))?;
        }
        tx.pragma_update(None, "user_version", 11)?;
    }
    if version < 12 {
        // Count UTF-8 body bytes once at migration. Triggers cover old writers,
        // rollback, ignore, and moving held rows into the regular journal.
        tx.execute_batch(
            "CREATE TABLE journal_bytes(queue TEXT PRIMARY KEY, n INTEGER NOT NULL);
            CREATE INDEX held_age ON paused_work(occurred_at_ms);",
        )?;
        for table in ["events", "paused_work"] {
            tx.execute_batch(&format!("INSERT INTO journal_bytes SELECT '{table}', coalesce(sum(length(CAST(body AS BLOB))),0) FROM {table};
            CREATE TRIGGER count_{table}_insert AFTER INSERT ON {table} BEGIN
              UPDATE journal_bytes SET n=n+length(CAST(NEW.body AS BLOB)) WHERE queue='{table}'; END;
            CREATE TRIGGER count_{table}_delete AFTER DELETE ON {table} BEGIN
              UPDATE journal_bytes SET n=n-length(CAST(OLD.body AS BLOB)) WHERE queue='{table}'; END;
            CREATE TRIGGER count_{table}_update AFTER UPDATE OF body ON {table} BEGIN
              UPDATE journal_bytes SET n=n+length(CAST(NEW.body AS BLOB))-length(CAST(OLD.body AS BLOB)) WHERE queue='{table}'; END;"))?;
        }
        tx.pragma_update(None, "user_version", 12)?;
    }
    if version < 13 {
        // An explicit self-report is never an event, checked input, or upload.
        tx.execute_batch(
            "CREATE TABLE manual_checks (attempt TEXT PRIMARY KEY, change_seq INTEGER NOT NULL,
              condition TEXT NOT NULL, outcome TEXT NOT NULL CHECK(outcome IN ('pass','fail','inconclusive')),
              at_ms INTEGER NOT NULL);
             CREATE INDEX manual_by_change ON manual_checks(change_seq,at_ms);
             CREATE TRIGGER forget_manual AFTER DELETE ON events BEGIN
              DELETE FROM manual_checks WHERE change_seq=OLD.seq; END;
             CREATE TRIGGER interrupt_manual AFTER INSERT ON meta WHEN NEW.key='locked_since' BEGIN
              UPDATE meta SET value=hex(randomblob(16)) WHERE key='review_epoch'; END;"
        )?;
        tx.pragma_update(None, "user_version", 13)?;
    }
    if version < 14 {
        // Keep the three-column receipts table intact for native producers and
        // old binaries. A v13 receipt has *unknown* disposition, never success.
        tx.execute_batch(
            "CREATE TABLE adapter_outcomes (id TEXT PRIMARY KEY, token TEXT UNIQUE NOT NULL,
               source TEXT NOT NULL, turn TEXT, disposition TEXT NOT NULL, held_seq INTEGER);
             CREATE INDEX outcome_held ON adapter_outcomes(held_seq) WHERE held_seq IS NOT NULL;
             CREATE TRIGGER retire_hold AFTER DELETE ON paused_work BEGIN
               UPDATE adapter_outcomes SET disposition='hold ended',held_seq=NULL WHERE held_seq=OLD.seq; END;
             CREATE INDEX outcome_turn ON adapter_outcomes(turn) WHERE disposition IN ('pending','shadow');
             CREATE TRIGGER forget_outcome AFTER DELETE ON receipts BEGIN
               DELETE FROM adapter_outcomes WHERE id=OLD.id; END;
             CREATE INDEX receipt_age ON receipts(at_ms);
             INSERT INTO meta VALUES ('adapter_count','0');
             CREATE TRIGGER count_outcome AFTER INSERT ON adapter_outcomes BEGIN
               UPDATE meta SET value=value+1 WHERE key='adapter_count'; END;
             CREATE TRIGGER uncount_outcome AFTER DELETE ON adapter_outcomes BEGIN
               UPDATE meta SET value=value-1 WHERE key='adapter_count'; END;
             CREATE TABLE machine_turns (turn TEXT PRIMARY KEY, source TEXT NOT NULL,
               project TEXT NOT NULL, scope TEXT NOT NULL, received_ms INTEGER NOT NULL,
               anchor_ms INTEGER, start_ms INTEGER, stop_ms INTEGER, disposition TEXT NOT NULL, diagnostic_epoch TEXT,
               CHECK(disposition<>'shadow' OR
                 (start_ms IS NOT NULL AND stop_ms IS NOT NULL AND stop_ms>=start_ms)));
             CREATE VIEW adapter_status AS
               SELECT a.source, r.at_ms, CASE
                 WHEN m.disposition='conflict' THEN 'conflict'
                 WHEN a.disposition NOT IN ('pending','shadow') THEN a.disposition
                 WHEN m.disposition='pending' AND m.stop_ms<unixepoch('subsec')*1000-15000 THEN 'expired'
                 ELSE coalesce(m.disposition,'revoked') END AS disposition
               FROM adapter_outcomes a JOIN receipts r ON a.id=r.id LEFT JOIN machine_turns m ON m.turn=a.turn;
             CREATE INDEX turn_age ON machine_turns(received_ms);
             CREATE INDEX turn_project ON machine_turns(project);
             CREATE INDEX turn_pending ON machine_turns(scope) WHERE disposition='pending';
             CREATE TRIGGER remap_machine AFTER UPDATE ON projects
               WHEN OLD.server_id IS NOT NEW.server_id OR OLD.root<>NEW.root OR OLD.id<>NEW.id BEGIN
               UPDATE machine_turns SET disposition='revoked',stop_ms=NULL,anchor_ms=NULL
                 WHERE project=OLD.id AND disposition='pending'; END;
             CREATE TRIGGER forget_machine AFTER DELETE ON projects BEGIN
               UPDATE machine_turns SET disposition='revoked' WHERE project=OLD.id;
               DELETE FROM machine_turns WHERE project=OLD.id; END;
             CREATE TRIGGER retire_turn BEFORE DELETE ON machine_turns BEGIN
               UPDATE adapter_outcomes SET disposition=CASE
                 WHEN OLD.disposition IN ('revoked','conflict') THEN OLD.disposition ELSE 'expired' END
               WHERE turn=OLD.turn AND disposition IN ('pending','shadow'); END;",
        )?;
        // Direct review resets use Store::set_meta (an UPSERT). BEFORE INSERT
        // also fires on its conflict branch. Mapping triggers instead UPDATE
        // review_epoch for *every* discovered folder. Scope those revocations
        // to the affected project so concurrent work elsewhere can continue.
        for (op, row) in [("INSERT", "NEW"), ("UPDATE", "NEW"), ("DELETE", "OLD")] {
            tx.execute_batch(&format!(
                "CREATE TRIGGER revoke_machine_{op} BEFORE {op} ON meta
                   WHEN {row}.key IN ('paused','locked_since','device','server','recovery','t3_scope')
                     OR ('{op}'<>'UPDATE' AND {row}.key='review_epoch')
                 BEGIN UPDATE machine_turns SET disposition='revoked',stop_ms=NULL,anchor_ms=NULL
                   WHERE disposition='pending'; END;"
            ))?;
        }
        tx.pragma_update(None, "user_version", 14)?;
    }
    tx.commit()?;
    Ok(())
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
        // A queued event survives a power cut once its write returns.
        db.pragma_update(None, "synchronous", "FULL")?;
        db.pragma_update(None, "secure_delete", true)?;
        migrate(&mut db)?;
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
        // The journal's own folder is compared as the caller gave it, the same way the CLI derives it.
        let keep = crate::secrets::choose(state, home);
        let home = home.canonicalize().unwrap_or_else(|_| home.to_owned());
        Ok(Store {
            db,
            state: state.to_owned(),
            keep,
            key: Default::default(),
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
        self.locate_inner(raw, true)
    }

    /// Resolve a tracked folder without registering a new project during a read.
    pub fn checkout(&self, raw: &str) -> rusqlite::Result<Option<(Project, String)>> {
        let Some((project, _)) = self.locate_inner(raw, false)? else {
            return Ok(None);
        };
        let Some(path) = projects::resolve(raw) else {
            return Ok(None);
        };
        let root = projects::git_root(&path, &self.home).unwrap_or_else(|| project.root.clone());
        if root != project.root && projects::worktree_main(&root).as_ref() != Some(&project.root) {
            return Ok(None);
        }
        let Some(path) = root.to_str() else {
            return Ok(None);
        };
        Ok(Some((project, self.hash("checkout", path))))
    }

    /// The top of the tracked project, or of the worktree of it, that this folder is in.
    pub fn root_of(&self, raw: &str) -> rusqlite::Result<Option<PathBuf>> {
        let Some((project, inside)) = self.locate_inner(raw, false)? else {
            return Ok(None);
        };
        let path = projects::resolve(raw).unwrap_or_default();
        let depth = inside.components().count();
        Ok(path
            .ancestors()
            .nth(depth)
            .map_or(Some(project.root), |root| Some(root.to_owned())))
    }

    fn locate_inner(
        &self,
        raw: &str,
        discover: bool,
    ) -> rusqlite::Result<Option<(Project, PathBuf)>> {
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
        if !discover {
            return Ok(None);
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
    pub fn ignore(&mut self, root: &Path) -> Result<Option<String>> {
        // Serialize with the whole send/ack cycle, before acquiring SQLite.
        let _upload = crate::upload::upload_lock(&self.state.join("upload.lock"))?;
        let text = root.to_string_lossy().into_owned();
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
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
                "CREATE TEMP TABLE retired AS SELECT task FROM sessions WHERE project=?1
                   UNION SELECT json_extract(body,'$.root_task_id') FROM events WHERE project=?1
                   UNION SELECT json_extract(body,'$.root_task_id') FROM paused_work WHERE project=?1",
                "DELETE FROM paused_work WHERE project = ?1",
                "DELETE FROM events WHERE project = ?1",
                "DELETE FROM sessions WHERE project = ?1",
                "DELETE FROM projects WHERE id = ?1",
            ] {
                tx.execute(sql, [id])?;
            }
            tx.execute_batch("DELETE FROM touched WHERE task IN retired; DELETE FROM physical_touches WHERE task IN retired;
              DELETE FROM prompts WHERE task IN retired;
              DELETE FROM run_usage WHERE task IN retired;
              DROP TABLE retired;")?;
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
        self.append_as(draft, Uuid::new_v4(), Uuid::nil())
    }

    /// As `append`, with the IDs the caller picked. A feature record names the event it describes inside itself,
    /// and the shared schema requires the two to be the same event, so they are agreed before the record is built
    /// and written together here.
    pub fn append_as(&self, draft: Draft, event_id: Uuid, project_id: Uuid) -> Result<()> {
        // A person's activity can't happen on a locked screen, so it ends any lock that was never seen to end.
        if draft.actor == Actor::Human {
            crate::lock::heal(self, draft.at)?;
        }
        let envelope = Envelope {
            schema_version: tandem_events::SCHEMA_VERSION,
            event_id,
            device_id: Uuid::nil(),
            boot_id: self.boot,
            source_id: Slug::new(draft.source).context("invalid source name")?,
            source_version: Label::new(crate::release_version()).context("invalid version")?,
            sequence: 0,
            event_type: draft.event_type.to_owned(),
            actor: draft.actor,
            actor_basis: draft.basis,
            // Stands in for the server's project ID, so the schema check sees that there is one.
            project_id: draft.project.map(|_| project_id),
            project_basis: if draft.source == tandem_events::PRESENCE_SOURCE {
                ProjectBasis::Inferred
            } else if draft.project.is_some() {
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
            coverage: draft.coverage,
            payload: draft.payload,
        };
        let event = Event::check(envelope)?;
        // While paused, work is held apart until the person decides whether to add it.
        let table = if self.paused()? {
            "paused_work"
        } else {
            "events"
        };
        self.db.execute(
            &format!(
                "INSERT INTO {table} (occurred_at_ms, source, event_type, project, body, prompt_limit, checkout) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)"
            ),
            params![
                draft.at,
                draft.source,
                draft.event_type,
                draft.project,
                serde_json::to_string(&event.envelope)?,
                draft.prompt_limit,
                draft.checkout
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
        // A feature record names the project it describes, and the schema requires the two names to match. The
        // server's id is known only here, so both move together and the record stays valid as it was written.
        if envelope.event_type == "feature.record"
            && let Some(id) = project
            && let Some(fields) = envelope.payload.as_object_mut()
        {
            fields.insert("project_id".to_owned(), json!(id.to_string()));
        }
        Ok(envelope)
    }

    /// Keeps the journal within its limits. Events older than the server accepts go, and then the oldest sent events
    /// until the journal fits. Unsent events are dropped only as a last resort: each drop is counted and recorded as a
    /// gap, so the loss is never silent.
    pub fn prune(&self, now: i64) -> Result<()> {
        self.drop_old(now, MAX_BYTES)?;
        self.trim_held(now, MAX_BYTES)?;
        self.db.execute(
            "DELETE FROM physical_touches WHERE changed_ms<?1",
            [now - 2 * DAY_MS],
        )?;
        self.db.execute(
            "DELETE FROM quarantine WHERE occurred_at_ms<=?1",
            [now - RETENTION_MS],
        )?;
        self.db
            .execute("DELETE FROM receipts WHERE at_ms<=?1", [now - RETENTION_MS])?;
        self.db.execute(
            "DELETE FROM machine_turns WHERE received_ms<=?1",
            [now - DAY_MS],
        )?;
        self.db.execute(
            "DELETE FROM recovery WHERE end_ms <= ?1",
            [now - RETENTION_MS],
        )?;
        self.db.execute(
            // A daily bucket has no finer timestamps. Drop the entire
            // boundary day to avoid keeping its oldest records beyond 30 days.
            "DELETE FROM recovery_hooks WHERE day <= ?1",
            [(now - RETENTION_MS).div_euclid(DAY_MS)],
        )?;
        self.db
            .execute("DELETE FROM sessions WHERE seen_ms < ?1", [now - DAY_MS])?;
        self.db.execute(
            "DELETE FROM run_usage WHERE task NOT IN (SELECT task FROM sessions)",
            [],
        )?;
        self.db
            .execute("DELETE FROM prompts WHERE seen_ms < ?1", [now - DAY_MS])?;
        self.db.execute(
            "DELETE FROM touched WHERE changed_ms < ?1",
            [now - 2 * DAY_MS],
        )?;
        Ok(())
    }

    // A long pause must not displace the regular queue. Loss counters for
    // paused work stay local, including when that work is later discarded.
    fn trim_held(&self, now: i64, limit: i64) -> Result<()> {
        self.db.execute_batch("SAVEPOINT held_limit")?;
        let result = (|| -> rusqlite::Result<()> {
            let remove = |predicate: &str, value: i64| -> rusqlite::Result<usize> {
                self.db.execute(&format!("DELETE FROM sessions WHERE run IN (
                    SELECT json_extract(body,'$.run_id') FROM paused_work WHERE {predicate} AND event_type='agent.run.start')"),[value])?;
                self.db.execute(
                    &format!("DELETE FROM paused_work WHERE {predicate}"),
                    [value],
                )
            };
            let aged = remove("occurred_at_ms < ?1", now - RETENTION_MS)?;
            let total: i64 = self.db.query_row(
                "SELECT n FROM journal_bytes WHERE queue='paused_work'",
                [],
                |r| r.get(0),
            )?;
            let mut excess = total - limit;
            let mut sized = 0;
            if excess > 0
                && let Some(seq) = Self::cut(&self.db, "paused_work", "1", &mut excess)?
            {
                sized = remove("seq <= ?1", seq)?;
            }
            for (reason, n) in [("held.age", aged), ("held.size", sized)] {
                if n > 0 {
                    self.db.execute("INSERT INTO meta VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=CAST(value AS INTEGER)+excluded.value",params![reason,n.to_string()])?;
                }
            }
            Ok(())
        })();
        if result.is_err() {
            self.db.execute_batch("ROLLBACK TO held_limit")?;
        }
        self.db.execute_batch("RELEASE held_limit")?;
        Ok(result?)
    }

    fn drop_old(&self, now: i64, limit: i64) -> Result<()> {
        let cutoff = now - RETENTION_MS;
        self.lose_unsent(
            now,
            "age",
            "sent < 1 AND occurred_at_ms < ?1",
            [cutoff],
            |tx| {
                tx.execute("DELETE FROM events WHERE occurred_at_ms < ?1", [cutoff])?;
                Ok(())
            },
        )?;
        self.shrink(now, limit)
    }

    /// Deletes the oldest sent events, then, only if that isn't enough, the oldest unsent ones.
    fn shrink(&self, now: i64, limit: i64) -> Result<()> {
        let total: i64 = self.db.query_row(
            "SELECT n FROM journal_bytes WHERE queue='events'",
            [],
            |r| r.get(0),
        )?;
        let mut excess = total - limit;
        if excess <= 0 {
            return Ok(());
        }
        let sent_upto = Self::cut(&self.db, "events", "sent IN (1,2)", &mut excess)?;
        let unsent_upto = if excess > 0 {
            Self::cut(&self.db, "events", "sent = 0", &mut excess)?
        } else {
            None
        };
        if let Some(seq) = sent_upto {
            self.db.execute(
                "DELETE FROM events WHERE sent IN (1,2) AND seq <= ?1",
                [seq],
            )?;
        }
        if let Some(seq) = unsent_upto {
            self.lose_unsent(now, "size", "sent < 1 AND seq <= ?1", [seq], |tx| {
                tx.execute("DELETE FROM events WHERE sent = 0 AND seq <= ?1", [seq])?;
                Ok(())
            })?;
        }
        Ok(())
    }

    /// Walks the oldest rows matching `filter` until `excess` bytes are covered. Returns the last sequence number
    /// needed, or `None` when those rows can't cover it.
    fn cut(
        db: &Connection,
        table: &str,
        filter: &str,
        excess: &mut i64,
    ) -> rusqlite::Result<Option<i64>> {
        let mut statement = db.prepare(&format!(
            "SELECT seq, length(CAST(body AS BLOB)) FROM {table} WHERE {filter} ORDER BY seq"
        ))?;
        let mut rows = statement.query([])?;
        let mut upto = None;
        while let Some(row) = rows.next()? {
            let (seq, bytes): (i64, i64) = (row.get(0)?, row.get(1)?);
            *excess -= bytes;
            upto = Some(seq);
            if *excess <= 0 {
                break;
            }
        }
        Ok(upto)
    }

    /// Counts and records the unsent events that a delete is about to drop, then runs the delete. `filter` selects
    /// them, with `params` for its placeholders.
    fn lose_unsent<P: rusqlite::Params>(
        &self,
        now: i64,
        reason: &str,
        filter: &str,
        params: P,
        delete: impl FnOnce(&Connection) -> rusqlite::Result<()>,
    ) -> Result<()> {
        // A savepoint rather than a transaction, because the daemon may already be inside one.
        self.db.execute_batch("SAVEPOINT lost")?;
        let counted = (|| -> rusqlite::Result<(i64, Option<i64>, Option<i64>)> {
            let found: (i64, Option<i64>, Option<i64>) = self.db.query_row(
                &format!(
                    "SELECT count(*), min(occurred_at_ms), max(occurred_at_ms) FROM events WHERE {filter}"
                ),
                params,
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            delete(&self.db)?;
            if found.0 > 0 {
                let key = format!("dropped.{reason}");
                let before: i64 = self
                    .db
                    .query_row("SELECT value FROM meta WHERE key = ?1", [&key], |r| {
                        r.get::<_, String>(0)
                    })
                    .optional()?
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                self.db.execute(
                    "INSERT INTO meta VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = ?2",
                    params![key, (before + found.0).to_string()],
                )?;
            }
            Ok(found)
        })();
        let (count, first, last) = match counted {
            Ok(found) => {
                self.db.execute_batch("RELEASE lost")?;
                found
            }
            Err(error) => {
                self.db.execute_batch("ROLLBACK TO lost; RELEASE lost")?;
                return Err(error.into());
            }
        };
        if count == 0 {
            return Ok(());
        }
        // The gap is recorded where it happened, with its span: the time the dropped events covered.
        let mut gap = Draft::new("recorder", "source.health", Actor::Unknown, now);
        gap.payload = json!({
            "code": format!("dropped-{reason}"),
            "gap_ms": (last.unwrap_or(0) - first.unwrap_or(0)).max(0),
        });
        self.append(gap)
    }

    /// Events lost before the server got them, by reason: `(too old, over the size limit)`.
    pub fn dropped(&self) -> rusqlite::Result<(i64, i64)> {
        let read = |key: &str| -> rusqlite::Result<i64> {
            Ok(self.meta(key)?.and_then(|v| v.parse().ok()).unwrap_or(0))
        };
        Ok((read("dropped.age")?, read("dropped.size")?))
    }

    /// Records why sending failed. The last one stays, so status can show it after sending recovers.
    pub fn problem(&self, text: &str) -> rusqlite::Result<()> {
        self.set_meta("problem", Some(text))?;
        self.set_meta("problem_ms", Some(&crate::now_ms().to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000_000;

    fn journal() -> (PathBuf, Store) {
        let root = std::env::temp_dir().join(format!("tandem-store-{}", Uuid::new_v4().simple()));
        let store = Store::open(&root.join("state"), &root.join("home")).unwrap();
        (root, store)
    }

    #[test]
    fn receipt_rolls_back_with_failed_write_and_rejects_conflicts() {
        let (root, store) = journal();
        let mut data = json!({"tandem_receipt":Uuid::new_v4().to_string(),"event":"start"});
        let attempt = || crate::observe::accept(&store, "amp", &data, NOW);
        assert!(
            crate::atomically(&store, || -> Result<()> {
                assert!(attempt()?);
                anyhow::bail!("simulate failure")
            })
            .is_err()
        );
        assert!(attempt().unwrap());
        assert!(!attempt().unwrap());
        data["event"] = json!("stop");
        assert!(crate::observe::accept(&store, "amp", &data, NOW).is_err());
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn ignoring_a_paused_project_cannot_repopulate_the_queue() {
        let (root, mut store) = journal();
        let a = store.add_project(&root.join("a")).unwrap();
        let b = store.add_project(&root.join("b")).unwrap();
        crate::pause::pause(&store, NOW, None).unwrap();
        for id in std::iter::repeat_n(&a.id, 210).chain([&b.id, &b.id]) {
            store.db.execute("INSERT INTO paused_work(occurred_at_ms,source,event_type,project,body) VALUES(1,'a','test',?1,'{}')",[id]).unwrap();
        }
        assert!(store.ignore(&a.root).unwrap().is_some());
        assert!(store.ignore(&a.root).unwrap().is_none());
        crate::pause::resume(&store, NOW + 20, Some(crate::pause::Choice::Add)).unwrap();
        assert_eq!(count(&store, "project IS NOT NULL"), 2);
        assert!(store.db.execute("INSERT INTO events(occurred_at_ms,source,event_type,project,body) VALUES(1,'a','test',?1,'{}')",[a.id]).is_err());
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn tracked_worktrees_share_a_project_but_not_a_handoff() {
        let (root, store) = journal();
        let main = root.join("home/main");
        let gitdir = main.join(".git/worktrees/branch");
        let linked = root.join("home/linked");
        std::fs::create_dir_all(&gitdir).unwrap();
        std::fs::create_dir_all(&linked).unwrap();
        std::fs::write(
            linked.join(".git"),
            format!("gitdir: {}\n", gitdir.display()),
        )
        .unwrap();
        assert!(store.checkout(linked.to_str().unwrap()).unwrap().is_none());
        assert!(store.projects().unwrap().is_empty());
        let known = store.add_project(&main.canonicalize().unwrap()).unwrap();
        let (project, key) = store.checkout(linked.to_str().unwrap()).unwrap().unwrap();
        assert_eq!(project.id, known.id);
        assert_ne!(
            key,
            store.checkout(main.to_str().unwrap()).unwrap().unwrap().1
        );
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Records a pause, and marks it sent when asked.
    fn put(store: &Store, at: i64, sent: bool) {
        let mut draft = Draft::new("recorder", "presence.change", Actor::Unknown, at);
        draft.payload = json!({ "state": "pause" });
        store.append(draft).unwrap();
        if sent {
            let seq = store.db.last_insert_rowid();
            store
                .db
                .execute("UPDATE events SET sent = 1 WHERE seq = ?1", [seq])
                .unwrap();
        }
    }

    fn count(store: &Store, filter: &str) -> i64 {
        store
            .db
            .query_row(
                &format!("SELECT count(*) FROM events WHERE {filter}"),
                [],
                |r| r.get(0),
            )
            .unwrap()
    }

    #[test]
    fn upgrade_keeps_old_prompt_diagnostics_unknown_and_queue_intact() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
            CREATE TABLE projects(id TEXT PRIMARY KEY, root TEXT, server_id TEXT);
            CREATE TABLE events (seq INTEGER PRIMARY KEY, occurred_at_ms INTEGER NOT NULL,
            source TEXT, event_type TEXT, project TEXT, body TEXT, sent INTEGER);
            CREATE TABLE paused_work (seq INTEGER PRIMARY KEY, occurred_at_ms INTEGER,
            source TEXT, event_type TEXT, project TEXT, body TEXT);
            INSERT INTO events VALUES (12, 1000, 'omp', 'human.prompt.submit', NULL, '{}', 0);
            INSERT INTO paused_work VALUES (1, 2000, 'pi', 'human.prompt.submit', NULL, '{}');
            INSERT INTO events VALUES (13,1000,'pi','agent.run.end','missing','{}',0);
            INSERT INTO paused_work VALUES (2,2000,'pi','agent.run.end','missing','{}');
            PRAGMA user_version = 7;",
        )
        .unwrap();
        migrate(&mut db).unwrap();
        migrate(&mut db).unwrap();
        assert_eq!(
            db.query_row("SELECT count(*) FROM quarantine", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            2
        );
        for query in [
            "SELECT count(*) FROM events",
            "SELECT count(*) FROM paused_work",
            "SELECT count(*) FROM events WHERE seq=12 AND sent=0 AND prompt_limit IS NULL",
            "SELECT count(*) FROM paused_work WHERE seq=1 AND prompt_limit IS NULL",
        ] {
            assert_eq!(
                db.query_row(query, [], |row| row.get::<_, i64>(0)).unwrap(),
                1
            );
        }
    }

    #[test]
    fn events_too_old_to_send_go_and_unsent_ones_leave_a_counted_gap() {
        let (root, store) = journal();
        let old = NOW - RETENTION_MS - DAY_MS;
        put(&store, old, true);
        put(&store, old + 1, false);
        put(&store, NOW - DAY_MS, false);
        store.prune(NOW).unwrap();
        // One unsent event was lost to age, and the recent one and the gap record remain.
        assert_eq!(store.dropped().unwrap(), (1, 0));
        assert_eq!(
            count(&store, "sent = 0 AND event_type = 'presence.change'"),
            1
        );
        let gap: String = store
            .db
            .query_row(
                "SELECT body FROM events WHERE event_type = 'source.health'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(gap.contains("dropped-age"), "{gap}");
        let _ = std::fs::remove_dir_all(root);
    }

    /// The daemon runs retention inside its own transaction (`local::journal`). Retention must still work there.
    #[test]
    fn retention_works_inside_the_daemons_transaction() {
        let (root, store) = journal();
        put(&store, NOW - RETENTION_MS - DAY_MS, false);
        let tx = rusqlite::Transaction::new_unchecked(&store.db, TransactionBehavior::Immediate)
            .unwrap();
        store.prune(NOW).unwrap();
        tx.commit().unwrap();
        assert_eq!(store.dropped().unwrap(), (1, 0));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn held_bytes_survive_rollback_and_expire_without_upload() {
        let (root, store) = journal();
        for at in [NOW - RETENTION_MS - 1, NOW - 2, NOW - 1] {
            store.db.execute("INSERT INTO paused_work(occurred_at_ms, source,event_type,body) VALUES(?1,'pi','test','éé')",[at]).unwrap();
        }
        let size = || {
            store
                .db
                .query_row(
                    "SELECT n FROM journal_bytes WHERE queue='paused_work'",
                    [],
                    |r| r.get::<_, i64>(0),
                )
                .unwrap()
        };
        assert_eq!(size(), 12);
        let tx = store.db.unchecked_transaction().unwrap();
        store.trim_held(NOW, 4).unwrap();
        assert_eq!(size(), 4);
        tx.rollback().unwrap();
        assert_eq!(size(), 12);
        store.trim_held(NOW, 4).unwrap();
        assert_eq!(store.meta("held.age").unwrap().as_deref(), Some("1"));
        assert_eq!(store.meta("held.size").unwrap().as_deref(), Some("1"));
        assert_eq!(count(&store, "1"), 0);
        drop(store);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn under_size_pressure_sent_events_go_first_and_unsent_ones_are_counted() {
        let (root, store) = journal();
        for _ in 0..3 {
            put(&store, NOW - 5, true);
        }
        put(&store, NOW - 4, false);
        put(&store, NOW - 3, false);
        let unsent: i64 = store
            .db
            .query_row(
                "SELECT sum(length(body)) FROM events WHERE sent = 0",
                [],
                |r| r.get(0),
            )
            .unwrap();
        // Room for the waiting events only: the sent ones go, and nothing waiting is lost.
        store.shrink(NOW, unsent + 10).unwrap();
        assert_eq!(count(&store, "sent = 1"), 0);
        assert_eq!(count(&store, "event_type = 'presence.change'"), 2);
        assert_eq!(store.dropped().unwrap(), (0, 0));
        // No room even for those: they go, counted and recorded as a gap.
        store.shrink(NOW, 1).unwrap();
        assert_eq!(store.dropped().unwrap(), (0, 2));
        assert_eq!(count(&store, "event_type = 'presence.change'"), 0);
        assert_eq!(count(&store, "event_type = 'source.health'"), 1);
        let _ = std::fs::remove_dir_all(root);
    }
}
