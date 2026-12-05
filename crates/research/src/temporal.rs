// SPDX-License-Identifier: AGPL-3.0-only

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};
use tandem_events::Slug;

pub const MAX_NODES: u16 = 256;
pub const MAX_CONSTRAINTS: usize = 1_024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Premise {
    SyntheticBound,
    ReportedClock,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Constraint {
    pub id: Slug,
    pub source_id: Slug,
    pub from: u16,
    pub to: u16,
    pub lower_ms: Option<i64>,
    pub upper_ms: Option<i64>,
    pub premise: Premise,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Network {
    pub version: u32,
    pub synthetic_only: bool,
    pub nodes: u16,
    pub constraints: Vec<Constraint>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub edge_visits: u32,
    pub timeout_ms: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            edge_visits: 1_000_000,
            timeout_ms: 100,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unknown {
    ResourceLimit,
    Timeout,
    UnboundedClock,
    NoAdmittedPremises,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case", deny_unknown_fields)]
pub enum Outcome {
    CompatibleUnderPremises,
    Contradiction {
        constraint_ids: Vec<Slug>,
        subset_minimal: bool,
    },
    Unknown {
        reason: Unknown,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Assessment {
    pub result: Outcome,
    pub omitted: Vec<Slug>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub version: u32,
    pub input_digest: String,
    pub network: Network,
    pub limits: Limits,
    pub edge_visits: u32,
    pub admitted: Assessment,
    pub including_reported_clocks: Assessment,
}

struct Budget {
    remaining: u32,
    started: Instant,
    timeout: Duration,
}

impl Budget {
    fn visit(&mut self) -> std::result::Result<(), Unknown> {
        if self.started.elapsed() >= self.timeout {
            return Err(Unknown::Timeout);
        }
        if self.remaining == 0 {
            return Err(Unknown::ResourceLimit);
        }
        self.remaining -= 1;
        Ok(())
    }
}

struct Edge {
    from: usize,
    to: usize,
    upper: i128,
    constraint: usize,
}

fn solve(
    nodes: usize,
    edges: &[Edge],
    budget: &mut Budget,
) -> std::result::Result<Option<BTreeSet<usize>>, Unknown> {
    let mut distances = vec![0_i128; nodes];
    let mut parents: Vec<Option<usize>> = vec![None; nodes];
    let mut changed = None;
    for _ in 0..nodes {
        changed = None;
        for (index, edge) in edges.iter().enumerate() {
            budget.visit()?;
            let candidate = distances[edge.from] + edge.upper;
            if candidate < distances[edge.to] {
                distances[edge.to] = candidate;
                parents[edge.to] = Some(index);
                changed = Some(edge.to);
            }
        }
        if changed.is_none() {
            return Ok(None);
        }
    }
    let mut node = changed.expect("a final relaxation identifies a negative cycle");
    for _ in 0..nodes {
        budget.visit()?;
        node = edges[parents[node].expect("a negative cycle has predecessor edges")].from;
    }
    let start = node;
    let mut subset = BTreeSet::new();
    loop {
        budget.visit()?;
        let edge = &edges[parents[node].expect("cycle predecessor")];
        subset.insert(edge.constraint);
        node = edge.from;
        if node == start {
            return Ok(Some(subset));
        }
    }
}

fn assess(network: &Network, include_reported: bool, budget: &mut Budget) -> Assessment {
    let mut edges = Vec::new();
    let mut omitted = Vec::new();
    let mut unbounded = false;
    for (index, constraint) in network.constraints.iter().enumerate() {
        if !include_reported && constraint.premise == Premise::ReportedClock {
            omitted.push(constraint.id.clone());
            continue;
        }
        let (Some(lower), Some(upper)) = (constraint.lower_ms, constraint.upper_ms) else {
            omitted.push(constraint.id.clone());
            unbounded = true;
            continue;
        };
        edges.push(Edge {
            from: constraint.from.into(),
            to: constraint.to.into(),
            upper: upper.into(),
            constraint: index,
        });
        edges.push(Edge {
            from: constraint.to.into(),
            to: constraint.from.into(),
            upper: -i128::from(lower),
            constraint: index,
        });
    }
    let result = if edges.is_empty() {
        Outcome::Unknown {
            reason: if unbounded {
                Unknown::UnboundedClock
            } else {
                Unknown::NoAdmittedPremises
            },
        }
    } else {
        match solve(network.nodes.into(), &edges, budget) {
            Ok(Some(subset)) => Outcome::Contradiction {
                constraint_ids: subset
                    .into_iter()
                    .map(|index| network.constraints[index].id.clone())
                    .collect(),
                subset_minimal: false,
            },
            Ok(None) if unbounded => Outcome::Unknown {
                reason: Unknown::UnboundedClock,
            },
            Ok(None) => Outcome::CompatibleUnderPremises,
            Err(reason) => Outcome::Unknown { reason },
        }
    };
    Assessment { result, omitted }
}

pub fn analyze(mut network: Network, limits: Limits) -> Result<Report> {
    ensure!(
        network.version == 1 && network.synthetic_only,
        "only version 1 synthetic networks are accepted"
    );
    ensure!(
        limits.edge_visits <= 1_000_000 && limits.timeout_ms <= 100,
        "temporal budget exceeds the interactive bound"
    );
    ensure!(network.nodes > 0, "a network needs at least one node");
    let mut ids = BTreeSet::new();
    for constraint in &network.constraints {
        ensure!(
            ids.insert(constraint.id.as_str()),
            "duplicate constraint identity"
        );
        ensure!(
            constraint.from < network.nodes && constraint.to < network.nodes,
            "unknown temporal node"
        );
        if let (Some(lower), Some(upper)) = (constraint.lower_ms, constraint.upper_ms) {
            ensure!(lower <= upper, "invalid temporal interval");
        }
    }
    network
        .constraints
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    let mut digest = Sha256::new();
    digest.update(b"tandem-synthetic-temporal-v1\0");
    digest.update(serde_json::to_vec(&network)?);
    let mut budget = Budget {
        remaining: limits.edge_visits,
        started: Instant::now(),
        timeout: Duration::from_millis(limits.timeout_ms),
    };
    let (admitted, including_reported_clocks) =
        if network.nodes > MAX_NODES || network.constraints.len() > MAX_CONSTRAINTS {
            let unknown = Assessment {
                result: Outcome::Unknown {
                    reason: Unknown::ResourceLimit,
                },
                omitted: Vec::new(),
            };
            (unknown.clone(), unknown)
        } else {
            let admitted = assess(&network, false, &mut budget);
            let conditional = assess(&network, true, &mut budget);
            (admitted, conditional)
        };
    Ok(Report {
        version: 1,
        input_digest: format!("sha256:{:x}", digest.finalize()),
        network,
        limits,
        edge_visits: limits.edge_visits - budget.remaining,
        admitted,
        including_reported_clocks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge(id: &str, from: u16, to: u16, lower: i64, upper: i64) -> Constraint {
        Constraint {
            id: Slug::new(id).unwrap(),
            source_id: Slug::new("fixture").unwrap(),
            from,
            to,
            lower_ms: Some(lower),
            upper_ms: Some(upper),
            premise: Premise::SyntheticBound,
        }
    }

    fn network(constraints: Vec<Constraint>) -> Network {
        Network {
            version: 1,
            synthetic_only: true,
            nodes: 3,
            constraints,
        }
    }

    #[test]
    fn contradictory_bounds_return_a_replayable_bounded_subset() {
        let input = network(vec![
            edge("a", 0, 1, 10, 20),
            edge("b", 1, 2, 10, 20),
            edge("c", 0, 2, 0, 5),
            edge("unrelated", 0, 1, -100, 100),
        ]);
        let report = analyze(input.clone(), Limits::default()).unwrap();
        let Outcome::Contradiction {
            constraint_ids,
            subset_minimal,
        } = &report.admitted.result
        else {
            panic!("{report:?}")
        };
        assert!(!subset_minimal);
        assert_eq!(
            constraint_ids.iter().map(Slug::as_str).collect::<Vec<_>>(),
            ["a", "b", "c"]
        );
        let mut subset = input.clone();
        subset
            .constraints
            .retain(|constraint| constraint_ids.contains(&constraint.id));
        assert!(matches!(
            analyze(subset, Limits::default()).unwrap().admitted.result,
            Outcome::Contradiction { .. }
        ));
        let mut reversed = input;
        reversed.constraints.reverse();
        assert_eq!(report, analyze(reversed, Limits::default()).unwrap());
    }

    #[test]
    fn dropping_reported_clocks_resolves_a_conditional_contradiction() {
        let mut reported = edge("reported", 0, 2, 0, 5);
        reported.premise = Premise::ReportedClock;
        let report = analyze(
            network(vec![
                edge("a", 0, 1, 10, 20),
                edge("b", 1, 2, 10, 20),
                reported,
            ]),
            Limits::default(),
        )
        .unwrap();
        assert_eq!(report.admitted.result, Outcome::CompatibleUnderPremises);
        assert_eq!(report.admitted.omitted[0].as_str(), "reported");
        assert!(matches!(
            report.including_reported_clocks.result,
            Outcome::Contradiction { .. }
        ));
    }

    #[test]
    fn exhaustion_unbounded_clocks_and_absent_evidence_are_not_contradictions() {
        let input = network(vec![edge("a", 0, 1, 1, 2)]);
        for (limits, reason) in [
            (
                Limits {
                    edge_visits: 0,
                    ..Limits::default()
                },
                Unknown::ResourceLimit,
            ),
            (
                Limits {
                    timeout_ms: 0,
                    ..Limits::default()
                },
                Unknown::Timeout,
            ),
        ] {
            let report = analyze(input.clone(), limits).unwrap();
            assert_eq!(report.admitted.result, Outcome::Unknown { reason });
        }
        let mut unbounded = input.clone();
        unbounded.constraints[0].upper_ms = None;
        assert_eq!(
            analyze(unbounded, Limits::default())
                .unwrap()
                .admitted
                .result,
            Outcome::Unknown {
                reason: Unknown::UnboundedClock
            }
        );
        let mut oversized = input;
        oversized.nodes = MAX_NODES + 1;
        assert_eq!(
            analyze(oversized, Limits::default())
                .unwrap()
                .admitted
                .result,
            Outcome::Unknown {
                reason: Unknown::ResourceLimit
            }
        );
        assert_eq!(
            analyze(network(vec![]), Limits::default())
                .unwrap()
                .admitted
                .result,
            Outcome::Unknown {
                reason: Unknown::NoAdmittedPremises
            }
        );
    }

    #[test]
    fn malformed_input_and_non_synthetic_networks_are_rejected() {
        let input = network(vec![edge("a", 0, 1, 1, 2)]);
        let mut real = input.clone();
        real.synthetic_only = false;
        assert!(analyze(real, Limits::default()).is_err());
        let mut duplicate = input.clone();
        duplicate.constraints.extend(input.constraints.clone());
        assert!(analyze(duplicate, Limits::default()).is_err());
        assert!(analyze(network(vec![edge("a", 3, 1, 1, 2)]), Limits::default()).is_err());
        assert!(analyze(network(vec![edge("a", 0, 1, 2, 1)]), Limits::default()).is_err());
        let mut value = serde_json::to_value(input).unwrap();
        value["constraints"][0]["provider_verified"] = serde_json::json!(true);
        assert!(serde_json::from_value::<Network>(value).is_err());
    }

    #[test]
    fn signed_extreme_bounds_do_not_overflow() {
        let report = analyze(
            network(vec![edge("wide", 0, 1, i64::MIN, i64::MAX)]),
            Limits::default(),
        )
        .unwrap();
        assert_eq!(report.admitted.result, Outcome::CompatibleUnderPremises);
    }

    #[test]
    fn small_networks_match_exhaustive_integer_assignments() {
        for seed in 0..125 {
            let a = seed % 5 - 2;
            let b = (seed / 5) % 5 - 2;
            let c = seed / 25 - 2;
            let input = network(vec![
                edge("a", 0, 1, a, a + 1),
                edge("b", 1, 2, b, b + 1),
                edge("c", 0, 2, c, c + 1),
            ]);
            let feasible = (-6..=6).any(|x| {
                (-6..=6).any(|y| {
                    (a..=a + 1).contains(&x)
                        && (b..=b + 1).contains(&(y - x))
                        && (c..=c + 1).contains(&y)
                })
            });
            let report = analyze(input, Limits::default()).unwrap();
            assert_eq!(
                matches!(report.admitted.result, Outcome::CompatibleUnderPremises),
                feasible,
                "seed {seed}: {report:?}"
            );
        }
    }
}
