// SPDX-License-Identifier: AGPL-3.0-only
//! Local-only T3 Desktop trial. No project, window title, or human event is created.
use crate::{front::Front, store::Store};
use anyhow::Result;
use rusqlite::{OptionalExtension, params};
use uuid::Uuid;

pub fn allow(store: &Store) -> Result<()> {
    let key = store
        .meta("t3_desktop")?
        .unwrap_or_else(|| Uuid::new_v4().to_string());
    let port = store
        .meta("port")?
        .and_then(|v| v.parse::<u16>().ok())
        .unwrap_or(crate::local::DEFAULT_PORT);
    // A separate revocable capability. Never put an admin or editor key in a frontend.
    crate::write_private(&store.state.join("t3.code"), &format!("{port}:{key}"))?;
    store.set_meta("t3_desktop", Some(&key))?;
    Ok(())
}

pub(crate) fn epoch(store: &Store) -> Result<Option<String>> {
    Ok(store
        .db
        .prepare_cached(
            "SELECT value FROM meta WHERE key='review_epoch'
             AND EXISTS (SELECT 1 FROM meta WHERE key='t3_desktop')
             AND EXISTS (SELECT 1 FROM meta WHERE key='recovery' AND value='v1')
             AND NOT EXISTS (SELECT 1 FROM meta WHERE key IN ('paused','locked_since')
                 OR (key='presence_check' AND value='off'))",
        )?
        .query_row([], |r| r.get(0))
        .optional()?)
}

/// A connection may be just a capability probe. Count completed receipts
/// separately and never advertise a match from an earlier permission epoch.
pub fn health(store: &Store, now: i64) -> Result<String> {
    let current = epoch(store)?;
    let scoped = store.meta("t3_scope")?.as_deref() == Some("on");
    let (draft,reply,diff,bound): (i64,i64,i64,i64) = store.db.query_row(
        "SELECT count(*) FILTER (WHERE kind='desktop-compose'),
                count(*) FILTER (WHERE kind='desktop-reply'),
                count(*) FILTER (WHERE kind='desktop-diff'),
                count(*) FILTER (WHERE instr(s.epoch,?3 || ':desktop:')=1)
         FROM recovery r LEFT JOIN pane_scope s ON s.id=r.id
         WHERE r.end_ms > ?1 AND r.end_ms <= ?2 AND r.kind IN ('desktop-compose','desktop-reply','desktop-diff')",
        params![now - 900_000,now,current],
        |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))
    )?;
    let state = if !scoped {
        "task matching off".into()
    } else if current.is_none() {
        "task matching suspended".into()
    } else if bound > 0 {
        format!("{bound} matched since the last reset")
    } else if draft + reply + diff > 0 {
        "no current match · check the selected thread and tracked checkout".into()
    } else {
        "waiting for a complete interaction".into()
    };
    Ok(format!(
        "last 15 min · {draft} draft, {reply} reply, {diff} diff · {state}"
    ))
}

#[derive(Default)]
pub struct Tracker {
    front: Option<Front>,
    burst: Burst,
    pub pane_seen: Option<std::time::Instant>,
    last_result: Option<(std::time::Instant, &'static str)>,
    had_input_source: bool,
}

impl Tracker {
    pub fn focus(&self) -> Option<Uuid> {
        self.front.as_ref()?.t3_focus().ok()?
    }

    // Only the latest outcome in memory. A binding alone has no duration.
    pub fn note(&mut self, reply: &crate::native::Reply) {
        use crate::native::Reply;
        let message = match reply {
            Reply::Recorded => "interaction recorded",
            Reply::Skipped("foreground") => "foreground unconfirmed",
            Reply::Skipped("idle") => "no recent independent input or sustained hold",
            Reply::Skipped("stale" | "invalid") => "expired or changed interaction",
            Reply::Unavailable => "input source unavailable",
            _ => return,
        };
        self.last_result = Some((std::time::Instant::now(), message));
    }

    pub fn status(&self) -> String {
        let foreground = match self.front.as_ref().map(Front::t3_focus) {
            Some(Ok(Some(_))) => "T3 in front",
            Some(Ok(None)) => "monitoring, T3 not in front",
            _ => "waiting for supported foreground reports",
        };
        let pane = if self
            .pane_seen
            .is_some_and(|at| at.elapsed().as_secs() < 900)
        {
            "pane connection seen within 15 min"
        } else {
            "no recent pane connection"
        };
        if let Some((when, message)) = self.last_result
            && when.elapsed().as_secs() < 900
        {
            return format!("{foreground}, {pane}, last result within 15 min · {message}");
        }
        format!("{foreground}, {pane}")
    }

    pub fn tick(&mut self, store: &Store, input: Option<bool>, now: i64) -> Result<()> {
        let Some(epoch) = epoch(store)? else {
            *self = Self::default();
            return Ok(());
        };
        if self.had_input_source
            && (input.is_none()
                || (self.burst.last > 0 && !(750..1750).contains(&(now - self.burst.last))))
        {
            crate::recovery::invalidate(store)?;
            self.burst = Burst::default();
        }
        self.had_input_source = input.is_some();
        if self.front.is_none() {
            self.front = Front::open().ok();
        }
        let Some(front) = &self.front else {
            return Ok(());
        };
        let Ok(focus) = front.t3_focus() else {
            *self = Self::default();
            return Ok(());
        };
        let Some((focus, input)) = focus.zip(input) else {
            self.burst = Burst::default();
            return Ok(());
        };
        if let Some(sample) = self.burst.step(&epoch, focus, now, input) {
            crate::atomically(store, || sample.save(store, &epoch))?;
        }
        Ok(())
    }
}

struct Sample {
    from: i64,
    to: i64,
    active: i64,
    focus: Uuid,
}

impl Sample {
    fn save(self, store: &Store, expected: &str) -> Result<()> {
        // Recheck after obtaining the write lock. Never recreate data after revocation.
        if epoch(store)?.as_deref() == Some(expected) {
            let id = store.key("t3-input-v1", &self.from.to_string());
            let inserted=store.db.execute(
                "INSERT INTO recovery VALUES (?1,?2,?3,'desktop-input',?4) ON CONFLICT(id) DO NOTHING",
                params![id,self.from,self.to,self.active],
            )?;
            if inserted == 1 && store.meta("t3_scope")?.is_some() {
                store.db.execute(
                    "INSERT INTO input_scope VALUES(?1,?2)",
                    params![id, format!("{expected}:desktop:{}", self.focus)],
                )?;
            }
        }
        Ok(())
    }
}

/// Each sample describes the preceding second. Discard the boundary second. Require
/// distinct, irregular bursts and a release before writing any estimate. No idle fill.
#[derive(Default)]
struct Burst {
    scope: Option<(String, Uuid)>,
    last: i64,
    active: Vec<i64>,
    released: bool,
}

impl Burst {
    fn step(&mut self, epoch: &str, focus: Uuid, now: i64, input: bool) -> Option<Sample> {
        if !self
            .scope
            .as_ref()
            .is_some_and(|(e, f)| e == epoch && *f == focus)
            || !(950..=1300).contains(&(now - self.last))
        {
            *self = Self {
                scope: Some((epoch.to_owned(), focus)),
                last: now,
                ..Default::default()
            };
            return None;
        }
        self.last = now;
        if self
            .active
            .first()
            .is_some_and(|first| now - first > 15_000)
            || self.active.last().is_some_and(|last| now - last > 5_000)
        {
            self.active.clear();
            self.released = false;
        }
        if input {
            if self.released {
                self.active.push(now);
            }
            return None;
        }
        self.released = true;
        let ticks = &self.active;
        let mut starts = ticks
            .windows(2)
            .filter(|p| p[1] - p[0] > 1500)
            .map(|p| p[1]);
        let first = *ticks.first()?;
        let second = starts.next()?;
        let third = starts.next()?;
        let last = *ticks.last()?;
        let varied = ((third - second) - (second - first)).abs() >= 800;
        let count = ticks.len() as i64;
        self.active.clear();
        // A sparse run of three single nudges is insufficient. Charge at most
        // half a second per occupied sample, never the silence between samples.
        (varied && count >= 4).then_some(Sample {
            from: first - 950,
            to: last,
            active: count * 500,
            focus,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recovery;
    use tandem_engine::Span;

    #[test]
    fn a_handshake_does_not_imply_a_recorded_interval() {
        let mut t = Tracker {
            pane_seen: Some(std::time::Instant::now()),
            ..Default::default()
        };
        t.note(&crate::native::Reply::Binding("unused".into()));
        assert!(!t.status().contains("recorded"));
        t.note(&crate::native::Reply::Skipped("foreground"));
        assert!(t.status().contains("foreground unconfirmed"));
        t.note(&crate::native::Reply::Recorded);
        assert!(t.status().contains("interaction recorded"));
        t.last_result.as_mut().unwrap().0 -= std::time::Duration::from_secs(901);
        assert!(!t.status().contains("interaction recorded"));
    }

    fn play(pattern: &str, change: &str) -> Vec<Sample> {
        let mut b = Burst::default();
        let mut id = Uuid::new_v4();
        let mut epoch = "one";
        let mut now = 10_000;
        pattern
            .bytes()
            .enumerate()
            .filter_map(|(i, value)| {
                if i == 6 {
                    match change {
                        "focus" => id = Uuid::new_v4(),
                        "epoch" => epoch = "two",
                        "suspend" => now += 10_000,
                        "back" => now -= 1000,
                        _ => {}
                    }
                }
                now += 1000;
                b.step(epoch, id, now, value == b'x')
            })
            .collect()
    }

    #[test]
    fn separated_bursts_only_and_no_time_across_interruptions() {
        for pattern in [
            "..........",
            "..x.....",
            "..xxxxxxxxxxxxxxxx..",
            "..xx..xx..xx..",
            "..x.x..x..",
            "..xx.x......xx.",
        ] {
            assert!(play(pattern, "").is_empty());
        }
        for change in ["focus", "epoch", "suspend", "back"] {
            assert!(play("..xx.x...xx.", change).is_empty());
        }
        let [s] = &play("..xx.x...xx.", "")[..] else {
            panic!()
        };
        assert_eq!((s.active, s.from, s.to), (2500, 12050, 21000));
    }

    #[test]
    fn private_only_recheck_consent_and_do_not_stack_with_pane() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path(), dir.path()).unwrap();
        recovery::consent(&s, true).unwrap();
        assert!(epoch(&s).unwrap().is_none());
        allow(&s).unwrap();
        let start = epoch(&s).unwrap().unwrap();
        let save = || {
            play("..xx.x...xx.", "")
                .pop()
                .unwrap()
                .save(&s, &start)
                .unwrap()
        };
        save();
        save();
        s.db.execute(
            "INSERT INTO recovery VALUES ('pane',12050,21000,'desktop-reply',4000)",
            [],
        )
        .unwrap();
        let report = recovery::report(dir.path(), Span::new(0, 22000)).unwrap();
        assert!(report.contains("1 foreground input, 0 draft, 1 reply"));
        assert!(report.contains("T3 interaction estimate +0h 00m 04.000s"));
        assert_eq!(
            s.db.query_row("SELECT count(*) FROM events", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
        for (key, value) in [
            ("locked_since", "1"),
            ("paused", "1"),
            ("presence_check", "off"),
        ] {
            s.set_meta(key, Some(value)).unwrap();
            assert!(epoch(&s).unwrap().is_none());
            s.set_meta(key, None).unwrap();
        }
        let previous = s.meta("t3_desktop").unwrap();
        recovery::consent(&s, false).unwrap();
        save();
        assert!(s.meta("t3_desktop").unwrap().is_none());
        recovery::consent(&s, true).unwrap();
        allow(&s).unwrap();
        assert_ne!(previous, s.meta("t3_desktop").unwrap());
        save();
        assert_eq!(
            s.db.query_row("SELECT count(*) FROM recovery", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
}
