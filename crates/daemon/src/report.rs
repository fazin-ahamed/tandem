// SPDX-License-Identifier: AGPL-3.0-only
//! Figures computed on this computer, with the same engine and policy the server publishes.

use crate::store::{DAY_MS, Store};
use anyhow::{Context, Result, ensure};
use std::borrow::Cow;
use tandem_engine::{Policy, Span, Totals, compute};
use tandem_events::Event;
use uuid::Uuid;

/// Retained local prompts only. A zero is a real timing reading. Legacy
/// records can have timing but no information about the length limit.
pub fn prompt_coverage(store: &Store, now: i64) -> Result<Vec<String>> {
    let mut stmt = store.db.prepare(
        "SELECT source, count(*), count(json_extract(body,'$.payload.typed_ms')),
                count(*) FILTER (WHERE json_extract(body,'$.payload.typed_ms') = 0),
                count(*) FILTER (WHERE prompt_limit IN ('missing','missing_capped')),
                count(*) FILTER (WHERE prompt_limit = 'missing_capped'),
                count(*) FILTER (WHERE prompt_limit = 'empty'),
                count(*) FILTER (WHERE prompt_limit = 'length_capped'),
                count(*) FILTER (WHERE prompt_limit IS NULL AND json_extract(body,'$.payload.typed_ms') IS NOT NULL)
         FROM events WHERE event_type='human.prompt.submit' AND occurred_at_ms BETWEEN ?1 AND ?2
           AND json_valid(body) AND json_extract(body,'$.actor')='human'
         GROUP BY source ORDER BY source",
    )?;
    let rows = stmt.query_map([now - 7 * DAY_MS, now], |row| {
        let source: String = row.get(0)?;
        let n = |i: usize| row.get::<_, i64>(i);
        let mut line = format!("{source}: {}/{} timed, {} zero input, {} missing length ({} capped), {} empty, {} length capped",
            n(2)?,n(1)?,n(3)?,n(4)?,n(5)?,n(6)?,n(7)?);
        if n(8)? > 0 { line.push_str(&format!(", {} older timings without limit details",n(8)?)); }
        Ok(line)
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// One exact origin within a tracked physical checkout.
pub struct Target<'a> {
    pub project: &'a str,
    pub checkout: &'a str,
    pub task: &'a str,
    pub source: Option<&'a str>,
}

impl Target<'_> {
    fn resolve(&self, store: &Store, file: &std::path::Path) -> Result<(i64, String, Vec<u8>)> {
        ensure!(
            !store.paused()? && store.meta("locked_since")?.is_none(),
            "Resume and unlock before recording a check."
        );
        let path = file.canonicalize()?;
        ensure!(path.is_file(), "Expected a regular file.");
        let raw = path.to_str().context("Unsupported file name.")?;
        let (p, tree) = store.checkout(raw)?.context("Untracked file.")?;
        ensure!(
            p.id == self.project && self.checkout == tree,
            "Different checkout."
        );
        let (_, inside) = store.locate(raw)?.context("Unsupported file.")?;
        let resource = crate::observe::resource(store, &p, &inside);
        let mut stmt = store.db.prepare(
            "SELECT seq,json_extract(body,'$.payload.revision') FROM events WHERE seq IN (
               SELECT max(seq) FROM events WHERE project=?1 AND checkout=?2 AND event_type='artifact.change'
               AND json_extract(body,'$.root_task_id')=?3 AND json_extract(body,'$.payload.resource')=?4
               AND (?5 IS NULL OR source=?5) GROUP BY source LIMIT 2)")?;
        let mut rows = stmt.query(rusqlite::params![
            self.project,
            self.checkout,
            self.task,
            resource,
            self.source
        ])?;
        let row = rows
            .next()?
            .context("No recorded change for this task and file.")?;
        let (seq, latest) = (row.get(0)?, row.get::<_, Option<String>>(1)?);
        ensure!(
            rows.next()?.is_none(),
            "More than one producer used this task id. Choose --source."
        );
        let bytes =
            crate::observe::snapshot(raw).context("Unreadable file or larger than 8 MiB.")?;
        let rev = crate::observe::revision(store, &resource, &bytes);
        ensure!(
            latest.as_ref() == Some(&rev),
            "The file has changed since this task's recorded revision."
        );
        Ok((seq, rev, bytes))
    }
}

/// A sealed, single-input check. Parse exactly the buffer we fingerprint.
pub fn validate_json(
    store: &Store,
    target: &Target<'_>,
    file: &std::path::Path,
) -> Result<(String, bool)> {
    let epoch = store
        .meta("review_epoch")?
        .context("Missing consent state.")?;
    let (seq, rev, bytes) = target.resolve(store, file)?;
    let passed = serde_json::from_slice::<serde_json::Value>(&bytes).is_ok();
    crate::atomically(store, || {
        ensure!(
            store.meta("review_epoch")?.as_ref() == Some(&epoch)
                && !store.paused()?
                && store.meta("locked_since")?.is_none(),
            "Capture changed. Repeat the check."
        );
        ensure!(
            store.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM events WHERE seq=?1 AND project=?2 AND checkout=?3)",
                rusqlite::params![seq, target.project, target.checkout],
                |r| r.get::<_, bool>(0)
            )?,
            "The linked change expired."
        );
        store.db.execute(
            "INSERT INTO checked_inputs VALUES(?1,?2,?3,?4,?5,?6)",
            rusqlite::params![
                Uuid::new_v4().to_string(),
                seq,
                format!("serde-json-value-v1/{}", crate::release_version()),
                rev,
                passed,
                crate::now_ms()
            ],
        )?;
        Ok((rev, passed))
    })
}

/// No open transaction, activity event, command execution or time credit while the user tests.
/// The two observations pin a file. They cannot attest what was running in between.
pub fn manual_check(
    store: &Store,
    target: &Target<'_>,
    file: &std::path::Path,
    condition: &str,
    ask: impl FnOnce(&str) -> Result<String>,
) -> Result<String> {
    ensure!(
        matches!(
            condition,
            "launch" | "layout" | "interaction" | "accessibility" | "regression"
        ),
        "Unknown condition."
    );
    ensure!(
        target.source.is_some(),
        "Specify the producer with --source."
    );
    let epoch = store
        .meta("review_epoch")?
        .context("Missing consent state.")?;
    let (seq, rev, _) = target.resolve(store, file)?;
    let start = std::time::Instant::now();
    let at = crate::now_ms();
    let outcome = ask(&rev)?;
    ensure!(
        matches!(outcome.as_str(), "pass" | "fail" | "inconclusive"),
        "Check cancelled. Nothing recorded."
    );
    let (after, revision, _) = target.resolve(store, file)?;
    ensure!(
        seq == after && rev == revision,
        "The selected input changed. Repeat the test."
    );
    crate::atomically(store, || {
        let now = crate::now_ms();
        ensure!(
            start.elapsed().as_secs() < 600
                && (0..600_000).contains(&(now - at))
                && store.meta("review_epoch")?.as_ref() == Some(&epoch),
            "Check expired or capture changed. Repeat the test."
        );
        let n = store.db.execute(
            "INSERT INTO manual_checks(attempt,change_seq,condition,outcome,at_ms)
          SELECT ?1,seq,?3,?4,?5 FROM events WHERE seq=?2 AND project=?6 AND checkout=?7",
            rusqlite::params![
                Uuid::new_v4().to_string(),
                seq,
                condition,
                outcome,
                now,
                target.project,
                target.checkout
            ],
        )?;
        ensure!(n == 1, "The linked change expired.");
        Ok(rev)
    })
}

/// One journal snapshot. A task's changed-file list can establish a reference, never a tested snapshot.
pub fn handoff(
    store: &Store,
    project: &str,
    checkout: &str,
    selected: Option<&str>,
    issuer: Option<&str>,
    revision: Option<&str>,
) -> Result<String> {
    use rusqlite::OptionalExtension;
    let tx = store.db.unchecked_transaction()?;
    let tasks = tx
        .prepare(
            "SELECT source,json_extract(body,'$.root_task_id') AS task FROM events
         WHERE project=?1 AND checkout=?2 AND event_type='artifact.change' AND task IS NOT NULL
           AND (?3 IS NULL OR task=?3) AND (?4 IS NULL OR source=?4) GROUP BY source,task ORDER BY max(seq) DESC LIMIT 9",
        )?
        .query_map(rusqlite::params![project, checkout, selected,issuer], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let [(source, task)] = tasks.as_slice() else {
        if tasks.is_empty() {
            return Ok("No task-linked change recorded for this checkout and selection.".into());
        }
        let choices = tasks
            .iter()
            .map(|(source, task)| format!("  {source}  {task}"))
            .collect::<Vec<_>>()
            .join("\n");
        return Ok(format!(
            "Several tasks changed this checkout. Choose one with tandem handoff --source <source> --task <id>.\n{choices}"
        ));
    };
    let mut query = tx.prepare(
        "WITH latest AS (
            SELECT seq, source, json_extract(body,'$.root_task_id') AS task,
                   json_extract(body,'$.payload.revision') AS revision,
                   json_extract(body,'$.payload.parent_revision') AS parent
            FROM events WHERE project=?1 AND checkout=?2 AND source=?3 AND json_extract(body,'$.root_task_id')=?4 AND event_type='artifact.change'
              AND (?5 IS NULL OR json_extract(body,'$.payload.revision')=?5) ORDER BY seq DESC LIMIT 1
         ), reports AS (
            SELECT e.seq, json_extract(e.body,'$.payload.outcome') AS outcome, r.value AS revision
            FROM events e JOIN latest l ON e.source=l.source AND json_extract(e.body,'$.root_task_id')=l.task
            JOIN json_each(e.body,'$.payload.revisions') r
            WHERE e.project=?1 AND e.checkout=?2 AND e.event_type IN ('test.result','build.result')
         )
         SELECT l.revision,l.seq,
            EXISTS(SELECT 1 FROM reports WHERE seq<l.seq AND revision=l.parent AND outcome='fail'),
            EXISTS(SELECT 1 FROM reports WHERE seq>l.seq AND revision=l.revision AND outcome='fail'),
            EXISTS(SELECT 1 FROM reports WHERE seq>l.seq AND revision=l.revision AND outcome='pass')
         FROM latest l WHERE l.revision IS NOT NULL AND l.task IS NOT NULL")?;
    let row = query
        .query_row(
            rusqlite::params![project, checkout, source, task, revision],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, bool>(2)?,
                    r.get::<_, bool>(3)?,
                    r.get::<_, bool>(4)?,
                ))
            },
        )
        .optional()?;
    let which = if revision.is_some() {
        "Selected"
    } else {
        "Latest"
    };
    let Some((revision, seq, earlier_failed, failed, passed)) = row else {
        return Ok("No task-linked revision for this selection.".into());
    };
    let verified=tx.query_row("SELECT attempt,config,passed FROM checked_inputs WHERE change_seq=?1 AND revision=?2 ORDER BY at_ms DESC,rowid DESC LIMIT 1",
        rusqlite::params![seq,revision],|r|{
            let (attempt,config,ok)=(r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,bool>(2)?);
            Ok(format!("\nExact file check · JSON {} · {config} · attempt {attempt}\nOnly the recorded bytes were checked. The current working copy may differ.",if ok{"passed"}else{"failed"}))
        }).optional()?.unwrap_or_else(||"\nNo verified input for this change.".into());
    let manual=tx.query_row("SELECT attempt,condition,outcome FROM manual_checks WHERE change_seq=?1 ORDER BY at_ms DESC,rowid DESC LIMIT 1",
       [seq], |row|Ok(format!("\nLatest manual report · {} · {} · attempt {}\nSelf-reported for this file. The running build was not verified. No time added.",
           row.get::<_,String>(1)?,row.get::<_,String>(2)?,row.get::<_,String>(0)?))).optional()?.unwrap_or_default();
    let previous = if earlier_failed {
        "A failed check listed the previous revision. "
    } else {
        ""
    };
    let latest = match (failed, passed) {
        (true, true) => "Both passing and failing reports list this revision.",
        (true, false) => "A failed check lists this revision.",
        (false, true) => "A passing check lists this revision.",
        (false, false) => "No later pass or fail report lists this revision.",
    };
    Ok(format!(
        "Task {task} ({source})\n{which} local file revision {revision}\n{previous}{latest}\nThese are retained reports for the same task. They do not verify which files were tested.{verified}{manual}"
    ))
}

/// This computer's totals for today (UTC). The server's figure also includes your other devices.
pub fn today(store: &Store, now: i64) -> Result<Totals> {
    let start = now.div_euclid(DAY_MS) * DAY_MS;
    // A day earlier too, so time that began before midnight is joined up correctly.
    let events = since(store, start - DAY_MS)?;
    let ledger = compute(&events, &Policy::published_strict(), now);
    let day = Span::new(start, start + DAY_MS);
    Ok(Totals {
        agent_wall_ms: tandem_engine::span::measure(&ledger.agent_union(day)),
        ..ledger.totals(None, day)
    })
}

/// Keep local reports usable while unreadable rows are held for retry.
/// A held event that we can still interpret locally counts as before.
pub fn since(store: &Store, start: i64) -> Result<Vec<Event>> {
    let mut statement = store.db.prepare(
        "SELECT seq, project, body, held_ms IS NOT NULL FROM events
         WHERE occurred_at_ms >= ?1 ORDER BY seq",
    )?;
    let mut rows = statement.query([start])?;
    let mut events = Vec::new();
    while let Some(row) = rows.next()? {
        match read_event(row) {
            Ok(event) => events.push(event),
            Err(_) if row.get::<_, bool>(3)? => continue,
            Err(err) => return Err(err),
        }
    }
    Ok(events)
}

/// Reads stored events with a query that returns `seq, project, body`.
pub fn load(store: &Store, sql: &str, params: impl rusqlite::Params) -> Result<Vec<Event>> {
    load_from(&store.db, sql, params)
}

pub fn load_from(
    db: &rusqlite::Connection,
    sql: &str,
    params: impl rusqlite::Params,
) -> Result<Vec<Event>> {
    let mut statement = db.prepare(sql)?;
    let mut rows = statement.query(params)?;
    let mut events = Vec::new();
    while let Some(row) = rows.next()? {
        events.push(read_event(row)?);
    }
    Ok(events)
}

fn read_event(row: &rusqlite::Row<'_>) -> Result<Event> {
    let seq = row.get(0)?;
    // Borrow the SQLite strings until this row advances. The old typed reads are the
    // exceptional path, so malformed column types/UTF-8 keep their column diagnostics.
    let project = match row.get_ref(1)?.as_str_or_null() {
        Ok(project) => project.map(Cow::Borrowed),
        Err(_) => row.get::<_, Option<String>>(1)?.map(Cow::Owned),
    };
    let project = project.as_deref().and_then(|p| Uuid::parse_str(p).ok());
    let body = match row.get_ref(2)?.as_str() {
        Ok(body) => Cow::Borrowed(body),
        Err(_) => Cow::Owned(row.get::<_, String>(2)?),
    };
    Ok(Event::check(Store::envelope(
        &body,
        seq,
        Uuid::nil(),
        project,
    )?)?)
}

/// A project's name on this computer.
pub fn project_name(store: &Store, id: Uuid) -> Result<Option<String>> {
    use rusqlite::OptionalExtension;
    Ok(store
        .db
        .query_row(
            "SELECT name FROM projects WHERE id = ?1",
            [id.to_string()],
            |r| r.get(0),
        )
        .optional()?)
}

pub fn today_seconds(store: &Store, now: i64) -> Result<i64> {
    Ok(today(store, now)?.seconds())
}

pub fn hours(ms: i64) -> String {
    let minutes = ms / 60_000;
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

pub fn ago(then: i64, now: i64) -> String {
    let seconds = (now - then).max(0) / 1000;
    match seconds {
        ..90 => "just now".into(),
        90..5_400 => format!("{} min ago", seconds / 60),
        5_400..172_800 => format!("{} h ago", seconds / 3600),
        _ => format!("{} days ago", seconds / 86_400),
    }
}

#[cfg(test)]
mod borrowed_row_tests {
    use super::*;
    use crate::store::Draft;
    use rusqlite::params;
    use serde_json::json;
    use std::path::PathBuf;
    use tandem_events::Actor;

    struct TestDir(PathBuf);
    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn journal() -> (TestDir, Store) {
        let root =
            TestDir(std::env::temp_dir().join(format!("tandem-borrowed-row-{}", Uuid::new_v4())));
        let store = Store::open(&root.0.join("state"), &root.0.join("home")).unwrap();
        (root, store)
    }
    // Direct copy of the pre-change conversions, including invalid-column and validation failures.
    fn owned_scan(store: &Store, sql: &str, since: i64) -> Result<Vec<Event>> {
        let mut statement = store.db.prepare(sql)?;
        let rows = statement.query_map([since], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        let mut events = Vec::new();
        for row in rows {
            let (seq, project, body) = row?;
            let project = project.and_then(|p| Uuid::parse_str(&p).ok());
            events.push(Event::check(Store::envelope(
                &body,
                seq,
                Uuid::nil(),
                project,
            )?)?);
        }
        Ok(events)
    }
    #[test]
    fn exact_check_binds_only_bytes_of_the_selected_change() {
        let (dir, store) = journal();
        let root = dir.0.join("p");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        let root = root.canonicalize().unwrap();
        let p = store.add_project(&root).unwrap();
        let path = root.join("a.json");
        std::fs::write(&path, b"{}").unwrap();
        let (_, checkout) = store.checkout(path.to_str().unwrap()).unwrap().unwrap();
        let resource = crate::observe::resource(&store, &p, std::path::Path::new("a.json"));
        let rev = crate::observe::revision(&store, &resource, b"{}");
        store.db.execute("INSERT INTO events(occurred_at_ms,source,event_type,project,body,checkout) VALUES(1,'pi','artifact.change',?1,?2,?3)",
            params![p.id,json!({"root_task_id":"a","payload":{"revision":rev,"resource":resource}}).to_string(),checkout]).unwrap();
        let target = Target {
            project: &p.id,
            checkout: &checkout,
            task: "a",
            source: Some("pi"),
        };
        assert!(validate_json(&store, &target, &path).unwrap().1);
        assert!(
            validate_json(
                &store,
                &Target {
                    task: "b",
                    ..target
                },
                &path
            )
            .is_err()
        );
        let outcome = manual_check(&store, &target, &path, "layout", |r| {
            assert_eq!(r, rev);
            assert!(store.db.is_autocommit());
            Ok("fail".into())
        })
        .unwrap();
        assert_eq!(outcome, rev);
        assert!(manual_check(&store, &target, &path, "layout", |_| Ok("".into())).is_err());
        assert!(
            manual_check(&store, &target, &path, "layout", |_| {
                store.set_meta("paused", Some("10"))?;
                store.set_meta("paused", None)?;
                Ok("pass".into())
            })
            .is_err()
        );
        assert!(
            manual_check(&store, &target, &path, "layout", |_| {
                std::fs::write(&path, b"not json")?;
                Ok("pass".into())
            })
            .is_err()
        );
        let card = handoff(&store, &p.id, &checkout, Some("a"), Some("pi"), None).unwrap();
        assert!(
            card.contains("JSON passed")
                && card.contains("layout · fail")
                && card.contains("Self-reported")
        );
        assert_eq!(
            store
                .db
                .query_row("SELECT count(*) FROM events", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
        store.db.execute(
            "INSERT INTO events(occurred_at_ms,source,event_type,project,body,checkout)
             SELECT occurred_at_ms,'other',event_type,project,body,checkout FROM events WHERE source='pi'",[]
        ).unwrap();
        assert!(
            validate_json(
                &store,
                &Target {
                    source: None,
                    ..target
                },
                &path
            )
            .is_err()
        );
        let other = handoff(&store, &p.id, &checkout, Some("a"), Some("other"), None).unwrap();
        assert!(!other.contains("JSON passed") && !other.contains("layout · fail"));
        store
            .db
            .execute("DELETE FROM events WHERE source='other'", [])
            .unwrap();
        std::fs::write(&path, b"not json").unwrap();
        assert!(validate_json(&store, &target, &path).is_err());
        let card = handoff(&store, &p.id, &checkout, Some("a"), None, None).unwrap();
        assert!(card.contains("JSON passed") && card.contains("current working copy may differ"));
        store.db.execute("DELETE FROM events", []).unwrap();
        assert_eq!(
            store
                .db
                .query_row("SELECT count(*) FROM manual_checks", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            store
                .db
                .query_row("SELECT count(*) FROM checked_inputs", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn handoff_uses_explicit_task_references_and_preserves_negative_results() {
        let (_dir, store) = journal();
        store
            .db
            .execute_batch("INSERT INTO projects(id,root,name) VALUES('a','a','a'),('b','b','b')")
            .unwrap();
        let add = |project: &str, task: &str, kind: &str, payload: serde_json::Value| {
            store
                .db
                .execute(
                    "INSERT INTO events(occurred_at_ms, source, event_type, project, body, checkout)
                VALUES(1,'claude',?1,?2,?3,'checkout')",
                    params![
                        kind,
                        project,
                        json!({"root_task_id":task,"payload":payload}).to_string()
                    ],
                )
                .unwrap();
        };
        let result = |outcome: &str, rev: &str| json!({"revisions":[rev],"outcome":outcome});
        add("a", "one", "test.result", result("fail", "17"));
        add(
            "a",
            "one",
            "artifact.change",
            json!({"revision":"18","parent_revision":"17"}),
        );
        add("b", "one", "test.result", result("pass", "18"));
        add("a", "two", "test.result", result("pass", "18"));
        add("a", "one", "test.result", result("ran", "18"));
        let before = handoff(&store, "a", "checkout", None, None, None).unwrap();
        assert!(before.contains("previous revision") && before.contains("No later pass"));
        add("a", "one", "test.result", result("fail", "18"));
        let once = handoff(&store, "a", "checkout", None, None, None).unwrap();
        assert!(once.contains("failed check lists this revision"));
        for _ in 0..5 {
            add("a", "one", "test.result", result("fail", "18"));
        }
        assert_eq!(
            once,
            handoff(&store, "a", "checkout", None, None, None).unwrap()
        );
        add("a", "one", "build.result", result("pass", "18"));
        assert!(
            handoff(&store, "a", "checkout", None, None, None)
                .unwrap()
                .contains("Both passing and failing")
        );
        add("a", "two", "artifact.change", json!({"revision":"20"}));
        assert!(
            handoff(&store, "a", "checkout", None, None, None)
                .unwrap()
                .contains("--task")
        );
        assert!(
            handoff(&store, "a", "checkout", Some("one"), None, None)
                .unwrap()
                .contains("revision 18")
        );
        assert!(
            handoff(&store, "a", "checkout", Some("two"), None, None)
                .unwrap()
                .contains("revision 20")
        );
        assert!(
            handoff(&store, "a", "other", Some("two"), None, None)
                .unwrap()
                .contains("No task-linked")
        );
        let selected = |task, revision| {
            handoff(&store, "a", "checkout", Some(task), None, Some(revision)).unwrap()
        };
        assert!(selected("two", "18").contains("No task-linked"));
        assert!(selected("one", "20").contains("No task-linked"));
        assert!(selected("one", "18").contains("Both passing and failing"));
        add("a", "one", "artifact.change", json!({}));
        assert!(selected("one", "18").contains("Selected local file revision 18"));
        assert!(
            handoff(&store, "a", "checkout", Some("one"), None, None)
                .unwrap()
                .contains("No task-linked")
        );
    }

    const T: i64 = 1_800_000_100_000;
    const Q: &str = "SELECT seq,project,body FROM events WHERE occurred_at_ms>=?1 ORDER BY seq";
    #[test]
    fn row_borrows_preserve_every_checked_event_and_sequence_at_the_cutoff() {
        let (_root, store) = journal();
        let p = Uuid::new_v4().to_string();
        store
            .db
            .execute(
                "INSERT INTO projects(id,root,name) VALUES(?1,'a','a'),('bad-uuid','b','b')",
                [&p],
            )
            .unwrap();
        for (i, delta) in [0, -1, 3, 1, 2, 0, -30, 15].into_iter().enumerate() {
            let mut d = Draft::new("recorder", "presence.change", Actor::Unknown, T + delta);
            // Bad local project text has always become None, not an invented project ID.
            d.project = match i % 3 {
                0 => Some(p.as_str()),
                1 => None,
                _ => Some("bad-uuid"),
            };
            d.payload = json!({"state":"pause"});
            store.append(d).unwrap();
        }
        store
            .db
            .execute("DELETE FROM events WHERE seq=4", [])
            .unwrap();
        for since in T - 31..=T + 16 {
            assert_eq!(
                load(&store, Q, [since]).unwrap(),
                owned_scan(&store, Q, since).unwrap()
            );
        }
    }
    #[test]
    fn malformed_columns_and_envelopes_still_fail_at_the_same_row_with_the_same_error() {
        let (_root, store) = journal();
        let sql = "INSERT INTO events(occurred_at_ms,source,event_type,body) VALUES(?1,'recorder','presence.change',?2)";
        let mut d = Draft::new("recorder", "presence.change", Actor::Unknown, T);
        d.payload = json!({"state":"pause"});
        store.append(d).unwrap();
        store
            .db
            .execute(sql, params![T + 1, "{}".to_string()])
            .unwrap();
        for bad in [
            "UPDATE events SET project=X'FF' WHERE seq=2",
            "UPDATE events SET project=CAST(X'FF' AS TEXT) WHERE seq=2",
            "UPDATE events SET project=NULL,body=X'FF' WHERE seq=2",
            "UPDATE events SET body=CAST(X'FF' AS TEXT) WHERE seq=2",
            "UPDATE events SET body='{}' WHERE seq=2",
            "UPDATE events SET body=json_set((SELECT body FROM events WHERE seq=1),'$.schema_version',999) WHERE seq=2",
        ] {
            store.db.execute(bad, []).unwrap();
            assert_eq!(
                load(&store, Q, [T]).unwrap_err().to_string(),
                owned_scan(&store, Q, T).unwrap_err().to_string(),
                "{bad}"
            );
        }
        assert!(load(&store, Q, [T + 2]).unwrap().is_empty());
    }
}
