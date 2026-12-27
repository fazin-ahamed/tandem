// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use ResultKind::{AssertionFailed, Inconclusive, Pass};
use Unresolved::{Binding, Ordering, Provenance, ReportedOnly, Unavailable};

fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

struct Registry(Option<Attempt>);
impl Resolver for Registry {
    fn resolve(&self, scope: Scope, _: i64) -> Option<Attempt> {
        self.0.as_ref().filter(|a| a.choice.scope == scope).cloned()
    }
}

fn trial() -> Attempt {
    let scope = Scope {
        program: id(1),
        member: id(2),
        project: id(3),
        worktree: id(4),
        task: id(5),
        attempt: id(6),
        clock: id(7),
        grant: id(8),
    };
    let check = Check {
        criterion: id(10),
        input: id(11),
        control: id(12),
        configuration: id(13),
    };
    let choice = Record {
        id: id(20),
        scope,
        source: Source::MemberSelection(scope.member),
        roots: vec![id(21)],
        at: 10,
        body: Choice {
            check,
            predictions: [(id(100), true), (id(101), false)],
        },
    };
    let execution = |n: u128, outcome| Record {
        id: id(30 + n),
        scope,
        source: Source::TestRunner(id(99)),
        roots: vec![id(40 + n)],
        at: 15,
        body: Execution {
            choice_id: choice.id,
            check,
            revision: id(100 + n),
            started: 11,
            control: Pass,
            outcome,
        },
    };
    let executions = [execution(0, Pass), execution(1, AssertionFailed)];
    let follow_up = Some(Record {
        id: id(50),
        scope,
        source: Source::MemberFollowUp(scope.member),
        roots: vec![id(51)],
        at: 16,
        body: FollowUp {
            result_id: id(31),
            revision: id(101),
            action: Action::Revise,
        },
    });
    Attempt {
        read_at: 18,
        verified_origin: Origin::AgentSuggestion,
        authorized: Span::new(1, 30),
        choice,
        executions,
        follow_up,
    }
}
fn assess(a: Attempt) -> Result<Receipt, Unresolved> {
    let scope = a.choice.scope;
    compare(&Registry(Some(a)), scope, 17)
}

#[test]
fn informative_failure_is_not_a_claim_of_invention() {
    let mut a = trial();
    let rec = assess(a.clone()).unwrap();
    assert_eq!(rec.proposed_by, Origin::AgentSuggestion);
    assert_eq!(rec.follow_up.unwrap().1.action, Action::Revise);
    a.executions.swap(0, 1);
    assert_eq!(assess(a.clone()).unwrap(), rec);
    a.follow_up = None;
    a.verified_origin = Origin::Unknown;
    a.choice.body.predictions.swap(0, 1);
    a.choice.body.predictions[0].1 = true;
    a.choice.body.predictions[1].1 = false;
    let rec = assess(a).unwrap();
    assert_eq!(rec.follow_up, None);
    assert_eq!(rec.proposed_by, Origin::Unknown);
    assert_eq!(
        rec.observation,
        Observation::Distinct {
            passed: id(100),
            failed: id(101),
            matched_predictions: false
        }
    );
}

#[test]
fn no_client_provenance_or_post_hoc_selection() {
    let a = trial();
    let scope = a.choice.scope;
    let mut registry = Registry(Some(a));
    assert_eq!(compare(&registry, scope, 30), Err(Unavailable));
    assert_eq!(
        compare(
            &registry,
            Scope {
                grant: id(999),
                ..scope
            },
            17
        ),
        Err(Unavailable)
    );
    assert!(compare(&registry, scope, 17).is_ok());
    registry.0 = None; // current grant withdrawn, historical cutoff unchanged
    assert_eq!(compare(&registry, scope, 17), Err(Unavailable));
    let cases: &[(fn(&mut Attempt), Unresolved)] = &[
        (|a| a.read_at = 30, Unavailable),
        (|a| a.read_at = 16, Unavailable),
        (|a| a.choice.source = Source::ReportOnly, ReportedOnly),
        (
            |a| a.choice.source = Source::MemberSelection(id(3)),
            Provenance,
        ),
        (
            |a| a.executions[0].source = Source::ReportOnly,
            ReportedOnly,
        ),
        (
            |a| a.executions[1].source = Source::TestRunner(id(98)),
            Provenance,
        ),
        (|a| a.executions[1].roots.push(id(21)), Provenance),
        (|a| a.executions[0].roots.push(id(41)), Provenance),
        (|a| a.executions[1].roots.clear(), Provenance),
        (|a| a.executions[0].id = id(20), Provenance),
        (|a| a.choice.body.predictions[1].1 = true, Binding),
        (|a| a.choice.at = 11, Ordering),
        (|a| a.executions[0].at = 9, Ordering),
        (|a| a.executions[0].body.started = 9, Ordering),
        (|a| a.executions[1].at = 18, Ordering),
        (
            |a| a.executions[1].body.outcome = Inconclusive,
            Unresolved::Inconclusive,
        ),
        (
            |a| a.executions[0].body.control = AssertionFailed,
            Unresolved::Inconclusive,
        ),
        (|a| a.executions[1].body.choice_id = id(27), Binding),
        (|a| a.executions[1].body.check.input = id(10), Binding),
        (
            |a| a.executions[0].body.check.configuration = id(14),
            Binding,
        ),
        (|a| a.executions[1].body.check.control = id(11), Binding),
        (|a| a.executions[1].body.revision = id(100), Binding),
        (|a| a.executions[1].scope.project = id(51), Binding),
        (|a| a.executions[1].scope.member = id(51), Binding),
        (|a| a.executions[1].scope.program = id(51), Binding),
        (|a| a.executions[1].scope.worktree = id(51), Binding),
        (|a| a.executions[0].scope.task = id(51), Binding),
        (|a| a.executions[0].scope.clock = id(51), Binding),
        (|a| a.executions[0].scope.attempt = id(51), Binding),
        (|a| a.executions[0].scope.grant = id(51), Binding),
        (
            |a| a.follow_up.as_mut().unwrap().roots.push(id(40)),
            Provenance,
        ),
        (|a| a.follow_up.as_mut().unwrap().at = 15, Ordering),
        (
            |a| a.follow_up.as_mut().unwrap().body.revision = id(100),
            Binding,
        ),
        (
            |a| a.follow_up.as_mut().unwrap().body.result_id = id(30),
            Binding,
        ),
    ];
    for (i, (mutate, why)) in cases.iter().enumerate() {
        let mut a = trial();
        mutate(&mut a);
        assert_eq!(assess(a), Err(*why), "case {i}");
    }
}

// Fixed, reviewed executable alternatives. The resolver never runs a command
// from a receipt. Both revisions must satisfy a common control independently.
#[test]
fn paired_executable_conditions() {
    type Pair = fn(i32) -> [bool; 2];
    let tasks: [Pair; 4] = [
        |x| [x < 8, x <= 8],                    // exclusive vs inclusive end
        |x| [x / 10 == 0, (x + 5) / 10 == 0],   // truncate vs nearest
        |x| [x % 3 == 0, x % 2 == 0],           // two different filters
        |x| [x <= 7, x & 7 == x.rem_euclid(8)], // reject vs wrap out-of-range index
    ];
    let outcome = |ok| if ok { Pass } else { AssertionFailed };
    let (mut distinct, mut failed_first, mut equal) = (0, 0, 0);
    for (i, task) in tasks.into_iter().enumerate() {
        for x in 1..=16 {
            let mut a = trial();
            a.follow_up = None;
            let n = 1000 + 100 * i as u128 + 5 * x as u128;
            a.choice.scope.attempt = id(n);
            a.choice.id = id(n + 1);
            a.choice.body.check.input = id(200 + x as u128);
            a.choice.body.check.criterion = id(300 + i as u128);
            let control = task(0);
            let results = task(x);
            for (j, r) in a.executions.iter_mut().enumerate() {
                r.scope = a.choice.scope;
                r.id = id(n + 2 + j as u128);
                r.body.choice_id = a.choice.id;
                r.body.check = a.choice.body.check;
                r.body.control = outcome(control[j]);
                r.body.outcome = outcome(results[j]);
            }
            let rec = assess(a).unwrap();
            assert_eq!(rec.predictions, [(id(100), true), (id(101), false)]);
            if results[0] == results[1] {
                equal += 1;
                assert_eq!(
                    rec.observation,
                    Observation::SameResult(outcome(results[0]))
                );
            } else {
                distinct += 1;
                failed_first += i32::from(!results[0]);
                assert!(
                    matches!(rec.observation,Observation::Distinct{matched_predictions,..} if matched_predictions==results[0])
                );
            }
        }
    }
    eprintln!(
        "64 paired conditions: {distinct} distinguishing, {failed_first} failed first revision, {equal} same result"
    );
    assert_eq!((distinct, failed_first, equal), (24, 16, 40));
}
