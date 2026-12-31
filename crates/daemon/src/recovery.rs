// SPDX-License-Identifier: AGPL-3.0-only
//! Explicit opt-in, local-only shadow observations. No raw input, project guesses or upload.
use crate::{idle::Reading, native::Reply, store::Store};
use anyhow::{Context, Result};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::Deserialize;
use std::path::Path;
use tandem_engine::{
    DAY_MS, Policy, Span, compute,
    recovery::{minimum_extra, scoped_review},
};
use uuid::Uuid;

pub fn invalidate(store: &Store) -> Result<()> {
    store.set_meta("review_epoch", Some(&Uuid::new_v4().to_string()))?;
    Ok(())
}

pub fn consent(store: &Store, on: bool) -> Result<()> {
    invalidate(store)?;
    store.set_meta("recovery", on.then_some("v1"))?;
    store.set_meta("t3_match_state", None)?;
    if !on {
        store.set_meta("machine_diagnostics", None)?;
        store.set_meta("t3_desktop", None)?;
        store.set_meta("t3_scope", None)?;
        store
            .db
            .execute_batch("DELETE FROM recovery; DELETE FROM recovery_hooks;")?;
    }
    Ok(())
}

fn enabled(store: &Store) -> Result<bool> {
    Ok(store.meta("recovery")?.as_deref() == Some("v1")
        && !store.paused()?
        && crate::lock::open_since(store)?.is_none())
}

/// Count outcomes only. Failure of a diagnostic must not abort an ordinary hook.
pub fn hook(store: &Store, now: i64, outcome: &'static str) {
    if enabled(store).unwrap_or(false) {
        let _ = store.db.execute(
            "INSERT INTO recovery_hooks VALUES (?1,?2,1)
            ON CONFLICT(day,outcome) DO UPDATE SET n=n+1",
            params![now.div_euclid(DAY_MS), outcome],
        );
    }
}

/// Bind both endpoints to the same uninterrupted local opt-in. An existing
/// browser/desktop grant, a delayed pre-grant start or a failed read is insufficient.
pub fn machine_epoch(store: &Store, at: i64) -> Option<String> {
    let since: i64 = store.meta("machine_diagnostics").ok()??.parse().ok()?;
    if at < since || !enabled(store).ok()? {
        return None;
    }
    store.meta("review_epoch").ok()?
}

/// Terminal summaries stay in the existing consented, expiring daily counts.
/// A tool failure is not necessarily a failed test or an intervention.
pub fn machine_summary(
    store: &Store,
    source: &str,
    run: &str,
    payload: &serde_json::Value,
    now: i64,
) {
    let summary = &payload["tandem_summary"];
    if !matches!(source, "pi" | "omp" | "opencode" | "kilo" | "cline" | "amp")
        || summary["version"] != 1
    {
        return;
    }
    let Some(epoch) = machine_epoch(store, now) else {
        return;
    };
    if !store
        .db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM machine_turns WHERE turn=?1 AND source=?2
         AND disposition='open' AND diagnostic_epoch=?3)",
            params![run, source, epoch],
            |row| row.get::<_, bool>(0),
        )
        .unwrap_or(false)
    {
        return;
    }
    let record = |label: &str, n: i64| {
        let _ = store.db.execute(
            "INSERT INTO recovery_hooks VALUES (?1,?2,?3)
             ON CONFLICT(day,outcome) DO UPDATE SET n=min(9007199254740991,n+excluded.n)",
            params![now.div_euclid(DAY_MS), format!("{source} {label}"), n],
        );
    };
    if let Some(status @ ("completed" | "failed" | "interrupted" | "unknown")) =
        summary["outcome"].as_str()
    {
        record(&format!("run {status}"), 1);
    }
    for name in ["input_tokens", "output_tokens"] {
        if let Some(n @ 0..=1_000_000_000) = summary[name].as_i64() {
            record(name, n);
        }
    }
    if let Some(tools) = summary["tools"].as_array().filter(|t| t.len() <= 16) {
        for item in tools {
            if let (
                Some(kind @ ("shell" | "read" | "edit" | "other")),
                Some(result @ ("completed" | "failed" | "interrupted" | "unknown")),
                Some(n @ 1..=10_000),
            ) = (
                item["category"].as_str(),
                item["result"].as_str(),
                item["count"].as_i64(),
            ) {
                record(&format!("{kind} tool {result}"), n);
            }
        }
    }
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Probe {
    pub v: u8,
    #[serde(rename = "type")]
    pub action: String,
    kind: String,
    at: i64,
    #[serde(default)]
    finish: Option<Finish>,
    target: Option<crate::panes::Target>,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Finish {
    token: String,
    elapsed_ms: i64,
    active_ms: i64,
    submitted_ms: Option<i64>,
    #[serde(default)]
    link_only: bool,
}

impl Probe {
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let p: Self = serde_json::from_slice(bytes).ok()?;
        (p.v == 1
            && p.action == "recovery"
            && matches!(p.kind.as_str(), "compose" | "reply" | "diff")
            && p.at >= 0)
            .then_some(p)
    }

    pub fn record(&self, store: &Store, reading: Option<Reading>, now: i64) -> Result<Reply> {
        self.record_at(store, reading, now, None)
    }

    pub fn record_at(
        &self,
        store: &Store,
        reading: Option<Reading>,
        now: i64,
        focus: Option<Uuid>,
    ) -> Result<Reply> {
        if !enabled(store)?
            || (focus.is_some()
                && (store.meta("t3_desktop")?.is_none()
                    || store.meta("presence_check")?.as_deref() == Some("off")))
        {
            return Ok(Reply::Skipped("disabled"));
        }
        let Some(r) = reading else {
            return Ok(Reply::Unavailable);
        };
        // The browser establishes a fresh interaction boundary. An older held key
        // in another draft cannot veto it. A current hold still vetoes the sample.
        if !r.recent(2000) || r.lately.is_some_and(|l| l.held) {
            return Ok(Reply::Skipped("idle"));
        }
        let epoch = store
            .meta("review_epoch")?
            .context("missing consent epoch")?;
        let (epoch, kind) = match focus {
            Some(id) => (
                format!("{epoch}:desktop:{id}"),
                format!("desktop-{}", self.kind),
            ),
            None => (epoch, self.kind.clone()),
        };
        if self.target.is_some() && focus.is_none() {
            return Ok(Reply::Skipped("unsupported"));
        }
        let scope = self.target.as_ref().and_then(|target| target.bind(store));
        let identity = scope.as_ref().map(|s| s.identity()).unwrap_or_default();
        let token = store.key(
            "recovery-v1",
            &format!("{epoch}:{kind}:{}:{identity}", self.at),
        );
        let Some(finish) = &self.finish else {
            if self.at > now || now - self.at > 1500 {
                return Ok(Reply::Skipped("stale"));
            }
            return Ok(Reply::Binding(token));
        };
        if !crate::local::same(&finish.token, &token)
            || !(2000..=15000).contains(&finish.elapsed_ms)
            || !(1000..=finish.elapsed_ms).contains(&finish.active_ms)
            || self.at > now
            || now - self.at < finish.elapsed_ms
            || now - self.at - finish.elapsed_ms > if finish.link_only { 20_000 } else { 2000 }
            || finish.submitted_ms.is_some_and(|t| {
                kind != "desktop-compose" || t < self.at + finish.elapsed_ms || t > now
            })
        {
            return Ok(Reply::Skipped("invalid"));
        }
        if finish.link_only {
            let Some(sent) = finish
                .submitted_ms
                .filter(|t| scope.is_some() && now - *t <= 2000)
            else {
                return Ok(Reply::Skipped("invalid"));
            };
            // A link can only annotate the exact earlier receipt. No insert,
            // duration update or extension of retention.
            let changed = store.db.execute(
                "UPDATE pane_scope SET submitted_ms=?2 WHERE id=?1 AND submitted_ms IS NULL
                 AND EXISTS (SELECT 1 FROM recovery WHERE id=?1 AND kind='desktop-compose'
                  AND start_ms=?3 AND end_ms=?4 AND active_ms=?5)",
                params![
                    token,
                    sent,
                    self.at,
                    self.at + finish.elapsed_ms,
                    finish.active_ms
                ],
            )?;
            return Ok(if changed == 1 {
                Reply::Recorded
            } else {
                Reply::Skipped("duplicate")
            });
        }
        // One use per start. The database contains only bounded aggregate durations.
        let added = store.db.execute(
            "INSERT INTO recovery VALUES (?1,?2,?3,?4,?5) ON CONFLICT(id) DO NOTHING",
            params![
                token,
                self.at,
                self.at + finish.elapsed_ms,
                kind,
                finish.active_ms
            ],
        )?;
        if added == 1
            && let Some(binding) = scope
        {
            binding.save(store, &token, &epoch, finish.submitted_ms)?;
        }
        Ok(if added == 1 {
            Reply::Recorded
        } else {
            Reply::Skipped("duplicate")
        })
    }
}

pub fn report(state: &Path, window: Span) -> Result<String> {
    let mut db = Connection::open_with_flags(
        state.join("recorder.sqlite3"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    let tx = db.transaction()?;
    let events = crate::report::load_from(
        &tx,
        "SELECT seq,project,body FROM events WHERE occurred_at_ms < ?1 ORDER BY seq",
        [window.end],
    )?;
    let enabled = tx
        .query_row(
            "SELECT 1 FROM meta WHERE key='recovery' AND value='v1'",
            [],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    let mut claims = Vec::new();
    let mut detail = String::new();
    if enabled {
        use tandem_events::{Payload, payload::Outcome};
        let (mut passed, mut failed, mut unknown) = (0usize, 0usize, 0usize);
        for event in &events {
            if event.envelope.occurred_at_ms >= window.start
                && let Payload::Test(check) | Payload::Build(check) = &event.payload
            {
                match check.outcome {
                    Outcome::Pass => passed += 1,
                    Outcome::Fail => failed += 1,
                    Outcome::Ran => unknown += 1,
                }
            }
        }
        let mut stmt = tx.prepare(
            "SELECT start_ms,end_ms,active_ms,kind FROM recovery WHERE end_ms>?1 AND start_ms<?2",
        )?;
        let mut rows = stmt.query([window.start, window.end])?;
        let mut counts = [0; 7];
        while let Some(row) = rows.next()? {
            let span = Span::new(row.get(0)?, row.get(1)?);
            let active: i64 = row.get(2)?;
            let i = match row.get::<_, String>(3)?.as_str() {
                "compose" => 0,
                "reply" => 1,
                "diff" => 2,
                "desktop-compose" => 3,
                "desktop-reply" => 4,
                "desktop-diff" => 5,
                "desktop-input" => 6,
                _ => continue,
            };
            if let Some(inside) = span.clip(window) {
                // For a straddling claim, assume every possible millisecond outside
                // the selected window was occupied before demanding anything inside.
                let amount = (active - (span.len() - inside.len())).max(0);
                if amount > 0 {
                    claims.push((inside, amount));
                    counts[i] += 1;
                }
            }
        }
        detail = format!(
            "Check reports in this window · {passed} passed, {failed} failed, {unknown} without a result\nT3 web sessions observed in this window · {} draft, {} reply, {} diff segments",
            counts[0], counts[1], counts[2]
        );
        let desktop = if tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM meta WHERE key='t3_desktop')",
            [],
            |r| r.get::<_, bool>(0),
        )? {
            "enabled"
        } else {
            "off"
        };
        detail.push_str(&format!(
            "\nT3 Desktop {desktop} · {} foreground input, {} draft, {} reply, {} diff segments",
            counts[6], counts[3], counts[4], counts[5]
        ));
        let mut hooks=tx.prepare("SELECT outcome,sum(n) FROM recovery_hooks WHERE day BETWEEN ?1 AND ?2 GROUP BY outcome ORDER BY outcome")?;
        let mut rows = hooks.query([
            window.start.div_euclid(DAY_MS),
            (window.end - 1).div_euclid(DAY_MS),
        ])?;
        detail.push_str("\nHook outcomes across intersecting UTC dates (all harnesses)");
        let mut any = false;
        while let Some(row) = rows.next()? {
            any = true;
            detail.push_str(&format!(
                " · {} {}",
                row.get::<_, i64>(1)?,
                row.get::<_, String>(0)?
            ));
        }
        if !any {
            detail.push_str(" · none observed");
        }
    }
    let replay = if enabled {
        crate::panes::replay(&tx, window)?
    } else {
        Default::default()
    };
    tx.commit()?;
    let baseline = compute(&events, &Policy::published_strict(), window.end);
    let v5 = baseline.totals(None, window).credit_ms;
    let review = scoped_review(&events, window.end);
    let occupied: Vec<_> = review.iter().filter_map(|r| r.span.clip(window)).collect();
    let estimate = review.iter().map(|s| s.credit_ms(window)).sum::<i64>();
    let additional =
        minimum_extra(&occupied, &[], &claims).context("inconsistent local activity bounds")?;
    let duration = crate::continuity::duration;
    if enabled {
        detail.push_str(&format!(
            "\nScoped T3 · {} complete bound segments, {} observed submits\nSame-task review-to-draft transitions · {} total, {} with an observed form submit\nSame-pane returns with separate foreground input · {} (already included, no gap added)",
            replay.bound, replay.sends, replay.review_to_draft, replay.with_submit, replay.returns_with_input
        ));
    }
    let status = if enabled { "enabled" } else { "disabled" };
    Ok(format!(
        "Private V6 trial · capture {status} · this device only\nStrict-v5 {}\nV6 scoped review replay {}\nT3 interaction estimate +{}\nV6 private estimate {}\n{detail}\nForeground input alone cannot identify a pane or project. No official hours change.\nThe extra amount assumes the observed gesture sequences indicate work and maximizes overlap with existing time. It cannot establish attention. Server history and other devices are excluded.",
        duration(v5),
        duration(estimate),
        duration(additional),
        duration(estimate + additional)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{atomically, composing::Seconds};
    use serde_json::json;
    const START: i64 = 1_800_000_000_000;
    fn open(store: &Store, r: Reading) -> Probe {
        let mut p =
            Probe::parse(br#"{"v":1,"type":"recovery","kind":"compose","at":1800000000000}"#)
                .unwrap();
        let Reply::Binding(token) = p.record(store, Some(r), START).unwrap() else {
            panic!("missing binding")
        };
        p.finish = Some(Finish {
            token,
            elapsed_ms: 6000,
            active_ms: 4000,
            submitted_ms: None,
            link_only: false,
        });
        p
    }
    fn recent() -> Reading {
        Reading {
            idle_ms: 10,
            proves_input: true,
            lately: None,
        }
    }
    #[test]
    fn foreground_silence_is_not_work_even_between_matched_panes() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path(), dir.path()).unwrap();
        consent(&s, true).unwrap();
        // The recorder's ..xx.x...xx. example has 2.5 seconds of
        // estimated input spread across 8.95 seconds. Neither the pauses
        // nor a context allowance can be added a second time.
        s.db.execute_batch("
            INSERT INTO recovery VALUES ('a',2000,7000,'desktop-reply',3000),
              ('b',25000,30000,'desktop-reply',3000),
              ('input',12050,21000,'desktop-input',2500);
            INSERT INTO input_scope VALUES ('input','e');
            INSERT INTO pane_scope VALUES ('a','p','c','t','e','s',NULL), ('b','p','c','t','e','s',NULL);
        ").unwrap();
        let read = |end| report(dir.path(), Span::new(0, end)).unwrap();
        let complete = read(30000);
        assert!(complete.contains("Same-pane returns with separate foreground input · 1"));
        assert!(complete.contains("V6 private estimate 0h 00m 08.500s"));
        assert!(read(25001).contains("Same-pane returns with separate foreground input · 0"));
        s.db.execute("UPDATE input_scope SET epoch='other'", [])
            .unwrap();
        let interrupted = read(30000);
        assert!(interrupted.contains("Same-pane returns with separate foreground input · 0"));
        assert!(interrupted.contains("V6 private estimate 0h 00m 08.500s"));
    }
    #[test]
    fn selected_pane_binds_across_two_messages_and_revokes_without_upload() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let store = Store::open(&home.join("state"), &home).unwrap();
        let root = home.join("app");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        let p = store.add_project(&root).unwrap();
        let dir = home.join(".t3/userdata");
        std::fs::create_dir_all(&dir).unwrap();
        let environment = Uuid::new_v4();
        std::fs::write(dir.join("environment-id"), environment.to_string()).unwrap();
        let db = Connection::open(dir.join("statev2.sqlite")).unwrap();
        db.execute_batch("CREATE TABLE projection_projects(project_id,workspace_root,deleted_at,archived_at);
          CREATE TABLE orchestration_v2_projection_threads(thread_id,project_id,payload_json,archived_at,deleted_at);").unwrap();
        db.execute(
            "INSERT INTO projection_projects VALUES(1,?1,NULL,NULL)",
            [root.to_str()],
        )
        .unwrap();
        let id = "thread:workflow:ab123456789abcde";
        db.execute("INSERT INTO orchestration_v2_projection_threads VALUES(?1,1,'{\"worktreePath\":null}',NULL,NULL)",[id]).unwrap();
        consent(&store, true).unwrap();
        crate::desktop::allow(&store).unwrap();
        store.set_meta("t3_scope", Some("on")).unwrap();
        let focus = Some(Uuid::new_v4());
        let mut request = json!({"v":1,"type":"recovery","kind":"compose","at":START,"target":{"environment":environment,"thread":id,"subject":Uuid::new_v4()}});
        let record = |request: &serde_json::Value, now| {
            atomically(&store, || {
                Probe::parse(&serde_json::to_vec(request)?)
                    .unwrap()
                    .record_at(&store, Some(recent()), now, focus)
            })
            .unwrap()
        };
        let Reply::Binding(key) = record(&request, START) else {
            panic!()
        };
        request["finish"] = json!({"token":key,"elapsed_ms":4600,"active_ms":3900});
        assert_eq!(record(&request, START + 4700), Reply::Recorded);
        request["finish"]["link_only"] = json!(true);
        request["finish"]["submitted_ms"] = json!(START + 22500);
        request["target"]["environment"] = json!(Uuid::new_v4());
        assert_eq!(record(&request, START + 22510), Reply::Skipped("invalid"));
        request["target"]["environment"] = json!(environment);
        assert_eq!(record(&request, START + 22510), Reply::Recorded);
        assert_eq!(record(&request, START + 22520), Reply::Skipped("duplicate"));
        assert_eq!(
            store
                .db
                .query_row("SELECT sum(active_ms) FROM recovery", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            3900
        );
        let (project, task, send): (String, String, i64) = store
            .db
            .query_row(
                "SELECT project,task,submitted_ms FROM pane_scope",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(project, p.id);
        assert_eq!(task, store.key("t3-thread", &format!("{environment}:{id}")));
        assert_eq!(send, START + 22500);
        let health = |now| crate::desktop::health(&store, now).unwrap();
        assert!(health(START + 22500).contains("1 matched"));
        assert!(!health(START + 905000).contains("1 matched"));
        // Historical activity can be visible after a remap, never a current match.
        invalidate(&store).unwrap();
        assert!(health(START + 22500).contains("1 draft, 0 reply, 0 diff · no current match"));
        consent(&store, false).unwrap();
        for table in [
            "pane_scope",
            "input_scope",
            "recovery",
            "events",
            "paused_work",
        ] {
            assert_eq!(
                store
                    .db
                    .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                        .get::<_, i64>(0))
                    .unwrap(),
                0
            );
        }
        assert!(store.meta("t3_match_state").unwrap().is_none());
    }

    #[test]
    fn independent_draft_survives_old_hold_but_rejects_current_hold_and_replay() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path(), dir.path()).unwrap();
        consent(&s, true).unwrap();
        let mut secs = Seconds::default();
        for _ in 0..120 {
            secs.push(true);
        }
        let held = Reading {
            lately: secs.lately(),
            ..recent()
        };
        for _ in 0..21 {
            secs.push(false);
        }
        for i in 0..60 {
            secs.push(i % 5 < 3);
        }
        let new = Reading {
            lately: secs.lately(),
            ..recent()
        };
        assert_eq!(new.lately.unwrap().typing, 0);
        let p = open(&s, new);
        let send = |r| p.record(&s, Some(r), START + 6000).unwrap();
        assert_eq!(send(held), Reply::Skipped("idle"));
        assert_eq!(send(new), Reply::Recorded);
        assert_eq!(send(new), Reply::Skipped("duplicate"));
        let report = report(dir.path(), Span::new(START, START + 6001)).unwrap();
        assert!(report.contains("T3 interaction estimate +0h 00m 04.000s"));
        assert_eq!(
            s.db.query_row("SELECT count(*) FROM events", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
    #[test]
    fn consent_pause_remap_and_stale_samples_fail_closed() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path(), dir.path()).unwrap();
        consent(&s, true).unwrap();
        let send = |p: &Probe| p.record(&s, Some(recent()), START + 6000).unwrap();
        let p = open(&s, recent());
        s.set_meta("paused", Some("yes")).unwrap();
        assert_eq!(send(&p), Reply::Skipped("disabled"));
        s.set_meta("paused", None).unwrap();
        assert_eq!(send(&p), Reply::Skipped("invalid"));
        let p = open(&s, recent());
        s.add_project(dir.path()).unwrap();
        assert_eq!(send(&p), Reply::Skipped("invalid"));
        let mut p = open(&s, recent());
        invalidate(&s).unwrap();
        assert_eq!(send(&p), Reply::Skipped("invalid"));
        p = open(&s, recent());
        assert_eq!(
            p.record(&s, Some(recent()), START + 9000).unwrap(),
            Reply::Skipped("invalid")
        );
        assert_eq!(
            p.record(&s, None, START + 6000).unwrap(),
            Reply::Unavailable
        );
        p.finish.as_mut().unwrap().active_ms = 7000;
        assert_eq!(send(&p), Reply::Skipped("invalid"));
        assert_eq!(send(&open(&s, recent())), Reply::Recorded);
        hook(&s, START, "unresolved");
        atomically(&s, || consent(&s, false)).unwrap();
        assert_eq!(send(&p), Reply::Skipped("disabled"));
        for table in ["recovery", "recovery_hooks"] {
            assert_eq!(
                s.db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                0
            );
        }
    }
    #[test]
    fn desktop_pane_needs_continuous_focus_and_cannot_redeem_web_tokens() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path(), dir.path()).unwrap();
        consent(&s, true).unwrap();
        crate::desktop::allow(&s).unwrap();
        let mut p = open(&s, recent());
        let id = Uuid::new_v4();
        let finish = p.finish.take().unwrap();
        let send = |p: &Probe, focus| {
            p.record_at(&s, Some(recent()), START + 6000, focus)
                .unwrap()
        };
        let Reply::Binding(token) = p.record_at(&s, Some(recent()), START, Some(id)).unwrap()
        else {
            panic!()
        };
        p.finish = Some(finish);
        assert_eq!(send(&p, Some(id)), Reply::Skipped("invalid"));
        p.finish.as_mut().unwrap().token = token;
        assert_eq!(send(&p, None), Reply::Skipped("invalid"));
        assert_eq!(send(&p, Some(Uuid::new_v4())), Reply::Skipped("invalid"));
        assert_eq!(send(&p, Some(id)), Reply::Recorded);
        assert_eq!(send(&p, Some(id)), Reply::Skipped("duplicate"));
        let text = report(dir.path(), Span::new(START, START + 6001)).unwrap();
        assert!(text.contains("0 foreground input, 1 draft"));
        assert_eq!(
            s.db.query_row("SELECT count(*) FROM events", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn no_free_form_data() {
        let mut value = json!({"v":1,"type":"recovery","kind":"reply","at":START});
        assert!(Probe::parse(value.to_string().as_bytes()).is_some());
        value["text"] = json!("forbidden");
        assert!(Probe::parse(value.to_string().as_bytes()).is_none());
    }
}
