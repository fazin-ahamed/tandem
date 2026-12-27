// SPDX-License-Identifier: AGPL-3.0-only
//! Focus can corroborate an existing direct interaction. It supplies no duration.
//! The optional prefix changes which state arrives at the left edge only.
use super::{Current, Result};
use sqlx::PgConnection;
use tandem_engine::Span;
use tokio_stream::StreamExt;
use uuid::Uuid;

const TTL: i64 = 60_000;

#[derive(sqlx::FromRow, Clone)]
struct Marker {
    device: Uuid,
    at: i64,
    // Exact equality tuple (observer, boot, adapter/version, surface, session and task).
    // An unrelated project, lost source or unknown origin produces a barrier only.
    context: Option<String>,
    sequence: String,
    monotonic: Option<String>,
    focus: bool,
    duration: Option<i64>,
}

impl Marker {
    fn follows(&self, prev: &Self) -> bool {
        self.device == prev.device
            && self.at > prev.at
            && self.context.is_some()
            && self.context == prev.context
            && matches!((self.sequence.parse::<u64>(),prev.sequence.parse::<u64>()),
                        (Ok(next), Ok(last)) if next > last)
            && match (&prev.monotonic, &self.monotonic) {
                (None, None) => true,
                (Some(a), Some(b)) => matches!((a.parse::<u64>(),b.parse::<u64>()),
                    (Ok(a),Ok(b)) if b>a && (b-a).abs_diff(self.at.abs_diff(prev.at)) <= 1),
                _ => false,
            }
    }
}

#[derive(Default)]
struct Witness {
    previous: Option<Marker>,
    focus_until: Option<i64>,
    edit_until: Option<i64>,
    intervals: Vec<Span>,
}

impl Witness {
    fn advance(&mut self, window: Span, next: Option<Marker>) {
        let prev = self.previous.as_ref();
        let same_device = prev
            .zip(next.as_ref())
            .filter(|(a, b)| a.device == b.device);
        // Close at a barrier even if another positive marker arrives that same tick.
        if let (Some(last), Some(end)) = (prev, self.edit_until) {
            let through = same_device.map_or(window.end, |(_, m)| m.at);
            if let Some(part) = Span::new(last.at, end.min(through)).clip(window) {
                self.intervals.push(part);
            }
        }
        if !same_device.is_some_and(|(a, b)| b.follows(a)) {
            self.focus_until = None;
            self.edit_until = None;
        }
        if let Some(m) = &next {
            if m.focus && m.context.is_some() && !same_device.is_some_and(|(a, _)| a.at == m.at) {
                self.focus_until = Some(m.at.saturating_add(TTL));
            } else if let (Some(duration), Some(expiry)) = (m.duration, self.focus_until) {
                let end = expiry.min(m.at.saturating_add(duration));
                self.edit_until = Some(self.edit_until.map_or(end, |old| old.max(end)));
            }
        }
        self.previous = next;
    }
}

pub(super) async fn intervals(
    db: &mut PgConnection,
    user: Uuid,
    project: Uuid,
    window: Span,
    ledger: &Current,
    allow_prefix: bool,
) -> Result<Vec<Span>> {
    let start = if allow_prefix {
        window.start.saturating_sub(TTL)
    } else {
        window.start
    };
    // Stream rows. Do not select other project identities or their payload.
    // The scope includes negative device interruptions, never their contents.
    let mut rows = sqlx::query_as::<_,Marker>(
        "SELECT device_id AS device,occurred_at_ms AS at,
          CASE WHEN NOT disputed AND project_id=$6 AND ingest_channel='device_key' AND observer_root=device_id
                  AND envelope->>'project_basis' IN ('workspace','explicit_mapping','local_root','provider_id')
                  AND envelope->>'boot_id'<>'00000000-0000-0000-0000-000000000000'
                  AND lower(trim(envelope->>'source_version')) NOT IN ('', 'unknown') AND source_id<>'unknown'
                  AND envelope#>>'{payload,surface}' IS NOT NULL
                  AND ((event_type='focus.sample' AND envelope#>>'{payload,focused}'='true'
                         AND ((envelope->>'actor'='human' AND envelope->>'actor_basis'='observed_interaction')
                           OR (source_id='vscode' AND envelope#>>'{payload,surface}'='editor'
                            AND envelope->>'actor'='unknown' AND envelope->>'actor_basis'='unknown')))
                    OR (event_type='human.activity.span'
                         AND envelope->>'actor'='human' AND envelope->>'actor_basis'='observed_interaction'
                         AND envelope#>>'{payload,activity}'<>'other'
                         AND envelope#>>'{payload,typed_ms}' IS DISTINCT FROM '0'))
               THEN jsonb_build_array(envelope->>'boot_id',source_id,envelope->>'source_version',
                          envelope#>>'{payload,surface}',envelope->>'session_id',envelope->>'root_task_id')::text
          END AS context,
          CASE WHEN project_id=$6 THEN envelope->>'sequence' ELSE '' END AS sequence,
          CASE WHEN project_id=$6 THEN envelope->>'monotonic_ms' END AS monotonic,
          event_type='focus.sample' AS focus,
          CASE WHEN project_id=$6 AND event_type='human.activity.span'
               THEN (envelope->>'duration_ms')::bigint END AS duration
         FROM tandem_event_status WHERE user_id=$1 AND occurred_at_ms >= $2 AND occurred_at_ms < $3
           AND received_at <= $4 AND occurred_at_ms <= $5
           AND event_type IN ('focus.sample','human.activity.span','presence.change','human.prompt.submit','source.health')
         ORDER BY device_id,occurred_at_ms,event_id")
        .bind(user).bind(start).bind(window.end).bind(ledger.as_of).bind(ledger.input_cutoff_ms)
        .bind(project).fetch(db);
    let mut proof = Witness::default();
    while let Some(row) = rows.next().await {
        proof.advance(window, Some(row?));
    }
    proof.advance(window, None);
    Ok(proof.intervals)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marker(at: i64, source: Option<&str>, duration: Option<i64>) -> Marker {
        Marker {
            device: Uuid::from_u128(1),
            at,
            context: source.map(str::to_owned),
            sequence: at.to_string(),
            monotonic: None,
            focus: duration.is_none(),
            duration,
        }
    }

    fn support(events: &[Marker], a: i64, b: i64) -> i64 {
        let mut proof = Witness::default();
        let window = Span::new(a, b);
        for m in events.iter().filter(|m| a - TTL <= m.at && m.at < b) {
            proof.advance(window, Some(m.clone()));
        }
        proof.advance(window, None);
        proof.intervals.iter().map(Span::len).sum()
    }

    #[test]
    fn ambiguous_or_broken_context_abstains() {
        let mut focus = marker(1000, Some("A"), None);
        let edit = marker(2000, Some("A"), Some(10000));
        for mut changed in [
            marker(2000, None, Some(10000)),
            marker(2000, Some("B"), Some(10000)),
        ] {
            assert_eq!(support(&[focus.clone(), changed.clone()], 3000, 9000), 0);
            changed.context = Some("A".into());
            changed.device = Uuid::from_u128(2);
            assert_eq!(support(&[focus.clone(), changed], 3000, 9000), 0);
        }
        for interruption in [
            marker(1000, None, None),
            marker(1500, None, None),
            marker(2000, None, None),
        ] {
            assert_eq!(
                support(&[focus.clone(), interruption, edit.clone()], 3000, 9000),
                0
            );
        }
        let mut b = edit.clone();
        b.sequence = "999".into();
        assert_eq!(support(&[focus.clone(), b], 3000, 9000), 0);
        focus.monotonic = Some("5000".into());
        for mono in [None, Some("4000"), Some("9000"), Some("6000")] {
            let mut b = edit.clone();
            b.monotonic = mono.map(str::to_owned);
            assert_eq!(
                support(&[focus.clone(), b], 3000, 9000),
                if mono == Some("6000") { 6000 } else { 0 }
            );
        }
    }

    // Independent per-tick oracle over whole histories. A tick belongs to an edit
    // iff a prior same-context focus still covers it and nothing broke the chain.
    #[test]
    fn ten_thousand_split_queries_preserve_supported_ticks() {
        const STEP: i64 = 10_000;
        let mut seed = 27191u64;
        let mut pick = |n: i64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 32) as i64 % n
        };
        let mut positives = 0;
        for _ in 0..5000 {
            let mut events = Vec::new();
            for tick in 0..25 {
                if pick(3) != 0 {
                    continue;
                }
                let source = match pick(6) {
                    0 => None,
                    1 => Some("B"),
                    _ => Some("A"),
                };
                let duration = (pick(2) == 1).then(|| (1 + pick(8)) * STEP);
                events.push(marker(tick * STEP, source, duration));
            }
            let a = pick(15);
            let middle = a + 1 + pick(19 - a);
            let b = middle + 1 + pick(25 - middle);
            for (from, to) in [(a, middle), (middle, b)] {
                let ticks = (from..to)
                    .filter(|t| {
                        let now = t * STEP;
                        events.iter().any(|edit| {
                            edit.at <= now
                                && edit.duration.is_some_and(|d| now < edit.at + d)
                                && events.iter().any(|focus| {
                                    focus.focus
                                        && focus.context.is_some()
                                        && focus.at < edit.at
                                        && now < focus.at + TTL
                                        && events
                                            .iter()
                                            .filter(|m| focus.at <= m.at && m.at <= now)
                                            .all(|m| m.context == focus.context)
                                })
                        })
                    })
                    .count() as i64;
                positives += i64::from(ticks > 0);
                assert_eq!(support(&events, from * STEP, to * STEP), ticks * STEP);
            }
        }
        assert!(positives > 100);
    }
}
