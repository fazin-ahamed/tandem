// SPDX-License-Identifier: AGPL-3.0-only
//! The allocator against the PRD's own reference code (v3 section 20): 200 generated traces it answered, and its
//! 22 named checks.

use serde_json::Value;
use std::collections::BTreeSet;
use tandem_engine::credit::{
    Candidate, CreditSpan, Kind, Lane, Opportunity, Role, TaskKey, Tier, resolve,
};
use tandem_engine::policy::Allowance;
use tandem_engine::{Policy, Reason, Span};
use uuid::Uuid;

fn project(name: &str) -> Uuid {
    Uuid::from_u128(u128::from(name.as_bytes()[0]))
}

fn human(span: Span, name: &str, task: &str, role: &str, qualified: bool) -> Candidate {
    Candidate {
        span,
        project: project(name),
        tier: Tier::Direct,
        reason: Reason::HumanActivity,
        task: (!task.is_empty()).then(|| task.to_owned()),
        role: match role {
            "direction" => Role::Direction,
            "evaluation" => Role::Evaluation,
            _ => Role::Other,
        },
        qualified,
        click: false,
    }
}

fn opportunity(span: Span, name: &str, task: &str, lane: &str) -> Opportunity {
    let lane = if lane == "waiting" {
        Lane::Waiting
    } else {
        Lane::Agent
    };
    Opportunity {
        span,
        project: project(name),
        task: task.to_owned(),
        lane,
        run_start: span.start,
        run_end: span.end,
    }
}

/// (start, end, project, "human" | "waiting" | "agent"), with identical neighbours joined.
fn shape(spans: &[CreditSpan]) -> Vec<(i64, i64, Uuid, &'static str)> {
    let mut out: Vec<(i64, i64, Uuid, &'static str)> = Vec::new();
    for s in spans {
        let kind = match s.kind {
            Kind::Direct | Kind::Inferred => "human",
            Kind::WaitingAllowance => "waiting",
            Kind::DelegationAllowance => "agent",
        };
        match out.last_mut() {
            Some(last) if last.1 == s.span.start && last.2 == s.project && last.3 == kind => {
                last.1 = s.span.end
            }
            _ => out.push((s.span.start, s.span.end, s.project, kind)),
        }
    }
    out
}

fn policy(name: &str) -> Policy {
    match name {
        "strict" => Policy::strict(),
        "attended" => Policy::attended(),
        _ => Policy::delegated(),
    }
}

#[test]
fn matches_the_reference_on_every_generated_trace() {
    let cases: Value = serde_json::from_str(include_str!("reference/traces.json")).unwrap();
    for (index, case) in cases.as_array().unwrap().iter().enumerate() {
        let rows = |key: &str| case[key].as_array().unwrap().clone();
        let span = |row: &Value| Span::new(row[0].as_i64().unwrap(), row[1].as_i64().unwrap());
        let text = |v: &Value| v.as_str().unwrap().to_owned();
        let mut candidates = Vec::new();
        for row in rows("human") {
            for o in row[2].as_array().unwrap() {
                candidates.push(human(
                    span(&row),
                    &text(&o[0]),
                    &text(&o[1]),
                    &text(&o[2]),
                    o[3].as_bool().unwrap(),
                ));
            }
        }
        let mut opportunities = Vec::new();
        for row in rows("opportunities") {
            for o in row[2].as_array().unwrap() {
                opportunities.push(opportunity(
                    span(&row),
                    &text(&o[0]),
                    &text(&o[1]),
                    &text(&o[2]),
                ));
            }
        }
        let closed: BTreeSet<TaskKey> = rows("closed")
            .iter()
            .map(|k| (project(&text(&k[0])), text(&k[1])))
            .collect();
        let blocked: Vec<Span> = rows("blocked").iter().map(&span).collect();
        // One reference unit is one millisecond here, so its caps are 600 and 1800 units.
        let mut policy = policy(&text(&case["policy"]));
        if let Allowance::TaskLinked(rules) = &mut policy.allowance {
            rules.task_cap_ms = 600;
            rules.daily_cap_ms = 1800;
        }
        let got = shape(&resolve(&candidates, &opportunities, &closed, &blocked, &policy).spans);
        let expected: Vec<(i64, i64, Uuid, &str)> = rows("ledger")
            .iter()
            .map(|row| {
                let kind = match row[2][1].as_str().unwrap() {
                    "human" => "human",
                    "waiting" => "waiting",
                    _ => "agent",
                };
                (
                    span(row).start,
                    span(row).end,
                    project(&text(&row[2][0])),
                    kind,
                )
            })
            .collect();
        assert_eq!(got, expected, "trace {index} ({})", case["policy"]);
    }
}

/// Seconds, as the reference writes its fixtures.
fn s(start: i64, end: i64) -> Span {
    Span::new(start * 1000, end * 1000)
}

struct Case {
    human: Vec<Candidate>,
    opportunities: Vec<Opportunity>,
    closed: BTreeSet<TaskKey>,
    blocked: Vec<Span>,
}

impl Case {
    fn run(&self, name: &str) -> Vec<CreditSpan> {
        resolve(
            &self.human,
            &self.opportunities,
            &self.closed,
            &self.blocked,
            &policy(name),
        )
        .spans
    }
}

fn seconds(spans: &[CreditSpan]) -> i64 {
    spans.iter().map(|c| c.span.len()).sum::<i64>() / 1000
}

fn of(spans: &[CreditSpan], name: &str, kind: Option<Kind>) -> i64 {
    seconds(
        &spans
            .iter()
            .filter(|c| c.project == project(name) && kind.is_none_or(|k| c.kind == k))
            .cloned()
            .collect::<Vec<_>>(),
    )
}

#[test]
fn passes_the_references_22_named_checks() {
    let d = |span| human(span, "A", "x", "direction", true);
    let r = |span| human(span, "A", "x", "evaluation", true);
    let a = |span| opportunity(span, "A", "x", "agent");
    let closed: BTreeSet<TaskKey> = [(project("A"), "x".to_owned())].into();
    let base = || Case {
        human: vec![d(s(0, 900)), r(s(2700, 3600))],
        opportunities: vec![a(s(900, 2700))],
        closed: closed.clone(),
        blocked: vec![],
    };
    let strict = base().run("strict");
    let alt = base().run("delegated");
    // 1, 2
    assert_eq!(seconds(&strict), 1800, "manual/strict human 1800s");
    assert_eq!(seconds(&alt), 2250, "balanced allowance 450s");
    // 3 unclosed, 4 attended excludes agent-only
    assert_eq!(
        seconds(
            &Case {
                closed: BTreeSet::new(),
                ..base()
            }
            .run("delegated")
        ),
        1800
    );
    assert_eq!(seconds(&base().run("attended")), 1800);
    // 5, 6 parallel identical observations
    let mut parallel = base();
    parallel.opportunities = vec![a(s(900, 2700)); 3];
    assert_eq!(parallel.run("delegated"), alt);
    let mut repeated = base();
    repeated.human = [
        repeated.human.clone(),
        repeated.human.clone(),
        repeated.human,
    ]
    .concat();
    assert_eq!(repeated.run("delegated"), alt);
    // 7 all concurrent agent work creates nothing
    let mut concurrent = base();
    concurrent.opportunities = vec![a(s(0, 900)), a(s(2700, 3600))];
    assert_eq!(seconds(&concurrent.run("delegated")), 1800);
    // 8, 9 cross-project human work wins, qualified or not
    for qualified in [true, false] {
        let mut other = base();
        other
            .human
            .push(human(s(900, 2700), "B", "", "other", qualified));
        let got = other.run("delegated");
        assert_eq!(
            of(&got, "A", None),
            1800,
            "cross-project human priority, qualified={qualified}"
        );
    }
    // 10 explicit block
    assert_eq!(
        seconds(
            &Case {
                blocked: vec![s(900, 2700)],
                ..base()
            }
            .run("delegated")
        ),
        1800
    );
    // 11 conflicting project evidence at one moment
    let conflict = Case {
        human: vec![d(s(0, 1)), human(s(0, 1), "B", "", "other", true)],
        opportunities: vec![],
        closed: closed.clone(),
        blocked: vec![],
    };
    assert_eq!(seconds(&conflict.run("strict")), 0);
    // 12 an ambiguous task keeps the human time
    let ambiguous = Case {
        human: vec![d(s(0, 1)), human(s(0, 1), "A", "y", "other", true)],
        opportunities: vec![],
        closed: closed.clone(),
        blocked: vec![],
    };
    assert_eq!(seconds(&ambiguous.run("strict")), 1);
    // 13 two tasks claiming one opportunity
    let mut two = base();
    two.opportunities
        .push(opportunity(s(900, 2700), "B", "y", "agent"));
    assert_eq!(seconds(&two.run("delegated")), 1800);
    // 14 no evaluation
    let unreviewed = Case {
        human: vec![d(s(0, 900))],
        ..base()
    };
    assert_eq!(seconds(&unreviewed.run("delegated")), 900);
    // 15 unrelated support cannot fund the task
    let unrelated = Case {
        human: vec![
            human(s(0, 900), "A", "y", "direction", true),
            r(s(2700, 3600)),
        ],
        ..base()
    };
    assert_eq!(seconds(&unrelated.run("delegated")), 1800);
    // 16 attended allowance bounded
    let waiting = Case {
        opportunities: vec![opportunity(s(900, 2700), "A", "x", "waiting")],
        ..base()
    };
    assert_eq!(seconds(&waiting.run("attended")), 2250);
    // 17 date slices add up to the pinned total
    let slice = |lo, hi| {
        alt.iter()
            .filter_map(|c| c.span.clip(s(lo, hi)))
            .map(|p| p.len())
            .sum::<i64>()
    };
    assert_eq!(
        slice(0, 1800) + slice(1800, 3600),
        alt.iter().map(|c| c.span.len()).sum::<i64>()
    );
    // 18 arrival order
    let mut reversed = base();
    reversed.human.reverse();
    reversed.opportunities.reverse();
    assert_eq!(reversed.run("delegated"), alt);
    // 19 task cap
    let big = Case {
        human: vec![d(s(0, 3600)), r(s(14400, 18000))],
        opportunities: vec![a(s(3600, 14400))],
        closed: closed.clone(),
        blocked: vec![],
    };
    assert_eq!(
        of(&big.run("delegated"), "A", Some(Kind::DelegationAllowance)),
        600
    );
    // 20 overnight
    let overnight = Case {
        human: vec![d(s(0, 600)), r(s(29400, 29520))],
        opportunities: vec![a(s(600, 29400))],
        closed: closed.clone(),
        blocked: vec![],
    };
    assert_eq!(
        of(
            &overnight.run("delegated"),
            "A",
            Some(Kind::DelegationAllowance)
        ),
        180
    );
    // 21 slots outside the direction and evaluation
    let outside = Case {
        opportunities: vec![a(s(4000, 6000))],
        ..base()
    };
    assert_eq!(seconds(&outside.run("delegated")), 1800);
    // 22 daily cap across four tasks
    let mut daily = Case {
        human: vec![],
        opportunities: vec![],
        closed: BTreeSet::new(),
        blocked: vec![],
    };
    for i in 0..4 {
        let (task, start) = (i.to_string(), i * 10_000);
        daily.closed.insert((project("A"), task.clone()));
        daily
            .human
            .push(human(s(start, start + 1200), "A", &task, "direction", true));
        daily.opportunities.push(opportunity(
            s(start + 1200, start + 3600),
            "A",
            &task,
            "agent",
        ));
        daily.human.push(human(
            s(start + 3600, start + 4800),
            "A",
            &task,
            "evaluation",
            true,
        ));
    }
    assert_eq!(
        of(
            &daily.run("delegated"),
            "A",
            Some(Kind::DelegationAllowance)
        ),
        1800
    );
}
