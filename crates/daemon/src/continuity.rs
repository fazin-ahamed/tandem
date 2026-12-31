// SPDX-License-Identifier: AGPL-3.0-only
//! Owner-only replay. No event production, network, schema migration or ledger write.
use anyhow::{Context, Result};
use rusqlite::{Connection, OpenFlags};
use std::{collections::BTreeMap, path::Path};
use tandem_engine::{CreditSpan, Policy, Span, compute, span::subtract, union};
use tandem_events::{Actor, Event, PRESENCE_SOURCE, Payload};
use uuid::Uuid;

type Device = (Uuid, Uuid);

#[derive(Default)]
struct Boundaries {
    generic: BTreeMap<Device, Vec<Span>>,
    changes: BTreeMap<Device, Vec<i64>>,
}

impl Boundaries {
    fn observe(&mut self, e: &Event) {
        let env = &e.envelope;
        let device = (env.device_id, env.boot_id);
        let at = env.occurred_at_ms;
        match &e.payload {
            Payload::HumanSpan(_) if env.source_id.as_str() == PRESENCE_SOURCE => {
                let end = at + env.duration_ms.unwrap_or(0) as i64;
                self.generic
                    .entry(device)
                    .or_default()
                    .push(Span::new(at, end));
            }
            // A stale project label on blur cannot tell us where work went.
            Payload::Focus(f) if !f.focused => self.changes.entry(device).or_default().push(at),
            Payload::Presence(_) | Payload::ProjectMapping(_) => {
                self.changes.entry(device).or_default().push(at)
            }
            _ => {}
        }
    }

    // A device can invalidate its own weak interval, never another device's.
    // Treat both sides as uncertain. A later editor point cannot claim the
    // leading edge, and leaving B doesn't imply a return to A.
    fn crossing(&mut self) -> Vec<Span> {
        for changes in self.changes.values_mut() {
            changes.sort_unstable();
        }
        union(self.generic.iter().flat_map(|(device, spans)| {
            let changes = self.changes.get(device).map_or(&[][..], Vec::as_slice);
            spans.iter().copied().filter(move |span| {
                let i = changes.partition_point(|at| *at < span.start);
                changes.get(i).is_some_and(|at| *at < span.end)
            })
        }))
    }
}

// Remove generic input from the presence source on every device. Protect
// only the exact same project on the retained account clock. Another destination
// is a disagreement, never permission to transfer the interval.
fn sensitive(base: &[CreditSpan], without: &[CreditSpan], scope: &[Span]) -> i64 {
    let mut remaining = BTreeMap::<Uuid, Vec<Span>>::new();
    for s in without {
        remaining.entry(s.project).or_default().push(s.span);
    }
    let mut ms = 0;
    for row in base {
        let first = scope.partition_point(|s| s.end <= row.span.start);
        let kept = remaining.get(&row.project).map_or(&[][..], Vec::as_slice);
        for s in &scope[first..] {
            if s.start >= row.span.end {
                break;
            }
            if let Some(overlap) = row.span.clip(*s) {
                for part in subtract(overlap, kept) {
                    ms += row.credit_ms(part);
                }
            }
        }
    }
    ms
}

pub(crate) fn duration(ms: i64) -> String {
    format!(
        "{}h {:02}m {:02}.{:03}s",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

pub fn replay(state: &Path, window: Span) -> Result<String> {
    let db = Connection::open_with_flags(
        state.join("recorder.sqlite3"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .context("Could not read the local recorder journal")?;
    // All retained prefix history for the same cutoff. Release SQLite before CPU work.
    let mut events = crate::report::load_from(
        &db,
        "SELECT seq, project, body FROM events WHERE occurred_at_ms < ?1 ORDER BY seq",
        [window.end],
    )?;
    drop(db);
    let policy = Policy::published_strict();
    let ledger = compute(&events, &policy, window.end);
    let totals = ledger.totals(None, window);
    let mut boundaries = Boundaries::default();
    let (mut prompts, mut timed, mut legacy) = (0, 0, 0);
    for e in &events {
        boundaries.observe(e);
        let env = &e.envelope;
        if env.occurred_at_ms < window.start || env.actor != Actor::Human {
            continue;
        }
        if let Payload::Prompt(p) = &e.payload {
            prompts += 1;
            timed += usize::from(p.typed_ms.is_some() || p.composition_ms.is_some());
            legacy += usize::from(matches!(
                env.source_id.as_str(),
                "pi" | "omp" | "amp" | "opencode" | "kilo" | "cline"
            ));
        }
    }
    let scope = union(
        boundaries
            .crossing()
            .into_iter()
            .filter_map(|s| s.clip(window)),
    );
    let (dependent, switching) = if boundaries.generic.is_empty() {
        (0, 0)
    } else {
        events.retain(|e| {
            e.envelope.source_id.as_str() != PRESENCE_SOURCE
                || !matches!(e.payload, Payload::HumanSpan(_))
        });
        let without = compute(&events, &policy, window.end);
        (
            sensitive(&ledger.spans, &without.spans, &[window]),
            sensitive(&ledger.spans, &without.spans, &scope),
        )
    };
    let conflict = union(ledger.conflicts.iter().filter_map(|c| c.span.clip(window)));
    Ok(format!(
        "Local replay only · {} · retained events on this device\nExcludes prior estimates preserved by the server and other devices.\nHuman time {} ({} direct, {} inferred)\nPrompts with timing {timed}/{prompts} (includes zero). Plugin prompts without stored interactive provenance {legacy}.\nProject credit sensitive to generic input {}. Of that, {} crosses a recorded interruption.\nUnresolved competing project claims {}. These are coverage diagnostics, not fraud findings.\nNo changes to recorded time. Private editor observations stay in memory and cannot be reconstructed here.",
        ledger.policy_id,
        duration(totals.credit_ms),
        duration(totals.direct_ms),
        duration(totals.inferred_ms),
        duration(dependent),
        duration(switching),
        duration(tandem_engine::span::measure(&conflict))
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tandem_engine::{Kind, Reason};

    fn row(start: i64, end: i64, project: u128) -> CreditSpan {
        CreditSpan {
            span: Span::new(start, end),
            project: Uuid::from_u128(project),
            kind: Kind::Direct,
            reason: Reason::HumanActivity,
            tier: None,
            task: None,
            weight_ppm: 1_000_000,
        }
    }

    #[test]
    fn switches_protect_only_positive_same_project_support() {
        // One second before entry and 21 seconds after blur. An A or C
        // destination on the second clock cannot silently move B's time.
        let base = [row(0, 32000, 2)];
        for dest in [1, 3] {
            let other = [row(1000, 11000, 2), row(11000, 32000, dest)];
            assert_eq!(sensitive(&base, &other, &[base[0].span]), 22000);
            assert_eq!(sensitive(&base, &other, &[Span::new(2000, 12000)]), 1000);
        }
        assert_eq!(sensitive(&base, &base, &[base[0].span]), 0);
    }

    #[test]
    fn duplicate_interruption_is_scoped_to_device_and_boot() {
        let mut b = Boundaries::default();
        let d = (Uuid::from_u128(1), Uuid::from_u128(2));
        let frame = Span::new(100, 300);
        b.generic.insert(d, vec![frame, frame]);
        b.changes.insert((d.0, d.0), vec![200]);
        b.changes.insert((d.1, d.1), vec![200]);
        b.changes.insert(d, vec![300, 99]);
        assert!(b.crossing().is_empty());
        b.changes.get_mut(&d).unwrap().extend([200, 200]);
        assert_eq!(b.crossing(), [frame]);
    }
}
