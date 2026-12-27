// SPDX-License-Identifier: AGPL-3.0-only
//! Optional, private comparison of two preselected behaviors. This module
//! cannot create ledger events, authorize a reader or execute a check.
use crate::Span;
use uuid::Uuid;

/// Opaque, purpose-scoped identifiers. The clock is a common ordering domain,
/// not a wall timestamp supplied independently by each producer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scope {
    pub program: Uuid,
    pub member: Uuid,
    pub project: Uuid,
    pub worktree: Uuid,
    pub task: Uuid,
    pub attempt: Uuid,
    pub clock: Uuid,
    pub grant: Uuid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Member,
    AgentSuggestion,
    Report,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    MemberSelection(Uuid),
    TestRunner(Uuid),
    MemberFollowUp(Uuid),
    ReportOnly,
}

/// From the resolver's authority and provenance registry, never from fields on
/// the proposed observation. Roots are ultimate upstream observations, not
/// connector, transport, alias, signature or source-family identifiers.
#[derive(Clone, Debug)]
pub struct Record<T> {
    pub id: Uuid,
    pub scope: Scope,
    pub source: Source,
    pub roots: Vec<Uuid>,
    pub at: i64,
    pub body: T,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Check {
    pub criterion: Uuid,
    pub input: Uuid,
    pub control: Uuid,
    pub configuration: Uuid,
}

#[derive(Clone, Copy, Debug)]
pub struct Choice {
    pub check: Check,
    /// Each prediction is whether this named revision satisfies the criterion.
    pub predictions: [(Uuid, bool); 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResultKind {
    Pass,
    /// The exact preselected assertion failed on the named input and build.
    AssertionFailed,
    /// Includes unrelated suite failures, cached controls on other builds,
    /// setup failures, timeouts, and ambiguous or missing results.
    Inconclusive,
}

#[derive(Clone, Copy, Debug)]
pub struct Execution {
    pub choice_id: Uuid,
    pub check: Check,
    pub revision: Uuid,
    pub started: i64,
    pub control: ResultKind,
    pub outcome: ResultKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Retain,
    Reject,
    Revise,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FollowUp {
    pub result_id: Uuid,
    pub revision: Uuid,
    pub action: Action,
}

/// A single coherent, complete snapshot. The resolver must reject revocation,
/// hidden competing attempts, ambiguous ordering, noncanonical or conflicting
/// bodies, and missing/expired authorization before disclosing this record.
#[derive(Clone, Debug)]
pub struct Attempt {
    /// Trusted current clock in the grant's time domain. The query's as_of
    /// is only an evidence cutoff and cannot restore an expired grant.
    pub read_at: i64,
    pub authorized: Span,
    /// Resolved separately from the choice. A user assertion alone can
    /// establish Report at most. Missing proposal evidence means Unknown.
    pub verified_origin: Origin,
    pub choice: Record<Choice>,
    pub executions: [Record<Execution>; 2],
    pub follow_up: Option<Record<FollowUp>>,
}

/// Implement only inside a trusted connector. Recheck the authenticated
/// requester's grant and exact purpose on *every* read. Resolve immutable
/// choice and test bodies, observed capabilities, lineage, actual tested
/// snapshots and invocation order independently of the requester. Return None
/// if any cannot be established. There is no network implementation.
pub trait Resolver {
    fn resolve(&self, scope: Scope, as_of: i64) -> Option<Attempt>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unresolved {
    Unavailable,
    ReportedOnly,
    Provenance,
    Ordering,
    Binding,
    Inconclusive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Observation {
    SameResult(ResultKind),
    Distinct {
        passed: Uuid,
        failed: Uuid,
        matched_predictions: bool,
    },
}

/// A scoped observation about one comparison. No duration, grade, assertion
/// of authorship, or conclusion about understanding or intent.
#[derive(Debug, PartialEq, Eq)]
pub struct Receipt {
    pub scope: Scope,
    pub choice_id: Uuid,
    pub check: Check,
    pub proposed_by: Origin,
    pub selected_by: Uuid,
    pub executed_by: Uuid,
    /// In precommitted order, including when both checks pass or both fail.
    pub predictions: [(Uuid, bool); 2],
    pub result_ids: [Uuid; 2],
    pub observation: Observation,
    pub follow_up: Option<(Uuid, FollowUp)>,
}

fn validate<T>(
    record: &Record<T>,
    scope: Scope,
    allowed: Span,
    as_of: i64,
) -> Result<(), Unresolved> {
    if record.scope != scope || record.id.is_nil() {
        return Err(Unresolved::Binding);
    }
    if !allowed.contains(record.at) || record.at > as_of {
        return Err(Unresolved::Ordering);
    }
    if record.source == Source::ReportOnly {
        return Err(Unresolved::ReportedOnly);
    }
    if record.roots.is_empty() || record.roots.len() > 32 || record.roots.iter().any(Uuid::is_nil) {
        return Err(Unresolved::Provenance);
    }
    Ok(())
}

fn independent<T, U>(a: &Record<T>, b: &Record<U>) -> bool {
    a.id != b.id && !a.roots.iter().any(|root| b.roots.contains(root))
}

pub fn compare(resolver: &impl Resolver, scope: Scope, as_of: i64) -> Result<Receipt, Unresolved> {
    use Unresolved::*;
    if [
        scope.program,
        scope.member,
        scope.project,
        scope.worktree,
        scope.task,
        scope.attempt,
        scope.clock,
        scope.grant,
    ]
    .iter()
    .any(Uuid::is_nil)
    {
        return Err(Binding);
    }
    let Attempt {
        read_at,
        verified_origin,
        authorized,
        choice,
        executions,
        follow_up,
    } = resolver.resolve(scope, as_of).ok_or(Unavailable)?;
    if authorized.start < 0
        || !authorized.contains(as_of)
        || !authorized.contains(read_at)
        || as_of > read_at
    {
        return Err(Unavailable);
    }
    validate(&choice, scope, authorized, as_of)?;
    if choice.source != Source::MemberSelection(scope.member) {
        return Err(Provenance);
    }
    let Choice {
        check,
        predictions: [(first, p), (second, q)],
    } = choice.body;
    if [
        check.criterion,
        check.input,
        check.control,
        check.configuration,
        first,
        second,
    ]
    .iter()
    .any(Uuid::is_nil)
        || check.input == check.control
        || first == second
        || p == q
    {
        return Err(Binding);
    }
    for x in &executions {
        validate(x, scope, authorized, as_of)?;
        if !independent(&choice, x) {
            return Err(Provenance);
        }
        if x.body.check != check || x.body.choice_id != choice.id {
            return Err(Binding);
        }
        if x.body.started <= choice.at || x.at < x.body.started {
            return Err(Ordering);
        }
        if x.body.control != ResultKind::Pass || x.body.outcome == ResultKind::Inconclusive {
            return Err(Inconclusive);
        }
    }
    let [mut a, mut b] = executions;
    if b.body.revision == first {
        std::mem::swap(&mut a, &mut b);
    }
    if (a.body.revision, b.body.revision) != (first, second) {
        return Err(Binding);
    }
    let Source::TestRunner(runner) = a.source else {
        return Err(Provenance);
    };
    if runner.is_nil() || runner == scope.member || a.source != b.source || !independent(&a, &b) {
        return Err(Provenance);
    }
    let later = if let Some(action) = follow_up {
        validate(&action, scope, authorized, as_of)?;
        if action.at <= a.at.max(b.at) {
            return Err(Ordering);
        }
        if action.source != Source::MemberFollowUp(scope.member)
            || !independent(&action, &choice)
            || !independent(&action, &a)
            || !independent(&action, &b)
        {
            return Err(Provenance);
        }
        if ![&a, &b]
            .iter()
            .any(|x| action.body.result_id == x.id && action.body.revision == x.body.revision)
        {
            return Err(Binding);
        }
        Some((action.id, action.body))
    } else {
        None
    };
    let observation = if a.body.outcome == b.body.outcome {
        Observation::SameResult(a.body.outcome)
    } else {
        let pass = a.body.outcome == ResultKind::Pass;
        let (passed, failed) = if pass {
            (first, second)
        } else {
            (second, first)
        };
        Observation::Distinct {
            passed,
            failed,
            matched_predictions: pass == p,
        }
    };
    Ok(Receipt {
        scope,
        choice_id: choice.id,
        check,
        proposed_by: verified_origin,
        predictions: choice.body.predictions,
        selected_by: scope.member,
        executed_by: runner,
        result_ids: [a.id, b.id],
        observation,
        follow_up: later,
    })
}

#[cfg(test)]
mod tests;
