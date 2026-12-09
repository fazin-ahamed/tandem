// SPDX-License-Identifier: AGPL-3.0-only
//! Tandem's one productive-time calculation. Same events, policy and cutoff give the same ledger, whatever order
//! they arrived in. The server and the recorder both use this crate, so there is one implementation of the rules.

pub mod checkpoint;
pub mod credit;
pub mod loops;
pub mod policy;
pub mod prior;
pub mod reason;
pub mod reconstruct;
pub mod span;
pub mod weighted;

pub use credit::{Conflict, CreditSpan, Kind, Tier, share_ms};
pub use policy::{Approval, Policy};
pub use reason::Reason;
pub use reconstruct::Run;
pub use span::{DAY_MS, Span, union};
pub use weighted::{
    Allocation, AllocationConflict, ConflictKind, EstimateSegment, HardGate, LaneKind, LaneMass,
    LanePolicy, PPM_SCALE, WeightedError, WeightedLedger, WeightedSpan, WeightedTotals, allocate,
    mass_to_ppm,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use tandem_events::Event;
use uuid::Uuid;

/// Bump on any change that can alter a ledger. It is part of every ledger digest.
pub const ENGINE_VERSION: &str = "1.3.1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub reason: Reason,
    pub project: Option<Uuid>,
    pub span: Option<Span>,
    pub count: u32,
}

/// How much the records can support a project's figure. It is coverage, never a verdict about a person.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Supported,
    Limited,
    Inconsistent,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectEvidence {
    pub status: Status,
    /// At most the two most important reasons for the status.
    pub reasons: Vec<Reason>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ledger {
    pub engine_version: String,
    pub policy_id: String,
    pub policy_digest: String,
    pub metric_definition: String,
    pub cutoff_ms: i64,
    /// Credited time. No two spans overlap, even across projects.
    pub spans: Vec<CreditSpan>,
    pub runs: Vec<Run>,
    /// Union of agent execution per project, whatever the policy credits.
    pub agent_wall: BTreeMap<Uuid, Vec<Span>>,
    pub conflicts: Vec<Conflict>,
    pub findings: Vec<Finding>,
    pub projects: BTreeMap<Uuid, ProjectEvidence>,
    pub digest: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Totals {
    pub credit_ms: i64,
    pub direct_ms: i64,
    pub inferred_ms: i64,
    pub allowance_ms: i64,
    /// Diagnostics. Agent time overlaps human time and must never be added to it.
    pub agent_wall_ms: i64,
    pub agent_alongside_ms: i64,
}

impl Totals {
    /// API seconds: summed in milliseconds first, floored once per query.
    pub fn seconds(&self) -> i64 {
        self.credit_ms / 1000
    }
}

impl Ledger {
    /// Puts another estimator's credit in place of the rules', and restates everything derived from the credit: the
    /// estimator's name, the integrity digest, and the one evidence reason that is read off credited spans.
    pub fn replace_credit(&mut self, spans: Vec<CreditSpan>, estimator: &str) {
        self.spans = spans;
        self.engine_version = format!("{} {estimator}", self.engine_version);
        let mut hash = Sha256::new();
        hash.update(self.digest.as_bytes());
        hash.update(self.engine_version.as_bytes());
        hash.update(serde_json::to_vec(&self.spans).expect("spans serialize"));
        self.digest = format!("sha256:{:x}", hash.finalize());
        for evidence in self.projects.values_mut() {
            evidence.reasons.retain(|r| *r != Reason::LegacyHeartbeat);
            if evidence.status == Status::Limited && evidence.reasons.is_empty() {
                evidence.status = Status::Supported;
            }
        }
    }

    pub fn totals(&self, project: Option<Uuid>, window: Span) -> Totals {
        let mut totals = Totals::default();
        let mine = |p: Uuid| project.is_none_or(|want| want == p);
        let mut human = Vec::new();
        for credit in self.spans.iter().filter(|c| mine(c.project)) {
            let Some(part) = credit.span.clip(window) else {
                continue;
            };
            let ms = credit.credit_ms(window);
            totals.credit_ms += ms;
            match credit.kind {
                Kind::Direct => totals.direct_ms += ms,
                Kind::Inferred => totals.inferred_ms += ms,
                Kind::WaitingAllowance | Kind::DelegationAllowance => totals.allowance_ms += ms,
            }
            if credit.kind.is_human() {
                human.push((credit, part));
            }
        }
        for (_, wall) in self.agent_wall.iter().filter(|(p, _)| mine(**p)) {
            totals.agent_wall_ms += wall
                .iter()
                .filter_map(|s| s.clip(window))
                .map(|s| s.len())
                .sum::<i64>();
        }
        for (credit, part) in human {
            if let Some(wall) = self.agent_wall.get(&credit.project) {
                let alongside = wall.iter().filter_map(|w| part.clip(*w));
                totals.agent_alongside_ms +=
                    alongside.map(|part| credit.credit_ms(part)).sum::<i64>();
            }
        }
        totals
    }

    /// Totals per UTC day inside the window. Days with nothing are left out.
    pub fn daily(&self, project: Option<Uuid>, window: Span) -> BTreeMap<i64, Totals> {
        let mut days = BTreeMap::new();
        let mut day = window.start.div_euclid(DAY_MS);
        while day * DAY_MS < window.end {
            if let Some(part) = Span::new(day * DAY_MS, (day + 1) * DAY_MS).clip(window) {
                let totals = self.totals(project, part);
                if totals != Totals::default() {
                    days.insert(day, totals);
                }
            }
            day += 1;
        }
        days
    }
}

/// Identifies distinct observed inputs, including conflicts; it does not claim those observations are true.
pub fn input_digest(events: &[Event], cutoff_ms: i64) -> String {
    input_digest_of(
        events
            .iter()
            .filter(|event| event.envelope.occurred_at_ms <= cutoff_ms)
            .map(Event::digest),
    )
}

/// The same reference from the event digests alone, for a caller that did not load the events.
pub fn input_digest_of(inputs: impl IntoIterator<Item = [u8; 32]>) -> String {
    let inputs: BTreeSet<[u8; 32]> = inputs.into_iter().collect();
    let mut hash = Sha256::new();
    hash.update(b"tandem-input-v1\0");
    for input in inputs {
        hash.update(input);
    }
    format!("sha256:{:x}", hash.finalize())
}

/// One delivery of each event in canonical order, with what was dropped and why.
fn ordered_events(events: &[Event], cutoff_ms: i64) -> (Vec<(&Event, [u8; 32])>, Vec<Finding>) {
    let mut findings = Vec::new();

    // One delivery of each event. The same ID with different contents is a conflict: neither is trusted.
    let mut by_id: BTreeMap<(Uuid, Uuid), (&Event, [u8; 32], BTreeSet<Option<Uuid>>, u32)> =
        BTreeMap::new();
    for event in events
        .iter()
        .filter(|e| e.envelope.occurred_at_ms <= cutoff_ms)
    {
        let key = (event.envelope.device_id, event.envelope.event_id);
        let digest = event.digest();
        by_id
            .entry(key)
            .and_modify(|(first, seen, conflicted_projects, copies)| {
                if *seen != digest {
                    conflicted_projects
                        .extend([first.envelope.project_id, event.envelope.project_id]);
                }
                *copies += 1;
            })
            .or_insert((event, digest, BTreeSet::new(), 0));
    }
    let mut kept: Vec<(&Event, [u8; 32])> = Vec::with_capacity(by_id.len());
    for (event, digest, conflicted_projects, copies) in by_id.into_values() {
        let project = event.envelope.project_id;
        if !conflicted_projects.is_empty() {
            findings.extend(conflicted_projects.into_iter().map(|project| Finding {
                reason: Reason::ConflictingEventPayload,
                project,
                span: None,
                count: 1,
            }));
        } else {
            if copies > 0 {
                findings.push(Finding {
                    reason: Reason::Duplicate,
                    project,
                    span: None,
                    count: copies,
                });
            }
            kept.push((event, digest));
        }
    }
    kept.sort_by_key(|(e, _)| {
        let env = &e.envelope;
        (
            env.occurred_at_ms,
            env.device_id,
            env.sequence,
            env.event_id,
        )
    });
    (kept, findings)
}

/// The canonical computation. `events` may repeat and arrive in any order; they belong to one person.
pub fn compute(events: &[Event], policy: &Policy, cutoff_ms: i64) -> Ledger {
    let (kept, mut findings) = ordered_events(events, cutoff_ms);
    findings.extend(clock_conflicts(&kept, policy.evidence.clock_tolerance_ms));
    let ordered: Vec<&Event> = kept.iter().map(|(e, _)| *e).collect();

    let built = reconstruct::reconstruct(&ordered, policy, cutoff_ms);
    let resolution = credit::resolve(
        &built.candidates,
        &built.opportunities,
        &built.closed,
        &[],
        policy,
    );

    for conflict in &resolution.conflicts {
        for project in &conflict.projects {
            findings.push(Finding {
                reason: Reason::CrossProjectConflict,
                project: Some(*project),
                span: Some(conflict.span),
                count: 1,
            });
        }
    }
    for ((project, _), span) in &resolution.pending {
        findings.push(Finding {
            reason: Reason::TaskPendingEval,
            project: Some(*project),
            span: Some(*span),
            count: 1,
        });
    }
    if matches!(policy.allowance, policy::Allowance::Diminishing(_)) {
        for run in &built.runs {
            if run.ended && !run.progress {
                findings.push(Finding {
                    reason: Reason::NoProgress,
                    project: Some(run.project),
                    span: run.active.first().copied(),
                    count: 1,
                });
            }
            for span in &run.repeated {
                findings.push(Finding {
                    reason: Reason::RepeatedOperation,
                    project: Some(run.project),
                    span: Some(*span),
                    count: 1,
                });
            }
        }
    }
    for run in built.runs.iter().filter(|r| r.uncertain_tail) {
        findings.push(Finding {
            reason: Reason::SourceExpired,
            project: Some(run.project),
            span: run.active.last().copied(),
            count: 1,
        });
    }

    let mut agent_wall: BTreeMap<Uuid, Vec<Span>> = BTreeMap::new();
    for run in &built.runs {
        agent_wall
            .entry(run.project)
            .or_default()
            .extend(&run.active);
    }
    for wall in agent_wall.values_mut() {
        *wall = union(wall.drain(..));
    }

    let seen: BTreeSet<Uuid> = ordered
        .iter()
        .filter_map(|e| e.envelope.project_id)
        .collect();
    let projects = seen
        .iter()
        .map(|&project| {
            (
                project,
                evidence(project, &resolution.spans, &findings, &built.focus_seen),
            )
        })
        .collect();

    sort_findings(&mut findings);

    let mut ledger = Ledger {
        engine_version: ENGINE_VERSION.to_owned(),
        policy_id: policy.id.clone(),
        policy_digest: policy.digest(),
        metric_definition: policy.metric_definition.clone(),
        cutoff_ms,
        spans: resolution.spans,
        runs: built.runs,
        agent_wall,
        conflicts: resolution.conflicts,
        findings,
        projects,
        digest: String::new(),
    };
    ledger.digest = ledger_digest(&ledger, kept.iter().map(|(_, d)| *d).collect());
    ledger
}

pub(crate) fn sort_findings(findings: &mut [Finding]) {
    findings.sort_by(|a, b| checkpoint::finding_key(a).cmp(&checkpoint::finding_key(b)));
}

fn clock_conflicts(events: &[(&Event, [u8; 32])], tolerance: i64) -> Vec<Finding> {
    let mut boots: BTreeMap<(Uuid, Uuid), Vec<(u64, i64, Option<Uuid>)>> = BTreeMap::new();
    for (event, _) in events {
        let env = &event.envelope;
        if let Some(mono) = env.monotonic_ms {
            boots
                .entry((env.device_id, env.boot_id))
                .or_default()
                .push((mono, env.occurred_at_ms, env.project_id));
        }
    }
    let mut findings = Vec::new();
    for mut times in boots.into_values() {
        times.sort_unstable_by_key(|t| (t.0, t.1));
        // Wall time may run ahead of a clock that stops during sleep, but it must not run backwards.
        if let Some(back) = times.windows(2).find(|w| w[1].1 < w[0].1 - tolerance) {
            findings.push(Finding {
                reason: Reason::ClockConflict,
                project: back[1].2,
                span: None,
                count: 1,
            });
        }
    }
    findings
}

fn evidence(
    project: Uuid,
    spans: &[CreditSpan],
    findings: &[Finding],
    focus_seen: &BTreeSet<Uuid>,
) -> ProjectEvidence {
    let has = |reason: Reason| {
        findings
            .iter()
            .any(|f| f.reason == reason && f.project == Some(project))
    };
    let inconsistent: Vec<Reason> = [Reason::ConflictingEventPayload, Reason::ClockConflict]
        .into_iter()
        .filter(|r| has(*r))
        .collect();
    if !inconsistent.is_empty() {
        return ProjectEvidence {
            status: Status::Inconsistent,
            reasons: inconsistent,
        };
    }
    let mine: Vec<&CreditSpan> = spans.iter().filter(|s| s.project == project).collect();
    let whole = |s: &&CreditSpan| s.credit_ms(s.span);
    let credit: i64 = mine.iter().map(whole).sum();
    let legacy: i64 = mine
        .iter()
        .filter(|s| s.tier == Some(Tier::Legacy))
        .map(whole)
        .sum();
    let mut reasons = Vec::new();
    if credit > 0 && legacy * 2 > credit {
        reasons.push(Reason::LegacyHeartbeat);
    }
    if !focus_seen.contains(&project) {
        reasons.push(Reason::MissingFocus);
    }
    if has(Reason::SourceExpired) {
        reasons.push(Reason::SourceExpired);
    }
    if has(Reason::CrossProjectConflict) {
        reasons.push(Reason::CrossProjectConflict);
    }
    reasons.truncate(2);
    ProjectEvidence {
        status: if reasons.is_empty() {
            Status::Supported
        } else {
            Status::Limited
        },
        reasons,
    }
}

/// An integrity reference over the exact inputs, policy, engine and result. Not proof that anyone worked.
pub(crate) fn ledger_digest(ledger: &Ledger, mut inputs: Vec<[u8; 32]>) -> String {
    let mut hash = Sha256::new();
    for part in [&ledger.engine_version, &ledger.policy_digest] {
        hash.update(part.as_bytes());
        hash.update([0]);
    }
    hash.update(ledger.cutoff_ms.to_be_bytes());
    inputs.sort_unstable();
    for input in inputs {
        hash.update(input);
    }
    hash.update(serde_json::to_vec(&ledger.spans).expect("spans serialize"));
    format!("sha256:{:x}", hash.finalize())
}
