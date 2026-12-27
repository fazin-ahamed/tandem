// SPDX-License-Identifier: AGPL-3.0-only
//! Local plugin acknowledgements. Every operation runs in the hook's single
//! IMMEDIATE transaction. Shadow endpoints never enter events or paused_work.
use super::{Reading, Store, from_subagent, open_run, task_id, text, turn_id};
use anyhow::Result;
use rusqlite::{OptionalExtension, params};
use serde_json::Value;
use uuid::Uuid;

#[cfg(test)]
mod tests;

pub(super) const FRESH_MS: i64 = 15_000;
const GLOBAL_PENDING: i64 = 512;
const SCOPE_PENDING: i64 = 32;
const MAX_RECEIPTS: i64 = 262_144;

fn answer(store: &Store, state: &str, replay: bool) -> Result<u8> {
    store.set_meta("hook_disposition", Some(state))?;
    Ok(match state {
        "queued" | "held" if replay => 2,
        "queued" | "held" => 0,
        "pending" => 4,
        "shadow" => 5,
        "conflict" => 6,
        _ => 3,
    })
}

fn dispute(store: &Store, turn: &str) -> Result<&'static str> {
    store.db.execute(
        "UPDATE machine_turns SET disposition='conflict',start_ms=NULL,stop_ms=NULL,anchor_ms=NULL
         WHERE turn=?1",
        [turn],
    )?;
    Ok("conflict")
}

/// Same receipt ID and source, same body. Replay returns the actual intake
/// state. An older recorder did not record it, so we cannot confirm success.
pub fn deliver(
    store: &Store,
    source: &str,
    payload: &Value,
    idle: Option<Reading>,
    now: i64,
    receipt: bool,
) -> Result<u8> {
    let record = || -> Result<&'static str> {
        let sequence = || {
            store.db.query_row(
                "SELECT coalesce(sum(seq),0) FROM sqlite_sequence
                 WHERE name IN ('events','paused_work')",
                [],
                |r| r.get::<_, i64>(0),
            )
        };
        let before = sequence()?;
        super::hook(store, source, payload, idle, now)?;
        if sequence()? == before {
            return Ok("no event");
        }
        store.set_meta("hook_commit_ms", Some(&now.to_string()))?;
        Ok(if store.paused()? { "held" } else { "queued" })
    };
    if !receipt {
        if super::accept(store, source, payload, now)? {
            record()?;
        }
        return Ok(0);
    }
    let uuid = Uuid::parse_str(text(payload, "tandem_receipt").unwrap_or_default())?;
    anyhow::ensure!(!uuid.is_nil(), "missing receipt");
    let id = store.key("adapter-receipt", &format!("{source}:{uuid}"));
    let token = store.key("adapter-token", &uuid.to_string());
    let fingerprint = store.key("adapter-body", &payload.to_string());
    store.db.execute(
        "UPDATE machine_turns SET disposition='expired',stop_ms=NULL,anchor_ms=NULL
         WHERE disposition='pending' AND stop_ms<?1",
        [now - FRESH_MS],
    )?;
    if let Some((prior, state, turn)) = store
        .db
        .query_row(
            "SELECT r.fingerprint,
                CASE WHEN m.disposition='conflict' THEN 'conflict'
                     WHEN a.disposition IN ('pending','shadow') THEN coalesce(m.disposition,'revoked')
                     ELSE coalesce(a.disposition,'legacy unknown') END, a.turn
         FROM receipts r LEFT JOIN adapter_outcomes a ON a.id=r.id
         LEFT JOIN machine_turns m ON a.turn=m.turn WHERE r.id=?1",
            [&id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            },
        )
        .optional()?
    {
        if prior != fingerprint {
            if let Some(turn) = turn {
                dispute(store, &turn)?;
            }
            store.set_meta("hook_disposition", Some("conflicting receipt"))?;
            return Ok(1); // v13 error code for a changed body
        }
        return answer(store, &state, true);
    }
    let reused: bool = store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM adapter_outcomes WHERE token=?1)",
        [&token],
        |r| r.get(0),
    )?;
    if reused {
        return answer(store, "conflict", false);
    }
    // Fail visibly rather than evict a live replay guard. Native senders use
    // their existing independently keyed receipts.
    let count: i64 = store.db.query_row(
        "SELECT CAST(value AS INTEGER) FROM meta WHERE key='adapter_count'",
        [],
        |r| r.get(0),
    )?;
    anyhow::ensure!(count < MAX_RECEIPTS, "adapter receipt capacity reached");
    let mut turn = None;
    let state = match payload.get("tandem_at_ms").map(Value::as_i64) {
        None if payload.get("tandem_turn").is_some() => "missing clock",
        Some(None) => "invalid clock",
        Some(Some(at)) if at < 0 || at > now => "invalid clock",
        Some(Some(at)) if now - at > FRESH_MS => "expired",
        Some(Some(at))
            if matches!(text(payload, "event"), Some("start" | "stop"))
                && payload.get("tandem_turn").is_some()
                && !from_subagent(payload) =>
        {
            if let (Some(session), Some(generation)) = (
                text(payload, "session_id").filter(|s| (1..=256).contains(&s.len())),
                Uuid::parse_str(text(payload, "tandem_turn").unwrap_or_default())
                    .ok()
                    .filter(|v| !v.is_nil()),
            ) {
                let task = task_id(store, source, session);
                let key = turn_id(store, &task, generation);
                let endpoint = Endpoint {
                    source,
                    task: &task,
                    turn: &key,
                    at,
                    now,
                    start: text(payload, "event") == Some("start"),
                };
                let state = endpoint.process(store, text(payload, "cwd"), record)?;
                turn = Some(key);
                state
            } else {
                "invalid generation"
            }
        }
        _ => record()?,
    };
    store.db.execute(
        "INSERT INTO receipts VALUES(?1,?2,?3)",
        params![id, fingerprint, now],
    )?;
    store.db.execute(
        "INSERT INTO adapter_outcomes(id,token,source,turn,disposition,held_seq)
         VALUES(?1,?2,?3,?4,?5,CASE WHEN ?5='held'
           THEN (SELECT seq FROM sqlite_sequence WHERE name='paused_work') END)",
        params![id, token, source, turn, state],
    )?;
    answer(store, state, false)
}

struct Endpoint<'a> {
    source: &'a str,
    task: &'a str,
    turn: &'a str,
    at: i64,
    now: i64,
    start: bool,
}

struct Prior {
    state: String,
    scope: String,
    start: Option<i64>,
    stop: Option<i64>,
    received: i64,
    anchor: Option<i64>,
}

/// Only Linux currently supplies an independently observed boot ID and
/// boot-relative clock. A permanent installation UUID is not a boot epoch.
fn clock() -> Option<(Uuid, i64)> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    let uptime = std::fs::read_to_string("/proc/uptime").ok()?;
    let (secs, hundredths) = uptime.split_whitespace().next()?.split_once('.')?;
    let elapsed = secs.parse::<i64>().ok()? * 1000 + hundredths.parse::<i64>().ok()? * 10;
    Some((
        Uuid::parse_str(boot.trim()).ok()?,
        crate::now_ms() - elapsed,
    ))
}

impl Endpoint<'_> {
    fn process(
        &self,
        store: &Store,
        cwd: Option<&str>,
        record: impl FnOnce() -> Result<&'static str>,
    ) -> Result<&'static str> {
        let prior = store
            .db
            .query_row(
                "SELECT disposition,scope,start_ms,stop_ms,received_ms,anchor_ms
             FROM machine_turns WHERE turn=?1",
                [self.turn],
                |r| {
                    Ok(Prior {
                        state: r.get(0)?,
                        scope: r.get(1)?,
                        start: r.get(2)?,
                        stop: r.get(3)?,
                        received: r.get(4)?,
                        anchor: r.get(5)?,
                    })
                },
            )
            .optional()?;
        let Some(cwd) = cwd else {
            return Ok("unbound endpoint");
        };
        if self.start && prior.is_none() {
            // As in the existing start path, discovery may register a git root.
            store.locate(cwd)?;
        }
        let Some((project, checkout)) = store.checkout(cwd)? else {
            return Ok("unbound endpoint");
        };
        let clock = clock();
        let scope = store.key(
            "adapter-scope",
            &serde_json::to_string(&(
                self.source,
                &project.id,
                checkout,
                store.meta("server")?,
                store.meta("device")?,
                clock.map(|c| c.0),
            ))?,
        );
        let open = open_run(store, self.task)?;
        if let Some(old) = &prior {
            if old.state == "revoked" {
                return Ok("revoked");
            }
            if old.state == "expired" {
                return Ok("expired");
            }
            if old.state == "conflict" || old.scope != scope {
                return dispute(store, self.turn);
            }
            if let Some(first) = if self.start { old.start } else { old.stop } {
                if first != self.at {
                    return dispute(store, self.turn);
                }
                return Ok(match old.state.as_str() {
                    "pending" => "pending",
                    "shadow" => "shadow",
                    _ => "duplicate endpoint",
                });
            }
            if old.state == "pending" {
                let valid = clock.is_some_and(|(_, anchor)| {
                    self.at >= anchor && old.anchor.is_some_and(|a| a.abs_diff(anchor) <= 250)
                });
                if !valid || self.now < old.received || old.stop.is_none_or(|at| self.at > at) {
                    return dispute(store, self.turn);
                }
            }
        }
        let run = open.as_ref().filter(|r| r.id == self.turn);
        if !self.start && run.is_none() {
            if prior.is_some() {
                return Ok("superseded");
            }
            if store.paused()? {
                return Ok("paused");
            }
            let Some((_, anchor)) = clock.filter(|(_, anchor)| self.at >= *anchor) else {
                return Ok("unsupported clock");
            };
            let (total, local): (i64,i64) = store.db.query_row(
                "SELECT count(*),coalesce(sum(scope=?1),0) FROM machine_turns WHERE disposition='pending'",
                [&scope], |r|Ok((r.get(0)?,r.get(1)?)),
            )?;
            if total >= GLOBAL_PENDING || local >= SCOPE_PENDING {
                return Ok("pending capacity");
            }
            store.db.execute(
                "INSERT INTO machine_turns(turn,source,project,scope,received_ms,anchor_ms,stop_ms,disposition)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,'pending')",
                params![self.turn,self.source,project.id,scope,self.now,anchor,self.at],
            )?;
            return Ok("pending");
        }
        if let Some(run) = run
            && (run.project != project.id || (!self.start && self.at < run.seen))
        {
            return dispute(store, self.turn);
        }
        let outcome = record()?;
        if outcome != "queued" {
            return Ok(outcome);
        }
        if self.start {
            if prior.is_some() {
                // Keep the ordinary observed start unchanged. Never append an
                // inferred stop, backdate a prompt or mutate the active session.
                store.db.execute(
                    "UPDATE machine_turns SET start_ms=?2,disposition='shadow'
                     WHERE turn=?1 AND disposition='pending'",
                    params![self.turn, self.at],
                )?;
            } else {
                store.db.execute(
                    "INSERT INTO machine_turns(turn,source,project,scope,received_ms,start_ms,disposition,diagnostic_epoch)
                     VALUES(?1,?2,?3,?4,?5,?6,'open',?7)",
                    params![self.turn,self.source,project.id,scope,self.now,self.at,
                        crate::recovery::machine_epoch(store, self.at)],
                )?;
            }
        } else {
            store.db.execute(
                "UPDATE machine_turns SET stop_ms=?2,disposition='committed' WHERE turn=?1",
                params![self.turn, self.at],
            )?;
        }
        Ok(outcome)
    }
}
