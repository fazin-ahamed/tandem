// SPDX-License-Identifier: AGPL-3.0-only
//! One authorized, finite replay. No recorder, storage, upload or production scoring API.
use serde_json::json;
use std::collections::BTreeMap;
use tandem_engine::{CreditSpan, Ledger, Span, span, union};
use tandem_events::{EDITOR_TYPING_MS, Event};
use uuid::Uuid;

pub const LIMIT: usize = 512;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Surface {
    Review,
    Research,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Scope {
    pub project: Uuid,
    pub task: Option<u32>,
    pub surface: Surface,
}

/// Replay-local. Restart, remap, focus change or a dropped sample ends an epoch.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Epoch {
    pub grant: u32,
    pub device: Uuid,
    pub boot: Uuid,
    pub instance: u32,
}

/// Supplied independently of the input report. Only uninterrupted coverage goes here.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Binding {
    pub epoch: Epoch,
    pub scope: Option<Scope>,
    pub monotonic: Span,
    pub utc_start: i64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Evidence {
    Measured(Scope),
    Foreground,
    DeviceInput,
    Unbound,
    Unavailable,
    Interrupted,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Sample {
    pub epoch: Epoch,
    pub version: u16,
    pub occurrence: u32,
    pub monotonic: Span,
    pub utc_end: i64,
    pub evidence: Evidence,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Reason {
    ForegroundOnly,
    UncertainActor,
    MissingBinding,
    Unavailable,
    Interrupted,
    InvalidClock,
    WrongSession,
    Conflict,
    AlreadyCounted,
    NativeAbstention,
    Capacity,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Mask {
    // Disjoint on the account clock. Durations are not estimates of missed work.
    pub support: Vec<(Span, Epoch, Scope)>,
    pub coverage_ms: BTreeMap<Reason, i64>,
}

impl Mask {
    fn note(&mut self, reason: Reason, ms: i64) {
        *self.coverage_ms.entry(reason).or_default() += ms;
    }

    /// Only the harness can mint these generated envelopes. Never masquerade as another adapter.
    pub fn candidate_events(&self) -> Vec<Event> {
        let mut out = vec![];
        for &(span, epoch, scope) in &self.support {
            let (surface, activity) = match scope.surface {
                Surface::Review => ("ai_chat", "evaluate"),
                Surface::Research => ("research", "read"),
            };
            let mut at = span.start;
            while at < span.end {
                let end = span.end.min(at + i64::from(EDITOR_TYPING_MS));
                let n = out.len() as u64 + 1;
                let envelope = json!({
                    "schema_version": 1, "event_id": Uuid::from_u128(u128::MAX - n as u128),
                    "device_id":epoch.device, "boot_id":epoch.boot, "sequence":n,
                    "source_id":"fixture.context", "source_version":"1",
                    "event_type":"human.activity.span", "actor":"human",
                    "actor_basis":"observed_interaction", "project_id":scope.project,
                    "project_basis":"workspace", "root_task_id":scope.task.map(|t|format!("t-{t}")),
                    "occurred_at_ms":at, "duration_ms":end-at,
                    "payload":{"surface":surface,"activity":activity}
                });
                out.push(Event::parse(&envelope).expect("valid generated envelope"));
                at = end;
            }
        }
        out
    }
}

// Repeated deliveries do not consume capacity. A conflicting copy or truncation
// could hide a stop, so don't pick a winning copy or use a partial batch.
pub(super) fn index<'a, T: PartialEq + 'a, K: Ord>(
    rows: impl Iterator<Item = &'a T>,
    key: impl Fn(&T) -> K,
) -> Result<BTreeMap<K, &'a T>, Reason> {
    let mut unique = BTreeMap::new();
    for row in rows {
        if unique.insert(key(row), row).is_some_and(|old| old != row) {
            return Err(Reason::Conflict);
        }
        if unique.len() > LIMIT {
            return Err(Reason::Capacity);
        }
    }
    Ok(unique)
}

// A revoked grant has no replay state. No carrying samples forward between calls.
pub fn resolve(
    grant: Option<u32>,
    window: Span,
    bindings: &[Binding],
    samples: &[Sample],
) -> Result<Mask, Reason> {
    let mut mask = Mask::default();
    let Some(grant) = grant else { return Ok(mask) };
    // Filter authorization BEFORE deduplication, limits and diagnostics.
    let epochs = index(bindings.iter().filter(|b| b.epoch.grant == grant), |b| {
        b.epoch
    })?;
    let seen = index(samples.iter().filter(|s| s.epoch.grant == grant), |s| {
        (s.epoch, s.occurrence)
    })?;
    let mut intervals = vec![];
    for s in seen.into_values() {
        if s.epoch.boot.is_nil() || s.epoch.device.is_nil() {
            return Err(Reason::WrongSession);
        }
        let Some(b) = epochs.get(&s.epoch) else {
            mask.note(Reason::WrongSession, 0);
            continue;
        };
        let m = s.monotonic;
        // Exact paired clocks in the simulator. Never extrapolate beyond a fresh binding.
        if b.utc_start < 0
            || b.monotonic.start < 0
            || m.is_empty()
            || m.clip(b.monotonic) != Some(m)
            || m.len() > i64::from(tandem_events::INPUT_HISTORY_MS)
            || b.utc_start.checked_add(m.end - b.monotonic.start) != Some(s.utc_end)
            || s.utc_end > window.end
            || s.utc_end < m.len()
        {
            return Err(Reason::InvalidClock);
        }
        let Some(span) = Span::new(s.utc_end - m.len(), s.utc_end).clip(window) else {
            continue;
        };
        let support = match s.evidence {
            _ if s.version != 1 => Err(Reason::Unavailable),
            Evidence::Measured(_) if b.scope.is_none() => Err(Reason::MissingBinding),
            Evidence::Measured(scope) if Some(scope) == b.scope && !scope.project.is_nil() => {
                Ok((s.epoch, scope))
            }
            Evidence::Measured(_) => Err(Reason::Conflict),
            Evidence::Unbound => Err(Reason::MissingBinding),
            Evidence::Foreground => Err(Reason::ForegroundOnly),
            Evidence::DeviceInput => Err(Reason::UncertainActor),
            Evidence::Unavailable => Err(Reason::Unavailable),
            Evidence::Interrupted => Err(Reason::Interrupted),
        };
        intervals.push((span, support, s.epoch.device));
    }
    span::segments(
        &intervals,
        |x| x.0,
        |part, indices| {
            // A missing signal or interruption ends support only on that device.
            // Conflicting project claims still veto the whole account segment.
            let mut stopped = BTreeMap::new();
            let mut claims = BTreeMap::new();
            let mut scope_claim = None;
            for &i in indices {
                let (_, evidence, device) = intervals[i];
                match evidence {
                    Err(Reason::Conflict) => {
                        mask.note(Reason::Conflict, part.len());
                        return;
                    }
                    Err(reason) => {
                        stopped
                            .entry(device)
                            .and_modify(|r: &mut Reason| *r = (*r).max(reason))
                            .or_insert(reason);
                    }
                    Ok((epoch, scope)) => {
                        if scope_claim
                            .replace(scope)
                            .is_some_and(|other| other != scope)
                            || claims.insert(device, epoch).is_some_and(|old| old != epoch)
                        {
                            mask.note(Reason::Conflict, part.len());
                            return;
                        }
                    }
                }
            }
            if let (Some(scope), Some((_, epoch))) = (
                scope_claim,
                claims
                    .into_iter()
                    .find(|(dev, _)| !stopped.contains_key(dev)),
            ) {
                if let Some((last, e, s)) = mask.support.last_mut()
                    && *e == epoch
                    && *s == scope
                    && last.end == part.start
                {
                    last.end = part.end;
                } else {
                    mask.support.push((part, epoch, scope));
                }
            } else if let Some(reason) = stopped.values().max() {
                mask.note(*reason, part.len());
            }
        },
    );
    Ok(mask)
}

#[derive(Debug, PartialEq, Eq)]
pub struct Addition {
    pub part: Span,
    pub scope: Scope,
    pub ms: i64,
}

/// Keep the original weight origin when clipping. No modified Ledger is ever constructed.
pub fn guard(base: &Ledger, candidate: &Ledger, mask: &mut Mask) -> Vec<Addition> {
    assert_eq!(base.policy_digest, candidate.policy_digest);
    assert_eq!(base.engine_version, candidate.engine_version);
    assert_eq!(base.cutoff_ms, candidate.cutoff_ms);
    let disputed = union(
        base.conflicts
            .iter()
            .chain(&candidate.conflicts)
            .map(|c| c.span),
    );
    let mut out = vec![];
    for (extent, _, scope) in std::mem::take(&mut mask.support) {
        let start = base.spans.partition_point(|c| c.span.end <= extent.start);
        let mut occupied = vec![];
        for c in base.spans[start..]
            .iter()
            .take_while(|c| c.span.start < extent.end)
        {
            let part = extent.clip(c.span).unwrap();
            occupied.push(part);
            mask.note(
                if c.project == scope.project {
                    Reason::AlreadyCounted
                } else {
                    Reason::Conflict
                },
                part.len(),
            );
        }
        for region in span::subtract(extent, &occupied) {
            let clear = span::subtract(region, &disputed);
            let conflict = region.len() - span::measure(&clear);
            if conflict > 0 {
                mask.note(Reason::Conflict, conflict);
            }
            for free in clear {
                let start = candidate
                    .spans
                    .partition_point(|c| c.span.end <= free.start);
                let mut unused = free.len();
                for credit in candidate.spans[start..]
                    .iter()
                    .take_while(|c| c.span.start < free.end)
                {
                    let part = credit.span.clip(free).unwrap();
                    if matches_scope(credit, scope) {
                        out.push(Addition {
                            part,
                            scope,
                            ms: credit.credit_ms(part),
                        });
                        unused -= part.len();
                    }
                }
                if unused > 0 {
                    mask.note(Reason::NativeAbstention, unused);
                }
            }
        }
    }
    out
}

fn matches_scope(c: &CreditSpan, s: Scope) -> bool {
    c.kind.is_human()
        && c.project == s.project
        && s.task
            .is_none_or(|t| c.task.as_deref() == Some(format!("t-{t}").as_str()))
}
