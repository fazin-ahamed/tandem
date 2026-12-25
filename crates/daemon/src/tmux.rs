// SPDX-License-Identifier: AGPL-3.0-only
//! Remote input timing. Query numeric metadata on the server that owns the
//! terminal. Never connect to a pane, read its buffer or subscribe to output.
use crate::{composing::Seconds, idle::Reading, now_ms};
use std::{collections::BTreeMap, process::Stdio, sync::Arc, time::Duration};
use tokio::{process::Command, sync::Mutex, time::timeout};

// Server PID and pane ID. Pane IDs alone are reused by different servers.
type Pane = (u32, u32);
pub const HEADER: &str = "x-tandem-tmux";

pub fn current() -> Option<String> {
    let tmux = std::env::var("TMUX").ok()?;
    // A socket path may itself contain commas. Never forward it.
    let server = tmux.rsplitn(3, ',').nth(1)?.parse::<u32>().ok()?;
    let pane = std::env::var("TMUX_PANE")
        .ok()?
        .strip_prefix('%')?
        .parse::<u32>()
        .ok()?;
    Some(format!("{server}:{pane}"))
}

// One row per attached client, for that client's active pane only. Reject
// shared sessions, control clients, synchronized input, copy mode and prefixes.
const FORMAT: &str = "#{pid} #{pane_id} #{client_pid} #{client_activity} #{session_attached} #{client_readonly} #{client_control_mode} #{pane_in_mode} #{pane_synchronized} #{pane_dead} #{client_prefix}";

#[derive(Default)]
struct Track {
    client: u32,
    activity: i64,
    sampled: i64,
    seconds: Seconds,
}

#[derive(Default)]
pub struct Monitor(Mutex<BTreeMap<Pane, Track>>);

fn sample(tracks: &mut BTreeMap<Pane, Track>, rows: &str, now: i64) {
    let mut prev = std::mem::take(tracks);
    for row in rows.lines() {
        let mut fields = row.split(' ');
        let (Some(server), Some(pane), Some(client), Some(activity)) = (
            fields.next().and_then(|x| x.parse::<u32>().ok()),
            fields
                .next()
                .and_then(|x| x.strip_prefix('%')?.parse::<u32>().ok()),
            fields.next().and_then(|x| x.parse::<u32>().ok()),
            fields.next().and_then(|x| x.parse::<i64>().ok()),
        ) else {
            continue;
        };
        if !fields.eq(["1", "0", "0", "0", "0", "0", "0"]) || !(1..=now).contains(&activity) {
            continue;
        }
        let id = (server, pane);
        let mut t = prev
            .remove(&id)
            .filter(|t| {
                t.client == client && (0..=2).contains(&(now - t.sampled)) && activity >= t.activity
            })
            .unwrap_or_else(|| Track {
                client,
                activity,
                sampled: now,
                ..Track::default()
            });
        // Attachment establishes a baseline. Only a later change counts.
        // Late replies and a hook sampling in the same second cannot double it.
        for _ in t.sampled..now {
            t.seconds.push(false);
        }
        if activity > t.activity && now - activity <= 1 {
            t.seconds.note_input((now - activity) as usize);
        }
        t.activity = activity;
        t.sampled = now;
        tracks.insert(id, t);
    }
}

impl Monitor {
    async fn refresh(&self, requested: Option<Pane>, consume: bool) -> (bool, Option<Reading>) {
        let mut tracks = self.0.lock().await;
        // -N never starts a server. A stalled tmux must not stall Claude.
        let output = timeout(
            Duration::from_millis(150),
            Command::new("tmux")
                .args(["-N", "list-clients", "-F", FORMAT])
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .output(),
        )
        .await;
        let now = now_ms();
        let rows = output
            .ok()
            .and_then(Result::ok)
            .filter(|o| o.status.success())
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .unwrap_or_default();
        sample(&mut tracks, &rows, now / 1000);
        let reading = requested.and_then(|id| tracks.get_mut(&id)).map(|t| {
            let idle_ms = now - t.activity * 1000;
            let mut lately = t.seconds.observed();
            // Submission closes this composition. A quick second prompt
            // must not reuse its typing across the pause between prompts.
            if consume {
                t.seconds = Seconds::default();
            }
            // A submission with no recent client input is not new typing.
            if idle_ms > 3_000 {
                lately.typing = 0;
                lately.engaged = 0;
            }
            Reading {
                idle_ms,
                proves_input: lately.present > 0,
                lately: Some(lately),
            }
        });
        (!tracks.is_empty(), reading)
    }

    pub async fn read(&self, value: &str, consume: bool) -> Option<Reading> {
        let (server, pane) = value.split_once(':')?;
        let id = (server.parse().ok()?, pane.parse().ok()?);
        timeout(Duration::from_millis(250), self.refresh(Some(id), consume))
            .await
            .ok()?
            .1
    }

    pub async fn watch(self: Arc<Self>) {
        loop {
            let before = tokio::time::Instant::now();
            let (active, _) = self.refresh(None, false).await;
            tokio::time::sleep_until(before + Duration::from_secs(if active { 1 } else { 5 }))
                .await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_reattach_and_a_different_pane_cannot_extend_input() {
        let mut tracks = BTreeMap::new();
        let row = |n| format!("10 %4 22 {n} 1 0 0 0 0 0 0");
        for i in 100..110 {
            sample(&mut tracks, &row(100), i);
        }
        assert_eq!(tracks[&(10, 4)].seconds.observed().present, 0);
        for i in 110..120 {
            sample(&mut tracks, &row(i), i);
            sample(&mut tracks, &row(i), i);
        }
        assert_eq!(tracks[&(10, 4)].seconds.observed().typing, 10);
        sample(&mut tracks, &row(120).replace("%4", "%5"), 120);
        assert!(!tracks.contains_key(&(10, 4)));
        assert_eq!(tracks[&(10, 5)].seconds.observed().typing, 0);
        sample(&mut tracks, "", 121);
        assert!(tracks.is_empty());
        sample(&mut tracks, &row(122), 122);
        assert_eq!(tracks[&(10, 4)].seconds.observed().present, 0);
    }

    #[test]
    fn reject_ambiguous_modes_and_reset_on_discontinuities() {
        let mut tracks = BTreeMap::new();
        for flags in [
            "2 0 0 0 0 0 0",
            "1 1 0 0 0 0 0",
            "1 0 1 0 0 0 0",
            "1 0 0 1 0 0 0",
            "1 0 0 0 1 0 0",
            "1 0 0 0 0 1 0",
            "1 0 0 0 0 0 1",
            "1 0 0",
        ] {
            sample(&mut tracks, &format!("10 %4 22 100 {flags}"), 100);
            assert!(tracks.is_empty());
        }
        for i in 100..105 {
            sample(&mut tracks, &format!("10 %4 22 {i} 1 0 0 0 0 0 0"), i);
        }
        sample(&mut tracks, "10 %4 22 111 1 0 0 0 0 0 0", 111);
        assert_eq!(tracks[&(10, 4)].seconds.observed().typing, 0);
    }
}
