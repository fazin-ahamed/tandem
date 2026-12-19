// SPDX-License-Identifier: AGPL-3.0-only
//! What the tray widget shows, as JSON for `tandem widget`. The figures are this computer's alone, computed here
//! with the shared rules, for the local day.

use crate::pause;
use crate::report;
use crate::store::{DAY_MS, Store};
use anyhow::Result;
use chrono::{Local, TimeZone};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use tandem_engine::{Ledger, Policy, Span, compute};
use tandem_events::{Actor, Event};
use uuid::Uuid;

/// A gap longer than this ends a sitting, as on the dashboard.
const SITTING_GAP: i64 = 10 * 60_000;
/// An agent seen this recently is still working.
const AGENT_RECENT: i64 = 5 * 60_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    You,
    WithAgent,
    AgentAlone,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::You => "you",
            Kind::WithAgent => "with_agent",
            Kind::AgentAlone => "agent_alone",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub span: Span,
    pub project: Uuid,
    pub kind: Kind,
}

pub fn state(store: &Store, now: i64) -> Result<Value> {
    let day = local_day(now);
    // From a day earlier, so time that began before midnight is joined up correctly.
    let events = report::load(
        store,
        "SELECT seq, project, body FROM events WHERE occurred_at_ms >= ?1 ORDER BY seq",
        [day.start - DAY_MS],
    )?;
    let ledger = compute(&events, &Policy::strict(), now);
    let totals = ledger.totals(None, day);
    let segments = segments(&ledger, day);
    let alone: i64 = segments
        .iter()
        .filter(|s| s.kind == Kind::AgentAlone)
        .map(|s| s.span.len())
        .sum();
    let current = match sitting(&segments, now) {
        Some((since, counted, project)) => json!({
            "since_ms": since,
            "counted_ms": counted,
            "project": report::project_name(store, project)?,
            "agent": agent_at(&events, now),
        }),
        None => Value::Null,
    };
    let paused = if store.paused()? {
        json!({ "since_ms": pause::since(store)?, "until_ms": pause::until(store)? })
    } else {
        Value::Null
    };
    let held = match pause::held(store, now)? {
        Some(h) => json!({
            "from_ms": h.from,
            "to_ms": h.to,
            "counted_ms": h.counted_ms,
            "project": h.project,
            "agent": h.agent,
        }),
        None => Value::Null,
    };
    let server = store.meta("server")?;
    Ok(json!({
        "v": 1,
        "now_ms": now,
        "version": crate::release_version(),
        "computer": computer_name(),
        "paired": server.is_some(),
        "dashboard": server.unwrap_or_else(|| crate::upload::default_server()),
        "sent_ms": store.meta("sent_ms")?.and_then(|v| v.parse::<i64>().ok()),
        "problem": store.meta("problem")?,
        "paused": paused,
        "held": held,
        "day": {
            "start_ms": day.start,
            "end_ms": day.end,
            "counted_ms": totals.credit_ms,
            "with_agent_ms": totals.agent_alongside_ms,
            "you_ms": totals.credit_ms - totals.agent_alongside_ms,
            "agent_alone_ms": alone,
        },
        "segments": segments.iter().map(|s| json!({
            "start_ms": s.span.start,
            "end_ms": s.span.end,
            "kind": s.kind.name(),
        })).collect::<Vec<_>>(),
        "current": current,
    }))
}

/// Today on this computer's clock, midnight to midnight.
fn local_day(now: i64) -> Span {
    let midnight = |date: chrono::NaiveDate| {
        date.and_hms_opt(0, 0, 0)
            .and_then(|t| Local.from_local_datetime(&t).earliest())
            .map(|t| t.timestamp_millis())
    };
    let today = Local
        .timestamp_millis_opt(now)
        .single()
        .map(|t| t.date_naive());
    match today.and_then(|d| Some((midnight(d)?, midnight(d.succ_opt()?)?))) {
        Some((start, end)) => Span::new(start, end),
        None => {
            let start = now.div_euclid(DAY_MS) * DAY_MS;
            Span::new(start, start + DAY_MS)
        }
    }
}

/// Splits each project's time into you alone, you with an agent, and the agent alone, in time order.
pub fn segments(ledger: &Ledger, window: Span) -> Vec<Segment> {
    let projects: BTreeSet<Uuid> = ledger
        .spans
        .iter()
        .map(|c| c.project)
        .chain(ledger.agent_wall.keys().copied())
        .collect();
    let mut out: Vec<Segment> = Vec::new();
    for project in projects {
        let human: Vec<Span> = ledger
            .spans
            .iter()
            .filter(|c| c.project == project)
            .filter_map(|c| c.span.clip(window))
            .collect();
        let agent: Vec<Span> = ledger
            .agent_wall
            .get(&project)
            .into_iter()
            .flatten()
            .filter_map(|s| s.clip(window))
            .collect();
        let mut cuts: Vec<i64> = human
            .iter()
            .chain(&agent)
            .flat_map(|s| [s.start, s.end])
            .collect();
        cuts.sort_unstable();
        cuts.dedup();
        let covers =
            |spans: &[Span], a: i64, b: i64| spans.iter().any(|s| s.start <= a && s.end >= b);
        let mut last: Option<Segment> = None;
        for pair in cuts.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let kind = match (covers(&human, a, b), covers(&agent, a, b)) {
                (true, true) => Kind::WithAgent,
                (true, false) => Kind::You,
                (false, true) => Kind::AgentAlone,
                (false, false) => {
                    out.extend(last.take());
                    continue;
                }
            };
            match &mut last {
                Some(seg) if seg.kind == kind && seg.span.end == a => seg.span.end = b,
                _ => {
                    out.extend(last.take());
                    last = Some(Segment {
                        span: Span::new(a, b),
                        project,
                        kind,
                    });
                }
            }
        }
        out.extend(last);
    }
    out.sort_by_key(|s| (s.span.start, s.span.end));
    out
}

/// The sitting still going on: its start, what counted in it, and the project with the most time in it. Agent time
/// alone does not make a sitting.
fn sitting(segments: &[Segment], now: i64) -> Option<(i64, i64, Uuid)> {
    let counted: Vec<&Segment> = segments
        .iter()
        .filter(|s| s.kind != Kind::AgentAlone)
        .collect();
    let last = counted.last()?;
    if now - last.span.end > SITTING_GAP {
        return None;
    }
    let mut start = counted.len() - 1;
    let mut reach = last.span.start;
    while start > 0 && reach - counted[start - 1].span.end <= SITTING_GAP {
        start -= 1;
        reach = reach.min(counted[start].span.start);
    }
    let group = &counted[start..];
    let mut by_project = std::collections::BTreeMap::new();
    for s in group {
        *by_project.entry(s.project).or_insert(0) += s.span.len();
    }
    let project = by_project.into_iter().max_by_key(|(_, ms)| *ms)?.0;
    Some((reach, group.iter().map(|s| s.span.len()).sum(), project))
}

/// The agent that reported most recently, if it did so lately.
fn agent_at(events: &[Event], now: i64) -> Option<String> {
    events
        .iter()
        .filter(|e| e.envelope.actor == Actor::Agent)
        .filter(|e| now - e.envelope.occurred_at_ms <= AGENT_RECENT)
        .max_by_key(|e| e.envelope.occurred_at_ms)
        .map(|e| e.envelope.source_id.as_str().to_owned())
}

/// The computer's name, for the widget's header.
fn computer_name() -> Option<String> {
    let name = std::env::var("COMPUTERNAME")
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .or_else(|| {
            let out = std::process::Command::new("hostname").output().ok()?;
            String::from_utf8(out.stdout).ok()
        })?;
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(a: i64, b: i64, kind: Kind) -> Segment {
        Segment {
            span: Span::new(a, b),
            project: Uuid::nil(),
            kind,
        }
    }

    #[test]
    fn a_sitting_runs_back_until_a_long_gap() {
        let m = 60_000;
        let segments = [
            seg(0, 10 * m, Kind::You),
            // A 30 minute gap ends the first sitting.
            seg(40 * m, 50 * m, Kind::You),
            seg(55 * m, 60 * m, Kind::WithAgent),
            seg(60 * m, 90 * m, Kind::AgentAlone),
        ];
        let (since, counted, _) = sitting(&segments, 65 * m).unwrap();
        assert_eq!((since, counted), (40 * m, 15 * m));
        // Over ten minutes after the last counted time, nothing is going on.
        assert!(sitting(&segments, 75 * m).is_none());
    }
}
