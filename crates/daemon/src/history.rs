// SPDX-License-Identifier: AGPL-3.0-only
//! The days and sittings this computer still remembers, as JSON for `tandem history`. The desktop app draws them.
//! The rules are the ones the widget uses, so a day here always equals the same day there.

use crate::report;
use crate::store::{DAY_MS, Store};
use crate::widget::{self, Kind, Segment};
use anyhow::Result;
use chrono::{Days, Local, TimeZone};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tandem_engine::{Ledger, Policy, Span, compute, union};
use uuid::Uuid;

pub fn state(store: &Store, now: i64, days: u64) -> Result<Value> {
    let windows = local_days(now, days);
    let window = Span::new(
        windows.first().map_or(now, |d| d.start),
        windows.last().map_or(now, |d| d.end),
    );
    // From a day earlier, so time that began before the first midnight is joined up correctly.
    let events = report::load(
        store,
        "SELECT seq, project, body FROM events WHERE occurred_at_ms >= ?1 ORDER BY seq",
        [window.start - DAY_MS],
    )?;
    let ledger = compute(&events, &Policy::published_strict(), now);
    let days: Vec<Value> = windows
        .iter()
        .map(|&day| {
            let clock = widget::clock(&ledger, day);
            json!({
                "start_ms": day.start,
                "end_ms": day.end,
                "counted_ms": clock.you + clock.with_agent,
                "with_agent_ms": clock.with_agent,
                "agent_alone_ms": clock.agent_alone,
            })
        })
        .collect();
    let mut names = BTreeMap::new();
    let mut sessions = Vec::new();
    for s in sittings(&widget::segments(&ledger, window)) {
        let name = match names.entry(s.project) {
            std::collections::btree_map::Entry::Occupied(known) => known.into_mut(),
            std::collections::btree_map::Entry::Vacant(new) => {
                new.insert(report::project_name(store, s.project)?)
            }
        };
        let sum = |kind| -> i64 {
            let of_kind = s.pieces.iter().filter(|p| p.kind == kind);
            of_kind.map(|p| p.span.len()).sum()
        };
        let shared = sum(Kind::WithAgent);
        sessions.push(json!({
            "start_ms": s.span.start,
            "end_ms": s.span.end,
            "project": name,
            "agents": agents(&ledger, &s),
            "counted_ms": sum(Kind::You) + shared,
            "with_agent_ms": shared,
            "agent_alone_ms": sum(Kind::AgentAlone),
            "pieces": s.pieces.iter().map(|p| json!([p.span.start, p.span.end, p.kind.name()])).collect::<Vec<_>>(),
        }));
    }
    let on = |key, unset| -> Result<bool> {
        Ok(store.meta(key)?.map_or(unset, |setting| setting == "on"))
    };
    Ok(json!({
        "v": 1,
        "now_ms": now,
        "days": days,
        "sessions": sessions,
        "settings": {
            "auto_connect": on("auto_connect", false)?,
            "auto_update": crate::update::enabled(store)?,
            "repo_links": on("repo_links", true)?,
            "window_check": on("window_check", false)?,
        },
        "policy": ledger.policy_id,
    }))
}

/// The last `count` days on this computer's clock, oldest first. Today is last and runs to its midnight.
fn local_days(now: i64, count: u64) -> Vec<Span> {
    let today = widget::local_day(now);
    let Some(date) = Local.timestamp_millis_opt(now).single() else {
        return vec![today];
    };
    let date = date.date_naive();
    let midnight = |back: u64| {
        let day = date
            .checked_sub_days(Days::new(back))?
            .and_hms_opt(0, 0, 0)?;
        Some(
            Local
                .from_local_datetime(&day)
                .earliest()?
                .timestamp_millis(),
        )
    };
    let mut days = vec![today];
    for back in 1..count.max(1) {
        // A day with no midnight of its own, where clocks jump over it, joins the one before.
        if let Some(start) = midnight(back) {
            let end = days.last().map_or(today.start, |d| d.start);
            days.push(Span::new(start, end));
        }
    }
    days.reverse();
    days
}

struct Sitting {
    project: Uuid,
    span: Span,
    pieces: Vec<Segment>,
}

/// Pieces of one project no more than ten minutes apart read as one sitting, as on the dashboard. Newest first.
fn sittings(segments: &[Segment]) -> Vec<Sitting> {
    let mut out: Vec<Sitting> = Vec::new();
    let mut open: BTreeMap<Uuid, usize> = BTreeMap::new();
    for &piece in segments {
        match open.get(&piece.project).map(|&i| &mut out[i]) {
            Some(s) if piece.span.start - s.span.end <= widget::SITTING_GAP => {
                s.span.end = s.span.end.max(piece.span.end);
                s.pieces.push(piece);
            }
            _ => {
                open.insert(piece.project, out.len());
                out.push(Sitting {
                    project: piece.project,
                    span: piece.span,
                    pieces: vec![piece],
                });
            }
        }
    }
    out.sort_by_key(|s| std::cmp::Reverse(s.span.start));
    out
}

/// The agents that ran for this project during the sitting, and how much of each one's time was with the person.
fn agents(ledger: &Ledger, s: &Sitting) -> Vec<Value> {
    let mut ran: BTreeMap<&str, Vec<Span>> = BTreeMap::new();
    for run in ledger.runs.iter().filter(|r| r.project == s.project) {
        let during = run.active.iter().filter_map(|a| a.clip(s.span));
        ran.entry(&run.source).or_default().extend(during);
    }
    ran.retain(|_, spans| !spans.is_empty());
    ran.into_iter()
        .map(|(source, spans)| {
            let spans = union(spans);
            let along = |kind| -> i64 {
                s.pieces
                    .iter()
                    .filter(|p| p.kind == kind)
                    .flat_map(|p| spans.iter().filter_map(|a| a.clip(p.span)))
                    .map(|shared| shared.len())
                    .sum()
            };
            let with_you = along(Kind::WithAgent);
            json!({
                "source": source,
                "with_you_ms": with_you,
                "ran_ms": with_you + along(Kind::AgentAlone),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_run_from_midnight_to_midnight_without_gaps() {
        let now = 1_800_000_000_000;
        let days = local_days(now, 31);
        assert_eq!(days.len(), 31);
        assert!(days.windows(2).all(|d| d[0].end == d[1].start));
        let today = days.last().unwrap();
        assert!(today.start <= now && now < today.end);
        assert_eq!(local_days(now, 1), [*today]);
    }

    #[test]
    fn a_sitting_belongs_to_one_project_and_ends_after_ten_quiet_minutes() {
        let m = 60_000;
        let piece = |project, a: i64, b: i64, kind| Segment {
            span: Span::new(a * m, b * m),
            project: Uuid::from_u128(project),
            kind,
        };
        let found = sittings(&[
            piece(1, 0, 10, Kind::You),
            piece(2, 5, 8, Kind::You),
            piece(1, 20, 30, Kind::WithAgent),
            piece(1, 41, 50, Kind::AgentAlone),
        ]);
        let shape: Vec<_> = found
            .iter()
            .map(|s| {
                let minutes = (s.span.start / m, s.span.end / m);
                (s.project.as_u128(), minutes, s.pieces.len())
            })
            .collect();
        assert_eq!(shape, [(1, (41, 50), 1), (2, (5, 8), 1), (1, (0, 30), 2)]);
    }
}
