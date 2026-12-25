// SPDX-License-Identifier: AGPL-3.0-only
//! Separate, non-numeric B0 experiment. All IDs are local fixture tokens. Only an authorized
//! native adapter with an explicit relationship could supply these rows. The recorder's list
//! of recently changed files, actor tags, shell status and prompt labels cannot produce them.
use super::guard::{Reason, index};
use std::collections::BTreeMap;
use tandem_events::payload::Outcome;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Grant {
    project: Uuid,
    namespace: u32,
    version: u32,
    epoch: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Subject {
    artifact: u32,
    revision: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Criterion {
    Preexisting,
    AgentProposed,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Job {
    run: u32,
    check: u32,
    criterion_version: u32,
    configuration: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Decision {
    Accepted,
    Rejected,
    Reopened,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fact {
    Offered,
    Observed {
        offer: u32,
        decision: Decision,
    },
    Reported(Decision),
    Started(Job, Criterion),
    Terminal {
        start: u32,
        job: Job,
        outcome: Outcome,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Row {
    grant: Grant,
    subject: Subject,
    occurrence: u32,
    sequence: u32,
    generation: u32,
    fact: Fact,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Receipt {
    // History, never a guess about current use. Keep observed and reported facts distinct.
    decisions: Vec<(u32, Fact)>,
    // Per exact start occurrence, retaining contrary terminal results on the SAME run.
    checks: BTreeMap<u32, Check>,
}

#[derive(Debug, PartialEq, Eq)]
struct Check {
    job: Job,
    origin: Criterion,
    results: Vec<(u32, Outcome)>,
}

/// One owner query for one revision. A signed-off snapshot and source cutoff are different:
/// an earlier action first learned later must not appear in an earlier snapshot.
fn receipt(
    grant: Option<Grant>,
    subject: Subject,
    cutoff: u32,
    snapshot: u32,
    rows: &[Row],
) -> Result<Receipt, Reason> {
    let mut receipt = Receipt::default();
    let Some(grant) = grant else {
        return Ok(receipt);
    };
    let visible = rows
        .iter()
        .filter(|r| r.grant == grant && r.generation <= snapshot && r.sequence <= cutoff);
    let sources = index(visible, |r| r.occurrence)?;
    let mut selected: Vec<_> = sources
        .values()
        .copied()
        .filter(|r| r.subject == subject)
        .collect();
    selected.sort_by_key(|r| (r.sequence, r.occurrence));
    for r in selected {
        let parent = |id| {
            sources
                .get(&id)
                .filter(|p| p.subject == subject && p.sequence < r.sequence)
                .map(|p| p.fact)
        };
        match r.fact {
            Fact::Observed { offer, .. } if parent(offer) == Some(Fact::Offered) => {
                receipt.decisions.push((r.occurrence, r.fact))
            }
            Fact::Reported(_) => receipt.decisions.push((r.occurrence, r.fact)),
            Fact::Terminal {
                start,
                job,
                outcome,
            } => {
                if let Some(Fact::Started(expected, origin)) = parent(start)
                    && expected == job
                {
                    receipt
                        .checks
                        .entry(start)
                        .or_insert_with(|| Check {
                            job,
                            origin,
                            results: vec![],
                        })
                        .results
                        .push((r.occurrence, outcome));
                }
            }
            _ => {}
        }
    }
    Ok(receipt)
}

const OWNER: Grant = Grant {
    project: super::A,
    namespace: 1,
    version: 1,
    epoch: 2,
};
const SUBJECT: Subject = Subject {
    artifact: 7,
    revision: 3,
};
const JOB: Job = Job {
    run: 5,
    check: 9,
    criterion_version: 2,
    configuration: 1,
};

fn row(id: u32, fact: Fact) -> Row {
    Row {
        grant: OWNER,
        subject: SUBJECT,
        occurrence: id,
        sequence: id,
        generation: 1,
        fact,
    }
}

fn terminal(id: u32, start: u32, job: Job, outcome: Outcome) -> Row {
    row(
        id,
        Fact::Terminal {
            start,
            job,
            outcome,
        },
    )
}

fn example() -> Vec<Row> {
    let second = Job {
        run: 6,
        check: 10,
        ..JOB
    };
    let observed = |decision| Fact::Observed { offer: 1, decision };
    vec![
        row(1, Fact::Offered),
        row(2, Fact::Started(JOB, Criterion::AgentProposed)),
        terminal(3, 2, JOB, Outcome::Fail),
        row(4, observed(Decision::Rejected)),
        row(5, Fact::Reported(Decision::Accepted)),
        row(6, observed(Decision::Reopened)),
        row(7, Fact::Started(second, Criterion::Preexisting)),
        terminal(8, 7, second, Outcome::Pass),
        row(9, Fact::Started(Job { run: 7, ..JOB }, Criterion::Unknown)),
    ]
}

pub fn demo() {
    let r = receipt(Some(OWNER), SUBJECT, 9, 1, &example()).unwrap();
    println!(
        "Synthetic revision {}. Historical observations only. No human time or personal attribution.",
        SUBJECT.revision
    );
    for c in r.checks.values() {
        println!(
            "Check {} v{} on configuration {}, run {}, criterion {:?}, observations {:?}",
            c.job.check,
            c.job.criterion_version,
            c.job.configuration,
            c.job.run,
            c.origin,
            c.results
        );
    }
    for (id, decision) in r.decisions {
        println!("Decision {id} {decision:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn query(rows: &[Row]) -> Receipt {
        receipt(Some(OWNER), SUBJECT, 20, 1, rows).unwrap()
    }

    #[test]
    fn project_facts_require_exact_links_and_keep_history() {
        let rows = example();
        let r = query(&rows);
        assert_eq!(r.decisions.len(), 3);
        assert_eq!(r.checks.len(), 2);
        assert_eq!(r.checks[&2].results, [(3, Outcome::Fail)]);
        assert_eq!(r.checks[&2].origin, Criterion::AgentProposed);
        assert_eq!(r.checks[&7].origin, Criterion::Preexisting);
        assert_eq!(
            query(&rows[1..]).decisions,
            [(5, Fact::Reported(Decision::Accepted))]
        );
        for altered in [
            Job { run: 4, ..JOB },
            Job {
                configuration: 4,
                ..JOB
            },
            Job {
                criterion_version: 1,
                ..JOB
            },
            Job { check: 10, ..JOB },
        ] {
            let t = terminal(3, 2, altered, Outcome::Pass);
            assert_eq!(query(&[rows[1], t]), Receipt::default());
        }
        for subject in [
            Subject {
                revision: 4,
                ..SUBJECT
            },
            Subject {
                artifact: 1,
                ..SUBJECT
            },
        ] {
            assert_eq!(
                query(&[
                    rows[1],
                    Row { subject, ..rows[2] },
                    rows[0],
                    Row { subject, ..rows[3] }
                ]),
                Receipt::default()
            );
        }
    }

    #[test]
    fn hidden_or_late_disagreement_cannot_change_a_snapshot() {
        let mut rows = example();
        let r = query(&rows);
        let contradiction = terminal(10, 2, JOB, Outcome::Pass);
        for grant in [
            Grant {
                project: super::super::B,
                ..OWNER
            },
            Grant { epoch: 1, ..OWNER },
            Grant {
                namespace: 3,
                ..OWNER
            },
            Grant {
                version: 2,
                ..OWNER
            },
        ] {
            rows.push(Row {
                grant,
                occurrence: 3,
                ..contradiction
            });
        }
        rows.push(Row {
            generation: 2,
            ..contradiction
        });
        rows.extend(example());
        rows.reverse();
        assert_eq!(r, query(&rows));
        assert_eq!(receipt(None, SUBJECT, 20, 2, &rows), Ok(Receipt::default()));
        assert_eq!(receipt(Some(OWNER), SUBJECT, 9, 2, &rows), Ok(r));
        assert_eq!(
            receipt(Some(OWNER), SUBJECT, 10, 2, &rows).unwrap().checks[&2].results,
            [(3, Outcome::Fail), (10, Outcome::Pass)]
        );
        rows.push(Row {
            occurrence: 3,
            ..contradiction
        });
        assert_eq!(
            receipt(Some(OWNER), SUBJECT, 20, 2, &rows),
            Err(Reason::Conflict)
        );
    }
}
