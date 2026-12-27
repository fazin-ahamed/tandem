// SPDX-License-Identifier: AGPL-3.0-only
//! Opt-in local T3 metadata. Never read a message body, provider log or title.
//! Scope is useful for the private replay only. It grants no upload authority.
use crate::store::Store;
use anyhow::Result;
use rusqlite::{Connection, OpenFlags, params};
use tandem_engine::Span;
use uuid::Uuid;

#[derive(Debug, serde::Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Target {
    environment: Option<Uuid>,
    thread: String,
    // Random per continuous selection, never the message ID.
    subject: Uuid,
}

pub struct Binding {
    project: String,
    checkout: String,
    task: String,
    subject: String,
}

impl Target {
    pub fn bind(&self, store: &Store) -> Option<Binding> {
        if store.meta("t3_scope").ok()?? != "on" {
            return None;
        }
        let home = (!cfg!(test))
            .then(|| std::env::var_os("T3CODE_HOME"))
            .flatten()
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| store.home.join(".t3"));
        let instance = std::fs::read_to_string(home.join("userdata/environment-id")).ok()?;
        if self.environment? != Uuid::parse_str(instance.trim()).ok()? {
            return None;
        }
        let db = Connection::open_with_flags(
            home.join("userdata/statev2.sqlite"),
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .ok()?;
        db.busy_timeout(std::time::Duration::from_millis(25)).ok()?;
        self.resolve(store, &db)
    }
    fn resolve(&self, store: &Store, db: &Connection) -> Option<Binding> {
        let id = &self.thread;
        if !(uuid::Uuid::try_parse(id).is_ok()
            || (id.starts_with("thread:")
                && (24..=240).contains(&id.len())
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b":%-_".contains(&b))))
        {
            return None;
        }
        let (root, tree): (String, Option<String>) = db
            .query_row(
                "SELECT p.workspace_root,json_extract(t.payload_json,'$.worktreePath')
             FROM orchestration_v2_projection_threads t JOIN projection_projects p USING(project_id)
             WHERE t.thread_id=?1 AND t.deleted_at IS NULL AND t.archived_at IS NULL
               AND p.deleted_at IS NULL AND p.archived_at IS NULL
               AND json_type(t.payload_json,'$.worktreePath') IN ('null','text')",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok()?;
        let (base, _) = store.checkout(&root).ok()??;
        let path = tree.as_deref().unwrap_or(&root);
        let (project, checkout) = store.checkout(path).ok()??;
        if project.id != base.id || !std::path::Path::new(path).is_dir() {
            return None;
        }
        Some(Binding {
            project: project.id,
            checkout,
            task: store.key("t3-thread", &format!("{}:{id}", self.environment?)),
            subject: store.key("t3-pane", &self.subject.to_string()),
        })
    }
}
impl Binding {
    pub fn identity(&self) -> String {
        format!(
            "{}:{}:{}:{}",
            self.project, self.checkout, self.task, self.subject
        )
    }
    pub fn save(&self, store: &Store, key: &str, epoch: &str, send: Option<i64>) -> Result<()> {
        store.db.execute(
            "INSERT INTO pane_scope VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![
                key,
                self.project,
                self.checkout,
                self.task,
                epoch,
                self.subject,
                send
            ],
        )?;
        Ok(())
    }
}

#[derive(PartialEq, Eq)]
struct Scope {
    project: String,
    checkout: String,
    task: String,
    epoch: String,
    subject: String,
    kind: String,
}
struct Anchor {
    span: Span,
    scope: Option<Scope>,
    active: i64,
    submitted: bool,
}
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Replay {
    pub bound: usize,
    pub sends: i64,
    pub returns_with_input: usize,
    pub review_to_draft: usize,
    pub with_submit: usize,
}

// A contact is an observation, never another time claim. The duration solver
// already sees every occupied foreground sample, even outside a bound task.
pub fn replay(tx: &Connection, window: Span) -> Result<Replay> {
    let mut out = Replay::default();
    if !tx.table_exists(None, "pane_scope")? {
        return Ok(out);
    }
    // A late submit is an event in its own right. A draft can start before
    // this window or a link can arrive after its cutoff.
    out.sends = tx.query_row(
        "SELECT count(*) FROM pane_scope WHERE submitted_ms>=?1 AND submitted_ms<?2",
        [window.start, window.end],
        |row| row.get(0),
    )?;
    let mut q = tx.prepare(
        "SELECT r.start_ms,r.end_ms,r.active_ms,r.kind,s.project,s.checkout,s.task,s.epoch,s.subject,s.submitted_ms,f.epoch
         FROM recovery r LEFT JOIN pane_scope s ON r.id=s.id LEFT JOIN input_scope f ON r.id=f.id
         WHERE r.end_ms>?1 AND r.start_ms<?2 ORDER BY r.start_ms,r.end_ms,r.id",
    )?;
    let mut rows = q.query([window.start, window.end])?;
    let mut anchors = Vec::new();
    let mut support = Vec::new();
    while let Some(r) = rows.next()? {
        let span = Span::new(r.get(0)?, r.get(1)?);
        let active = r.get(2)?;
        let kind: String = r.get(3)?;
        let complete = span.start >= window.start && span.end <= window.end;
        if kind == "desktop-input" {
            if complete
                && active >= 2000
                && let Some(epoch) = r.get::<_, Option<String>>(10)?
            {
                support.push((span, epoch));
            }
            continue;
        }
        // Partial and unbound rows must interrupt a pair. Their active
        // duration cannot be located inside the requested part of the row.
        let scope = if complete && let Some(project) = r.get(4)? {
            out.bound += 1;
            Some(Scope {
                project,
                checkout: r.get(5)?,
                task: r.get(6)?,
                epoch: r.get(7)?,
                subject: r.get(8)?,
                kind,
            })
        } else {
            None
        };
        anchors.push(Anchor {
            span,
            scope,
            active,
            submitted: r
                .get::<_, Option<i64>>(9)?
                .is_some_and(|at| window.contains(at)),
        });
    }
    if out.bound < 2 {
        return Ok(out);
    }
    let mut q = tx.prepare(
        "SELECT occurred_at_ms FROM events WHERE occurred_at_ms>=?1 AND occurred_at_ms<?2
         AND event_type IN ('presence.change','human.prompt.submit','human.activity.span','agent.run.start','agent.run.end')
         ORDER BY occurred_at_ms",
    )?;
    let barriers = q
        .query_map([window.start, window.end], |r| r.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    out.observe_pairs(&anchors, &support, &barriers);
    Ok(out)
}

impl Replay {
    // Compare only adjacent, unambiguous interactions on one device.
    // Task identity survives a change of pane, selection identity does not.
    fn observe_pairs(&mut self, anchors: &[Anchor], support: &[(Span, String)], barriers: &[i64]) {
        let mut prior_end = i64::MIN;
        for (i, pair) in anchors.windows(2).enumerate() {
            let (a, b) = (&pair[0], &pair[1]);
            let overlaps = prior_end > a.span.start
                || a.span.end > b.span.start
                || anchors
                    .get(i + 2)
                    .is_some_and(|c| c.span.start < b.span.end);
            prior_end = prior_end.max(a.span.end);
            let (Some(left), Some(right)) = (&a.scope, &b.scope) else {
                continue;
            };
            let gap = Span::new(a.span.end, b.span.start);
            if overlaps
                || a.submitted
                || a.active < 2000
                || b.active < 2000
                || gap.len() > 180_000
                || left.epoch != right.epoch
                || left.task != right.task
                || left.project != right.project
                || left.checkout != right.checkout
            {
                continue;
            }
            let index = barriers.partition_point(|t| *t < a.span.start);
            if barriers.get(index).is_some_and(|t| *t < b.span.end) {
                continue;
            }
            if matches!(left.kind.as_str(), "desktop-reply" | "desktop-diff")
                && right.kind == "desktop-compose"
            {
                self.review_to_draft += 1;
                self.with_submit += usize::from(b.submitted);
            } else if left == right && gap.start < gap.end {
                let index = support.partition_point(|(s, _)| s.start < gap.start);
                if support[index..]
                    .iter()
                    .take_while(|(s, _)| s.start < gap.end)
                    .any(|(s, epoch)| s.end <= gap.end && *epoch == left.epoch)
                {
                    self.returns_with_input += 1;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn a(start: i64, task: &str) -> Anchor {
        Anchor {
            span: Span::new(start, start + 5000),
            scope: Some(Scope {
                project: "p".into(),
                checkout: "x".into(),
                task: task.into(),
                epoch: "A".into(),
                subject: "s".into(),
                kind: "desktop-reply".into(),
            }),
            active: 3000,
            submitted: false,
        }
    }
    #[test]
    fn returns_require_an_uninterrupted_task_and_never_create_duration() {
        let input = [(Span::new(40000, 48000), "A".into())];
        let count = |rows: &[Anchor], barriers: &[i64]| {
            let mut replay = Replay::default();
            replay.observe_pairs(rows, &input, barriers);
            replay.returns_with_input
        };
        let rows = [a(0, "t"), a(180000, "t")];
        assert_eq!(count(&rows, &[]), 1);
        assert_eq!(count(&rows, &[60000]), 0);
        assert_eq!(count(&[a(0, "t"), a(190000, "t")], &[]), 0);
        assert_eq!(count(&[a(0, "t"), a(180000, "other")], &[]), 0);
        assert_eq!(
            count(&[a(0, "t"), a(180000, "t"), a(181000, "other")], &[]),
            0
        );
        assert_eq!(
            count(&[a(0, "t"), a(60000, "other"), a(180000, "t")], &[]),
            0
        );
        let mut replay = Replay::default();
        replay.observe_pairs(&rows, &[(Span::new(40000, 48000), "B".into())], &[]);
        assert_eq!(replay, Replay::default());
    }
    #[test]
    fn only_complete_same_checkout_pairs_and_in_window_submissions_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path(), dir.path()).unwrap();
        s.db.execute_batch(
            "
            INSERT INTO recovery VALUES('review', 2000,6000,'desktop-diff',3500),
                                      ('draft', 7000,12000,'desktop-compose',4000);
            INSERT INTO pane_scope VALUES('review','p','c','t','e','diff',NULL),
                                        ('draft','p','c','t','e','editor',15000);",
        )
        .unwrap();
        let read = |a, b| replay(&s.db, Span::new(a, b)).unwrap();
        assert_eq!(read(0, 7001).review_to_draft, 0);
        assert_eq!(read(2001, 16000).review_to_draft, 0);
        let complete = read(0, 12000);
        assert_eq!(
            (
                complete.bound,
                complete.review_to_draft,
                complete.with_submit,
                complete.sends
            ),
            (2, 1, 0, 0)
        );
        assert_eq!(read(0, 15000).sends, 0);
        assert_eq!(read(15000, 16000).sends, 1);
        assert_eq!(read(0, 16000).with_submit, 1);
        for column in ["checkout", "project", "task", "epoch"] {
            s.db.execute_batch(&format!(
                "SAVEPOINT change_scope; UPDATE pane_scope SET {column}='other' WHERE id='draft'"
            ))
            .unwrap();
            assert_eq!(read(0, 16000).review_to_draft, 0);
            s.db.execute_batch("ROLLBACK TO change_scope; RELEASE change_scope")
                .unwrap();
        }
    }
    #[test]
    fn native_project_metadata_requires_a_live_tracked_checkout() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("work");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        let store = Store::open(&dir.path().join("journal"), dir.path()).unwrap();
        let target = Target {
            environment: Some(Uuid::new_v4()),
            thread: Uuid::new_v4().to_string(),
            subject: Uuid::new_v4(),
        };
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE projection_projects(project_id,workspace_root,deleted_at,archived_at);
          CREATE TABLE orchestration_v2_projection_threads(thread_id,project_id,payload_json,archived_at,deleted_at);").unwrap();
        db.execute(
            "INSERT INTO projection_projects VALUES(1,?1,NULL,NULL)",
            [root.to_str()],
        )
        .unwrap();
        db.execute("INSERT INTO orchestration_v2_projection_threads VALUES(?1,1,'{\"worktreePath\":null}',NULL,NULL)",[&target.thread]).unwrap();
        assert!(target.resolve(&store, &db).is_none());
        let project = store.add_project(&root.canonicalize().unwrap()).unwrap();
        assert_eq!(target.resolve(&store, &db).unwrap().project, project.id);
        let opaque = Target {
            environment: target.environment,
            thread: "thread:workflow:ab123456789abcde".into(),
            subject: target.subject,
        };
        db.execute(
            "UPDATE orchestration_v2_projection_threads SET thread_id=?1",
            [&opaque.thread],
        )
        .unwrap();
        assert!(target.resolve(&store, &db).is_none());
        assert_eq!(opaque.resolve(&store, &db).unwrap().project, project.id);
        db.execute(
            "UPDATE orchestration_v2_projection_threads SET archived_at=1",
            [],
        )
        .unwrap();
        assert!(opaque.resolve(&store, &db).is_none());
    }
}
