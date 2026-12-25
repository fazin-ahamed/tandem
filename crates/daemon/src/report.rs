// SPDX-License-Identifier: AGPL-3.0-only
//! Figures computed on this computer, with the same engine and policy the server publishes.

use crate::store::{DAY_MS, Store};
use anyhow::Result;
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
           AND json_extract(body,'$.actor')='human'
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

/// This computer's totals for today (UTC). The server's figure also includes your other devices.
pub fn today(store: &Store, now: i64) -> Result<Totals> {
    let start = now.div_euclid(DAY_MS) * DAY_MS;
    // A day earlier too, so time that began before midnight is joined up correctly.
    let events = load(
        store,
        "SELECT seq, project, body FROM events WHERE occurred_at_ms >= ?1 ORDER BY seq",
        [start - DAY_MS],
    )?;
    let ledger = compute(&events, &Policy::published_strict(), now);
    Ok(ledger.totals(None, Span::new(start, start + DAY_MS)))
}

/// Reads stored events with a query that returns `seq, project, body`.
pub fn load(store: &Store, sql: &str, params: impl rusqlite::Params) -> Result<Vec<Event>> {
    let mut statement = store.db.prepare(sql)?;
    let mut rows = statement.query(params)?;
    let mut events = Vec::new();
    while let Some(row) = rows.next()? {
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
        events.push(Event::check(Store::envelope(
            &body,
            seq,
            Uuid::nil(),
            project,
        )?)?);
    }
    Ok(events)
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
    const T: i64 = 1_800_000_100_000;
    const Q: &str = "SELECT seq,project,body FROM events WHERE occurred_at_ms>=?1 ORDER BY seq";
    #[test]
    fn row_borrows_preserve_every_checked_event_and_sequence_at_the_cutoff() {
        let (_root, store) = journal();
        let p = Uuid::new_v4().to_string();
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
