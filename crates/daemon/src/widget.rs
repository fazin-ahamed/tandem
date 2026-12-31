// SPDX-License-Identifier: AGPL-3.0-only
//! What the tray widget shows, as JSON for `tandem widget`. The figures are this computer's alone, computed here
//! with the shared rules, for the local day.

use crate::pause;
use crate::report;
use crate::store::{DAY_MS, Store};
use anyhow::Result;
use chrono::{Local, TimeZone};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tandem_engine::{Ledger, Policy, Span, compute};
use tandem_events::{Actor, Event};
use uuid::Uuid;

/// A gap longer than this ends a sitting, as on the dashboard.
pub const SITTING_GAP: i64 = 10 * 60_000;
/// An agent seen this recently is still working.
const AGENT_RECENT: i64 = 5 * 60_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    You,
    WithAgent,
    AgentAlone,
}

impl Kind {
    pub fn name(self) -> &'static str {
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
    let ledger = compute(&events, &Policy::published_strict(), now);
    let totals = ledger.totals(None, day);
    let segments = segments(&ledger, day);
    let pieces = device_clock(&ledger, day);
    let clock = Clock::of(&pieces);
    let current = match sitting(&segments, now) {
        Some((since, _, project)) => json!({
            "since_ms": since,
            "counted_ms": ledger.totals(None,Span::new(since,day.end)).credit_ms,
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
    let sent = store.meta("sent_ms")?.and_then(|v| v.parse::<i64>().ok());
    let mut problem = store.meta("problem")?;
    // The CLI keeps the last failure for diagnostics. A later send resolves
    // it for the app unless part of that backlog is still waiting or held.
    if problem.is_some()
        && let Some(failed) = store
            .meta("problem_ms")?
            .and_then(|v| v.parse::<i64>().ok())
        && sent.is_some_and(|at| at > failed)
        && !store.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM events WHERE sent = 0
             AND (held_ms IS NOT NULL OR occurred_at_ms <= ?1))",
            [failed],
            |row| row.get::<_, bool>(0),
        )?
    {
        problem = None;
    }
    Ok(json!({
        "v": 1,
        "now_ms": now,
        "version": crate::release_version(),
        "computer": computer_name(),
        "paired": server.is_some(),
        "dashboard": server.unwrap_or_else(|| crate::upload::default_server()),
        "sent_ms": sent,
        "problem": problem,
        "paused": paused,
        "held": held,
        "day": {
            "start_ms": day.start,
            "end_ms": day.end,
            "counted_ms": totals.credit_ms,
            "with_agent_ms": clock.with_agent,
            "you_ms": totals.credit_ms - clock.with_agent,
            "agent_alone_ms": clock.agent_alone,
        },
        "policy":ledger.policy_id, "ledger":ledger.digest,
        "segments": pieces.iter().map(|s| json!({
            "start_ms": s.span.start,
            "end_ms": s.span.end,
            "kind": s.kind.name(),
            "origin_ms":s.origin,"weight_ppm":s.weight,"counted_ms":s.counted(),
        })).collect::<Vec<_>>(),
        "current": current,
    }))
}

/// Today on this computer's clock, midnight to midnight.
pub fn local_day(now: i64) -> Span {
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

/// One day's time by kind, on one physical clock.
pub struct Clock {
    pub you: i64,
    pub with_agent: i64,
    pub agent_alone: i64,
}

impl Clock {
    fn of(pieces: &[Piece]) -> Self {
        let sum = |kind, ms: fn(&Piece) -> i64| -> i64 {
            pieces.iter().filter(|p| p.kind == kind).map(ms).sum()
        };
        Self {
            you: sum(Kind::You, Piece::counted),
            with_agent: sum(Kind::WithAgent, Piece::counted),
            agent_alone: sum(Kind::AgentAlone, |p| p.span.len()),
        }
    }
}

pub fn clock(ledger: &Ledger, window: Span) -> Clock {
    Clock::of(&device_clock(ledger, window))
}

struct Piece {
    span: Span,
    origin: i64,
    weight: u32,
    kind: Kind,
}

impl Piece {
    fn counted(&self) -> i64 {
        tandem_engine::share_ms(
            Span::new(self.origin, self.span.end),
            self.weight,
            self.span,
        )
    }
}

// Display one physical clock. Credits are already exclusive, but several
// agent walls can cover the same instant, including on another project.
fn device_clock(ledger: &Ledger, window: Span) -> Vec<Piece> {
    use tandem_engine::{span::subtract, union};
    let wall = ledger.agent_union(window);
    let human = union(ledger.spans.iter().filter_map(|c| c.span.clip(window)));
    let mut out = Vec::new();
    for c in &ledger.spans {
        let Some(s) = c.span.clip(window) else {
            continue;
        };
        let piece = |span, kind| Piece {
            span,
            kind,
            origin: c.span.start,
            weight: c.weight_ppm,
        };
        out.extend(subtract(s, &wall).into_iter().map(|p| piece(p, Kind::You)));
        let i = wall.partition_point(|a| a.end <= s.start);
        out.extend(
            wall[i..]
                .iter()
                .take_while(|a| a.start < s.end)
                .filter_map(|a| a.clip(s))
                .map(|p| piece(p, Kind::WithAgent)),
        );
    }
    for run in wall {
        out.extend(subtract(run, &human).into_iter().map(|span| Piece {
            span,
            origin: span.start,
            weight: 0,
            kind: Kind::AgentAlone,
        }));
    }
    out.sort_unstable_by_key(|p| p.span);
    out
}

/// Splits each project's time into you alone, you with an agent, and the agent alone, in time order.
pub fn segments(ledger: &Ledger, window: Span) -> Vec<Segment> {
    // One pass to bucket clipped edges instead of re-scanning all projects for each project.
    type Edges = Vec<(i64, i8, i8)>;
    // The usual single-project day needs neither a tree node nor a final sort.
    let mut first: Option<(Uuid, Edges)> = None;
    let mut others: BTreeMap<Uuid, Edges> = BTreeMap::new();
    let mut add = |project, span: Span, human: i8, agent: i8| {
        if let Some(s) = span.clip(window) {
            let (first_id, first_edges) = first.get_or_insert_with(|| (project, Vec::new()));
            let edges = if *first_id == project {
                first_edges
            } else {
                others.entry(project).or_default()
            };
            edges.push((s.start, human, agent));
            edges.push((s.end, -human, -agent));
        }
    };
    for credit in &ledger.spans {
        add(credit.project, credit.span, 1, 0);
    }
    for (&project, wall) in &ledger.agent_wall {
        for &span in wall {
            add(project, span, 0, 1);
        }
    }

    let mut out: Vec<Segment> = Vec::new();
    let multiple_projects = !others.is_empty();
    for (project, mut edges) in first.into_iter().chain(others) {
        edges.sort_unstable_by_key(|edge| edge.0);
        let mut previous = edges[0].0; // We only insert a bucket with a nonempty clipped span.
        let (mut human, mut agent) = (0_i64, 0_i64);
        for (at, human_delta, agent_delta) in edges {
            // Emit [previous, at) before applying this instant's edges. Equal-time edges add
            // no time, so an end meeting a start is independent of the sort's tie order.
            if previous < at {
                let kind = match (human > 0, agent > 0) {
                    (true, true) => Some(Kind::WithAgent),
                    (true, false) => Some(Kind::You),
                    (false, true) => Some(Kind::AgentAlone),
                    (false, false) => None,
                };
                if let Some(kind) = kind {
                    if let Some(last) = out.last_mut()
                        && last.project == project
                        && last.kind == kind
                        && last.span.end == previous
                    {
                        last.span.end = at;
                    } else {
                        out.push(Segment {
                            project,
                            kind,
                            span: Span::new(previous, at),
                        });
                    }
                }
            }
            human += i64::from(human_delta);
            agent += i64::from(agent_delta);
            previous = at;
        }
    }
    if multiple_projects {
        // Two pieces within one project cannot share endpoints. Spelling out the old UUID tie
        // order lets us sort in place, without a second output-sized buffer.
        out.sort_unstable_by_key(|s| (s.span.start, s.span.end, s.project));
    }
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
    // The strict ledger uses this same millisecond cutoff. A timestamp ahead of the clock
    // cannot identify a current agent, even if only one millisecond ahead.
    let recent = now.saturating_sub(AGENT_RECENT)..=now;
    events
        .iter()
        .filter(|e| e.envelope.actor == Actor::Agent)
        .filter(|e| recent.contains(&e.envelope.occurred_at_ms))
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

    fn agent_event(source: &str, at: i64) -> Event {
        let project = Uuid::from_u128(1);
        let envelope = serde_json::from_value(json!({
            "schema_version": tandem_events::SCHEMA_VERSION, "event_id": Uuid::new_v4(),
            "boot_id": Uuid::nil(), "device_id": Uuid::nil(), "source_id": source,
            "source_version":"1", "sequence":1, "event_type":"agent.run.start",
            "actor":"agent", "actor_basis":"native_agent_event", "project_basis":"local_root",
            "project_id": project, "run_id":"fixture", "occurred_at_ms":at,
            "payload":{"harness":"fixture"}
        }))
        .unwrap();
        Event::check(envelope).unwrap()
    }

    #[test]
    fn a_future_agent_cannot_appear_or_replace_a_current_agent() {
        let now = 1_800_000_100_000;
        let later = agent_event("later", now + 1);
        assert_eq!(agent_at(std::slice::from_ref(&later), now), None);
        let events = [agent_event("active", now - 1), later];
        assert_eq!(agent_at(&events, now).as_deref(), Some("active"));
        assert_eq!(agent_at(&events, now + 1).as_deref(), Some("later"));
    }

    #[test]
    fn agent_recency_has_inclusive_millisecond_boundaries() {
        let now = 1_800_000_100_000;
        let oldest = [agent_event("edge", now - AGENT_RECENT)];
        assert_eq!(agent_at(&oldest, now).as_deref(), Some("edge"));
        assert_eq!(agent_at(&oldest, now + 1), None);
        let same_time = [agent_event("first", now), agent_event("last", now)];
        assert_eq!(agent_at(&same_time, now).as_deref(), Some("last"));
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

#[cfg(test)]
mod segment_tests;
