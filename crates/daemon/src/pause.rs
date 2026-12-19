// SPDX-License-Identifier: AGPL-3.0-only
//! Pausing the recorder. Work seen while paused is held on this computer and never sent. When the person resumes,
//! they choose: the held work is added, with the pause ended where that work began, or it is deleted.
//!
//! Nothing here opens a transaction. Callers run each step as one write.

use crate::presence;
use crate::report;
use crate::store::Store;
use anyhow::{Result, bail};
use tandem_engine::{Policy, Span, compute};
use tandem_events::Actor;

/// Work held while paused.
pub struct Held {
    pub from: i64,
    pub to: i64,
    /// What the shared rules would count of it, on its own.
    pub counted_ms: i64,
    pub project: Option<String>,
    /// The agent seen last in it, by source name.
    pub agent: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Add,
    Drop,
}

/// Pauses now, for good or until `until`. Pausing again only changes when it ends.
pub fn pause(store: &Store, now: i64, until: Option<i64>) -> Result<()> {
    if !store.paused()? {
        presence(store, "pause", now)?;
        store.set_meta("paused", Some(&now.to_string()))?;
    }
    store.set_meta("paused_until", until.map(|u| u.to_string()).as_deref())?;
    Ok(())
}

/// When the pause began. Pauses from before this was kept have no start.
pub fn since(store: &Store) -> Result<Option<i64>> {
    Ok(store.meta("paused")?.and_then(|v| v.parse().ok()))
}

pub fn until(store: &Store) -> Result<Option<i64>> {
    Ok(store.meta("paused_until")?.and_then(|v| v.parse().ok()))
}

fn unpause(store: &Store, at: i64) -> Result<()> {
    store.set_meta("paused", None)?;
    store.set_meta("paused_until", None)?;
    presence(store, "unpause", at)
}

/// Ends a pause whose time is up. Held work stays until the person adds or drops it.
pub fn tick(store: &Store, now: i64) -> Result<bool> {
    match until(store)? {
        Some(until) if now >= until && store.paused()? => {
            unpause(store, until)?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

/// Records again. Held work needs a choice, and is then added or dropped. Held work left from a timed pause that
/// already ended is settled the same way.
pub fn resume(store: &Store, now: i64, choice: Option<Choice>) -> Result<()> {
    let first: Option<i64> =
        store
            .db
            .query_row("SELECT min(occurred_at_ms) FROM paused_work", [], |r| {
                r.get(0)
            })?;
    match (first, choice) {
        (Some(_), None) => bail!("work was held while paused: add it or drop it"),
        (Some(first), Some(Choice::Add)) => {
            if store.paused()? {
                store.set_meta("paused", None)?;
                store.set_meta("paused_until", None)?;
            }
            // Ends the pause where the held work began, so its time can count. An unpause after that changes nothing.
            presence(store, "unpause", first)?;
            store.db.execute_batch(
                "INSERT INTO events (occurred_at_ms, source, event_type, project, body)
                     SELECT occurred_at_ms, source, event_type, project, body FROM paused_work ORDER BY seq;
                 DELETE FROM paused_work;",
            )?;
        }
        (Some(_), Some(Choice::Drop)) => {
            // Runs that began while paused are forgotten with their start, so the next report starts a run afresh
            // instead of continuing one the server never heard of.
            store.db.execute_batch(
                "CREATE TEMP TABLE dropped AS SELECT task FROM sessions WHERE run IN
                     (SELECT json_extract(body, '$.run_id') FROM paused_work WHERE event_type = 'agent.run.start');
                 DELETE FROM sessions WHERE task IN (SELECT task FROM dropped);
                 DELETE FROM prompts WHERE task IN (SELECT task FROM dropped);
                 DELETE FROM touched WHERE task IN (SELECT task FROM dropped);
                 DELETE FROM run_usage WHERE task IN (SELECT task FROM dropped);
                 DROP TABLE dropped;
                 DELETE FROM paused_work;",
            )?;
            if store.paused()? {
                unpause(store, now)?;
            }
        }
        (None, _) => {
            if store.paused()? {
                unpause(store, now)?;
            }
        }
    }
    Ok(())
}

/// The held work, summed with the shared rules as if it stood alone.
pub fn held(store: &Store, now: i64) -> Result<Option<Held>> {
    let events = report::load(
        store,
        "SELECT seq, project, body FROM paused_work ORDER BY seq",
        [],
    )?;
    let times = events.iter().map(|e| e.envelope.occurred_at_ms);
    let (Some(from), Some(to)) = (times.clone().min(), times.max()) else {
        return Ok(None);
    };
    let ledger = compute(&events, &Policy::strict(), now);
    let window = Span::new(from, now.max(to + 1));
    let counted_ms = ledger.totals(None, window).credit_ms;
    let mut by_project = std::collections::BTreeMap::new();
    for credit in &ledger.spans {
        *by_project.entry(credit.project).or_insert(0) += credit.credit_ms(window);
    }
    let project = by_project
        .into_iter()
        .max_by_key(|(_, ms)| *ms)
        .map(|(p, _)| report::project_name(store, p))
        .transpose()?
        .flatten();
    let agent = events
        .iter()
        .rev()
        .find(|e| e.envelope.actor == Actor::Agent)
        .map(|e| e.envelope.source_id.as_str().to_owned());
    Ok(Some(Held {
        from,
        to,
        counted_ms,
        project,
        agent,
    }))
}
