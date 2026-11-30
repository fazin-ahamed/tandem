// SPDX-License-Identifier: AGPL-3.0-only
//! Figures computed on this computer, with the same engine and policy the server publishes.

use crate::store::{DAY_MS, Store};
use anyhow::Result;
use tandem_engine::{Policy, Span, Totals, compute};
use tandem_events::Event;
use uuid::Uuid;

/// This computer's totals for today (UTC). The server's figure also includes your other devices.
pub fn today(store: &Store, now: i64) -> Result<Totals> {
    let start = now.div_euclid(DAY_MS) * DAY_MS;
    // A day earlier too, so time that began before midnight is joined up correctly.
    let mut statement = store
        .db
        .prepare("SELECT seq, project, body FROM events WHERE occurred_at_ms >= ?1 ORDER BY seq")?;
    let rows = statement.query_map([start - DAY_MS], |r| {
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
    let ledger = compute(&events, &Policy::strict(), now);
    Ok(ledger.totals(None, Span::new(start, start + DAY_MS)))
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
