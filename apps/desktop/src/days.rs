// SPDX-License-Identifier: AGPL-3.0-only
//! Sums and slices of the month the recorder remembers.

use crate::recorder::{Agent, Clock, Day, HOUR, History, Kind, Session};
use std::ops::Range;

fn len(r: &Range<i64>) -> i64 {
    (r.end - r.start).max(0)
}

/// The part of a session inside `during`, with its times added up again. Agents keep their share of the whole.
fn part(s: &Session, during: &Range<i64>) -> Option<Session> {
    if s.at.start >= during.end || s.at.end <= during.start {
        return None;
    }
    if s.at.start >= during.start && s.at.end <= during.end {
        return Some(s.clone());
    }
    let mut cut = s.clone();
    cut.at = s.at.start.max(during.start)..s.at.end.min(during.end);
    for p in &mut cut.pieces {
        p.at = p.at.start.max(cut.at.start)..p.at.end.min(cut.at.end);
    }
    cut.pieces.retain(|p| len(&p.at) > 0);
    let sum = |kind| -> i64 {
        let of_kind = cut.pieces.iter().filter(|p| p.kind == kind);
        of_kind.map(|p| len(&p.at)).sum()
    };
    cut.clock = Clock {
        you: sum(Kind::You),
        tandem: sum(Kind::Tandem),
        alone: sum(Kind::Alone),
    };
    let before = (s.clock.tandem + s.clock.alone).max(1);
    let after = cut.clock.tandem + cut.clock.alone;
    for a in &mut cut.agents {
        a.ran = a.ran * after / before;
        a.with_you = (a.with_you * after / before).min(a.ran);
    }
    (!cut.pieces.is_empty()).then_some(cut)
}

/// Sessions that touch these days, newest first, cut at their edges.
pub fn sessions(h: &History, days: &[Day]) -> Vec<Session> {
    let (Some(first), Some(last)) = (days.first(), days.last()) else {
        return Vec::new();
    };
    let during = first.at.start..last.at.end;
    h.sessions.iter().filter_map(|s| part(s, &during)).collect()
}

/// Seven days, newest block ending today. `back` counts blocks.
pub fn week(days: &[Day], back: usize) -> &[Day] {
    let end = days.len().saturating_sub(back * 7);
    &days[end.saturating_sub(7)..end]
}

pub fn total(days: &[Day]) -> Clock {
    days.iter().map(|d| d.clock).sum()
}

pub fn projects(sessions: &[Session]) -> Vec<(String, i64)> {
    let mut out: Vec<(String, i64)> = Vec::new();
    for s in sessions.iter().filter(|s| s.clock.counted() > 0) {
        match out.iter_mut().find(|(name, _)| *name == s.project) {
            Some((_, sum)) => *sum += s.clock.counted(),
            None => out.push((s.project.clone(), s.clock.counted())),
        }
    }
    out.sort_by_key(|(_, counted)| std::cmp::Reverse(*counted));
    out
}

pub fn agents(sessions: &[Session]) -> Vec<Agent> {
    let mut out: Vec<Agent> = Vec::new();
    for a in sessions.iter().flat_map(|s| &s.agents) {
        match out.iter_mut().find(|o| o.source == a.source) {
            Some(sum) => {
                sum.ran += a.ran;
                sum.with_you += a.with_you;
            }
            None => out.push(a.clone()),
        }
    }
    out.retain(|a| a.ran > 0);
    out.sort_by_key(|a| std::cmp::Reverse(a.ran));
    out
}

/// The hours a day's chart shows, and how far apart its lines are: the work and an hour around it, at least eight.
pub fn hours(day: &Range<i64>, work: impl Iterator<Item = Range<i64>>) -> (Range<i64>, i64) {
    let all = (len(day) + HOUR - 1) / HOUR;
    let (first, last) = work.fold((i64::MAX, i64::MIN), |(a, b), r| {
        (a.min(r.start), b.max(r.end))
    });
    let (mut from, mut to) = match first < last {
        true => (
            ((first - day.start) / HOUR - 1).max(0),
            ((last - day.start + HOUR - 1) / HOUR + 1).min(all),
        ),
        false => (9, 17),
    };
    while to - from < 8 {
        if to < all { to += 1 } else { from -= 1 }
    }
    let step = match to - from {
        ..=8 => 2,
        9..=15 => 3,
        _ => 4,
    };
    while (to - from) % step != 0 {
        if to < all {
            to += 1
        } else if from > 0 {
            from -= 1
        } else {
            break;
        }
    }
    (day.start + from * HOUR..day.start + to * HOUR, step * HOUR)
}

/// The hours all of these days are drawn on, counted from midnight, so an hour is in one place all the way down the
/// page. Now is always among them.
pub fn shared_hours(days: &[Day], sessions: &[Session], now: Option<i64>) -> (Range<i64>, i64) {
    let work = days.iter().flat_map(|d| {
        let of_day = sessions.iter().filter_map(|s| part(s, &d.at));
        let ahead = now.filter(|n| d.at.contains(n)).map(|n| n..n + HOUR);
        let all = of_day.map(|s| s.at).chain(ahead);
        all.map(|r| r.start - d.at.start..r.end - d.at.start)
    });
    hours(&(0..24 * HOUR), work)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recorder::Piece;

    fn session(at: Range<i64>, kind: Kind) -> Session {
        let long = len(&at);
        let mut clock = Clock::default();
        match kind {
            Kind::You => clock.you = long,
            Kind::Tandem => clock.tandem = long,
            Kind::Alone => clock.alone = long,
        }
        Session {
            pieces: vec![Piece {
                at: at.clone(),
                kind,
            }],
            agents: vec![Agent {
                source: "codex".into(),
                with_you: clock.tandem,
                ran: clock.tandem + clock.alone,
            }],
            at,
            project: "kite".into(),
            clock,
        }
    }

    #[test]
    fn a_session_over_midnight_is_shared_between_the_days() {
        let s = session(20..30, Kind::Tandem);
        let (before, after) = (part(&s, &(0..24)).unwrap(), part(&s, &(24..48)).unwrap());
        assert_eq!((before.clock.tandem, after.clock.tandem), (4, 6));
        assert_eq!((before.agents[0].ran, after.agents[0].with_you), (4, 6));
        assert!(part(&s, &(48..72)).is_none());
    }

    #[test]
    fn weeks_count_back_from_today_and_the_oldest_may_be_short() {
        let days: Vec<Day> = (0..31)
            .map(|i| Day {
                at: i..i + 1,
                clock: Clock::default(),
            })
            .collect();
        let edges = |back| {
            let w = week(&days, back);
            (w.first().map(|d| d.at.start), w.len())
        };
        assert_eq!(edges(0), (Some(24), 7));
        assert_eq!(edges(4), (Some(0), 3));
        assert_eq!(edges(5), (None, 0));
    }

    #[test]
    fn a_chart_always_has_whole_steps_and_at_least_eight_hours() {
        let day = 0..24 * HOUR;
        let of = |a: i64, b: i64| {
            let (shown, step) = hours(&day, std::iter::once(a * HOUR..b * HOUR));
            assert_eq!(len(&shown) % step, 0);
            assert!(shown.start >= 0 && shown.end <= day.end);
            (shown.start / HOUR, shown.end / HOUR, step / HOUR)
        };
        assert_eq!(of(10, 12), (9, 17, 2));
        assert_eq!(of(22, 24), (16, 24, 2));
        assert_eq!(of(0, 24), (0, 24, 4));
        assert_eq!(of(9, 20), (8, 23, 3));
    }

    #[test]
    fn every_day_of_the_diary_is_drawn_on_the_same_hours() {
        let day = |i: i64| Day {
            at: i * 24 * HOUR..(i + 1) * 24 * HOUR,
            clock: Clock::default(),
        };
        let days = [day(0), day(1)];
        let work = [
            session(34 * HOUR..36 * HOUR, Kind::You),
            session(13 * HOUR..15 * HOUR, Kind::Alone),
        ];
        let of = |work: &[Session], now| {
            let (shown, step) = shared_hours(&days, work, now);
            assert_eq!(len(&shown) % step, 0);
            (shown.start / HOUR, shown.end / HOUR)
        };
        assert_eq!(of(&work, None), (9, 17));
        assert_eq!(of(&work, Some(44 * HOUR)), (9, 24));
        assert_eq!(of(&[], None), (9, 17));
    }
}
