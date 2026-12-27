// SPDX-License-Identifier: AGPL-3.0-only
//! Evidence is a projection of resolved ledger rows. Full and resumed counts share it.
use crate::{CreditSpan, Finding, ProjectEvidence, Reason, Status, Tier};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use uuid::Uuid;

#[derive(Default)]
struct Summary {
    payload_conflict: bool,
    clock_conflict: bool,
    expired: bool,
    overlap: bool,
    legacy_ms: i128,
    other_ms: i128,
}

impl Summary {
    fn record(&mut self, reason: Reason) {
        match reason {
            Reason::ConflictingEventPayload => self.payload_conflict = true,
            Reason::ClockConflict => self.clock_conflict = true,
            Reason::SourceExpired => self.expired = true,
            Reason::CrossProjectConflict => self.overlap = true,
            _ => {}
        }
    }

    fn inconsistent(&self) -> bool {
        self.payload_conflict || self.clock_conflict
    }

    fn add(&mut self, span: &CreditSpan) {
        // Round each weighted span exactly as the ledger does.
        let ms = i128::from(span.credit_ms(span.span));
        if span.tier == Some(Tier::Legacy) {
            self.legacy_ms += ms;
        } else {
            self.other_ms += ms;
        }
    }

    fn finish(self, focused: bool) -> ProjectEvidence {
        use Reason::*;
        let mut reasons = Vec::new();
        let status = if self.inconsistent() {
            if self.payload_conflict {
                reasons.push(ConflictingEventPayload);
            }
            if self.clock_conflict {
                reasons.push(ClockConflict);
            }
            Status::Inconsistent
        } else {
            // Preserve the exact reason priority, including a tie at half legacy.
            for (present, reason) in [
                (self.legacy_ms > self.other_ms, LegacyHeartbeat),
                (!focused, MissingFocus),
                (self.expired, SourceExpired),
                (self.overlap, CrossProjectConflict),
            ] {
                if present {
                    reasons.push(reason);
                    if reasons.len() == 2 {
                        break;
                    }
                }
            }
            if reasons.is_empty() {
                Status::Supported
            } else {
                Status::Limited
            }
        };
        ProjectEvidence { status, reasons }
    }
}

pub(super) fn by_project(
    seen: &BTreeSet<Uuid>,
    spans: &[CreditSpan],
    findings: &[Finding],
    focus_seen: &BTreeSet<Uuid>,
) -> BTreeMap<Uuid, ProjectEvidence> {
    // For small ledgers, filter contiguous rows without allocating a second index.
    if seen.len() <= 12 {
        return seen
            .iter()
            .map(|&project| {
                let mut summary = Summary::default();
                for f in findings.iter().filter(|f| f.project == Some(project)) {
                    summary.record(f.reason);
                }
                if !summary.inconsistent() {
                    for span in spans.iter().filter(|span| span.project == project) {
                        summary.add(span);
                    }
                }
                (project, summary.finish(focus_seen.contains(&project)))
            })
            .collect();
    }
    let mut groups: HashMap<_, _> = seen.iter().map(|&p| (p, Summary::default())).collect();
    for finding in findings {
        if let Some(summary) = finding.project.and_then(|p| groups.get_mut(&p)) {
            summary.record(finding.reason);
        }
    }
    // Contradictions override credit-dependent reasons. In an entirely disputed
    // history, even one hash lookup per span would be unnecessary.
    if groups.values().any(|g| !g.inconsistent()) {
        for span in spans {
            if let Some(summary) = groups.get_mut(&span.project)
                && !summary.inconsistent()
            {
                summary.add(span);
            }
        }
    }
    groups
        .into_iter()
        .map(|(p, summary)| (p, summary.finish(focus_seen.contains(&p))))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Kind, Span};

    // Independent reference: inspect all rows for one project using the original rule.
    fn reference(
        p: Uuid,
        spans: &[CreditSpan],
        findings: &[Finding],
        focused: bool,
    ) -> ProjectEvidence {
        use Reason::*;
        let has = |r| {
            findings
                .iter()
                .any(|f| f.reason == r && f.project == Some(p))
        };
        let reasons: Vec<_> = [ConflictingEventPayload, ClockConflict]
            .into_iter()
            .filter(|&r| has(r))
            .collect();
        if !reasons.is_empty() {
            return ProjectEvidence {
                status: Status::Inconsistent,
                reasons,
            };
        }
        let mine = spans.iter().filter(|s| s.project == p);
        let total: i64 = mine.clone().map(|s| s.credit_ms(s.span)).sum();
        let legacy: i64 = mine
            .filter(|s| s.tier == Some(Tier::Legacy))
            .map(|s| s.credit_ms(s.span))
            .sum();
        let reasons: Vec<_> = [
            (total > 0 && 2 * legacy > total).then_some(LegacyHeartbeat),
            (!focused).then_some(MissingFocus),
            has(SourceExpired).then_some(SourceExpired),
            has(CrossProjectConflict).then_some(CrossProjectConflict),
        ]
        .into_iter()
        .flatten()
        .take(2)
        .collect();
        let status = if reasons.is_empty() {
            Status::Supported
        } else {
            Status::Limited
        };
        ProjectEvidence { status, reasons }
    }

    #[test]
    fn projection_preserves_reason_order_and_rounded_weighted_totals() {
        let reasons = [
            Reason::ClockConflict,
            Reason::SourceExpired,
            Reason::ConflictingEventPayload,
            Reason::CrossProjectConflict,
            Reason::Duplicate,
        ];
        let mut seed = 24u64;
        let mut next = |n| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            ((seed >> 32) as usize) % n
        };
        for i in 0..512 {
            let count = [0, 1, 12, 13, 64, 256, 512, 8][i % 8];
            let id = |p: usize| Uuid::from_u128(1 + p as u128);
            let seen: BTreeSet<_> = (0..count).map(id).collect();
            let focused = seen.iter().copied().filter(|_| next(2) == 0).collect();
            let mut spans = vec![];
            let mut findings = vec![];
            for j in 0..(count + 2) * 3 {
                let project = id(next(count + 2));
                let start = j as i64 * 1000;
                spans.push(CreditSpan {
                    span: Span::new(start, start + next(1000) as i64),
                    project,
                    kind: Kind::Direct,
                    reason: Reason::HumanEdit,
                    tier: [Some(Tier::Direct), Some(Tier::Legacy), None][next(3)],
                    task: None,
                    weight_ppm: [0, 150_000, 999_999, 1_000_000][next(4)],
                });
                if next(2) == 0 {
                    findings.push(Finding {
                        reason: reasons[next(reasons.len())],
                        project: (next(5) != 0).then_some(project),
                        span: None,
                        count: 1,
                    });
                }
            }
            let actual = by_project(&seen, &spans, &findings, &focused);
            assert_eq!(actual.len(), seen.len());
            for p in seen {
                assert_eq!(
                    actual[&p],
                    reference(p, &spans, &findings, focused.contains(&p)),
                    "fixture {i} project {p}"
                );
            }
        }
    }
}
