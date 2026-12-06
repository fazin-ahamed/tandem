// SPDX-License-Identifier: AGPL-3.0-only

use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use tandem_events::{Envelope, Event};
use uuid::Uuid;

pub const MAX_EVENTS: usize = 64;
/// What every generated envelope claims as its source. Production intake refuses this namespace, which is
/// the point: a simulated hour must not be able to enter a member's ledger (M62, I16).
pub const GENERATED_SOURCE: &str = "fixture";
const START: i64 = 1_795_903_200_000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Observations {
    pub cutoff_ms: i64,
    pub events: Vec<Envelope>,
}

impl Observations {
    pub fn checked(&self) -> Result<Vec<Event>> {
        ensure!(self.events.len() <= MAX_EVENTS, "event limit exceeded");
        self.events
            .iter()
            .cloned()
            .map(|e| Ok(Event::check(e)?))
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Family {
    HumanSpan,
    DuplicateDelivery,
    ConflictingIdentity,
    DeviceNamespace,
    AgentOnly,
}

pub const FAMILIES: [Family; 5] = [
    Family::HumanSpan,
    Family::DuplicateDelivery,
    Family::ConflictingIdentity,
    Family::DeviceNamespace,
    Family::AgentOnly,
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub generator_version: u32,
    pub seed: u64,
    pub family: Family,
    pub control: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reference {
    pub version: u32,
    pub from_ms: i64,
    pub to_ms: i64,
    pub credit_ms: i64,
    pub agent_ms: i64,
    pub conflicting_identities: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    pub manifest: Manifest,
    pub observations: Observations,
    pub reference: Reference,
}

struct Generator(u64);

impl Generator {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }

    fn uuid(&mut self) -> Uuid {
        Uuid::from_u128(((self.next() as u128) << 64) | self.next() as u128)
    }
}

pub fn generate(seed: u64, family: Family, control: bool) -> Scenario {
    let mut random = Generator(seed);
    let at = START + (random.next() % 120_000) as i64;
    let duration = 10_000 + (random.next() % 20_001) as i64;
    let event_id = random.uuid();
    let device = random.uuid();
    let boot = random.uuid();
    let project = random.uuid();
    let mut human = json!({
        "schema_version": 1, "event_id": event_id, "device_id": device, "boot_id": boot,
        "source_id": GENERATED_SOURCE, "source_version": "1", "sequence": 1,
        "event_type": "human.activity.span", "actor": "human", "actor_basis": "observed_interaction",
        "project_id": project, "project_basis": "explicit_mapping", "occurred_at_ms": at,
        "duration_ms": duration, "payload": {"surface": "editor", "activity": "edit"}
    });
    let mut values = vec![human.clone()];
    let mut credit_ms = duration;
    let mut agent_ms = 0;
    let mut conflicting_identities = 0;
    match family {
        Family::HumanSpan => {}
        Family::DuplicateDelivery => {
            if !control {
                values.push(human);
            }
        }
        Family::ConflictingIdentity => {
            human["project_id"] = json!(random.uuid());
            if control {
                human["event_id"] = json!(random.uuid());
                human["occurred_at_ms"] = json!(at + duration + 1);
                human["sequence"] = json!(2);
                credit_ms = 2 * duration;
            } else {
                credit_ms = 0;
                conflicting_identities = 1;
            }
            values.push(human);
        }
        Family::DeviceNamespace => {
            human["device_id"] = json!(random.uuid());
            if control {
                human["event_id"] = json!(random.uuid());
            }
            values.push(human);
        }
        Family::AgentOnly => {
            agent_ms = duration;
            credit_ms = if control { duration } else { 0 };
            values.clear();
            let run = random.uuid().to_string();
            for (sequence, kind, time, payload) in [
                (1, "agent.run.start", at, json!({"harness": "fixture"})),
                (
                    2,
                    "agent.run.end",
                    at + duration,
                    json!({"status": "completed"}),
                ),
            ] {
                let mut event = human.clone();
                event.as_object_mut().unwrap().remove("duration_ms");
                event["event_id"] = json!(random.uuid());
                event["sequence"] = json!(sequence);
                event["event_type"] = json!(kind);
                event["actor"] = json!("agent");
                event["actor_basis"] = json!("native_agent_event");
                event["occurred_at_ms"] = json!(time);
                event["run_id"] = json!(run);
                event["payload"] = payload;
                values.push(event);
            }
            if control {
                human["device_id"] = json!(random.uuid());
                values.push(human);
            }
        }
    }
    Scenario {
        manifest: Manifest {
            generator_version: 1,
            seed,
            family,
            control,
        },
        observations: Observations {
            cutoff_ms: START + 600_000,
            events: values
                .iter()
                .map(|value| Event::parse(value).unwrap().envelope)
                .collect(),
        },
        reference: Reference {
            version: 1,
            from_ms: START,
            to_ms: START + 600_000,
            credit_ms,
            agent_ms,
            conflicting_identities,
        },
    }
}

pub fn validate_reference(observations: &Observations, reference: &Reference) -> Result<()> {
    ensure!(reference.version == 1, "unsupported reference version");
    ensure!(
        reference.from_ms >= 0 && reference.to_ms > reference.from_ms,
        "invalid reference window"
    );
    ensure!(
        reference.to_ms == observations.cutoff_ms,
        "reference cutoff mismatch"
    );
    let events = observations.checked()?;
    let mut identities: BTreeMap<_, BTreeMap<_, &Envelope>> = BTreeMap::new();
    for event in &events {
        let e = &event.envelope;
        ensure!(
            e.occurred_at_ms >= reference.from_ms && e.occurred_at_ms <= reference.to_ms,
            "event outside reference window"
        );
        identities
            .entry((e.device_id, e.event_id))
            .or_default()
            .insert(event.digest(), e);
    }
    let conflicts = identities
        .values()
        .filter(|variants| variants.len() > 1)
        .count();
    let mut human = Vec::new();
    let mut runs: BTreeMap<_, (Option<i64>, Option<i64>)> = BTreeMap::new();
    for variants in identities.values().filter(|variants| variants.len() == 1) {
        let e = *variants.values().next().unwrap();
        match e.event_type.as_str() {
            "human.activity.span" => {
                let end = e
                    .occurred_at_ms
                    .checked_add(e.duration_ms.unwrap() as i64)
                    .ok_or_else(|| anyhow::anyhow!("span overflow"))?;
                ensure!(end <= reference.to_ms, "span outside reference window");
                human.push((e.project_id.unwrap(), e.occurred_at_ms, end));
            }
            "agent.run.start" | "agent.run.end" => {
                let run = e
                    .run_id
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("missing run identity"))?;
                let pair = runs
                    .entry((e.device_id, e.project_id, run.as_str()))
                    .or_default();
                let slot = if e.event_type == "agent.run.start" {
                    &mut pair.0
                } else {
                    &mut pair.1
                };
                ensure!(
                    slot.replace(e.occurred_at_ms).is_none(),
                    "ambiguous run endpoint"
                );
            }
            _ => bail!("reference oracle does not cover this event type"),
        }
    }
    // This oracle covers only explicit spans and one short, closed run; it does not infer effort.
    ensure!(
        runs.len() <= 1,
        "reference oracle does not cover concurrent runs"
    );
    let mut agent_ms = 0;
    for (start, end) in runs.values() {
        let (Some(start), Some(end)) = (start, end) else {
            bail!("incomplete reference run")
        };
        ensure!(
            (1..=30_000).contains(&(end - start)),
            "reference run outside supported duration"
        );
        agent_ms += end - start;
    }
    let edges: BTreeSet<_> = human
        .iter()
        .flat_map(|(_, start, end)| [*start, *end])
        .collect();
    let edges: Vec<_> = edges.into_iter().collect();
    let credit_ms: i64 = edges
        .windows(2)
        .filter_map(|pair| {
            let projects: BTreeSet<_> = human
                .iter()
                .filter(|(_, start, end)| *start <= pair[0] && *end >= pair[1])
                .map(|(project, _, _)| project)
                .collect();
            (projects.len() == 1).then_some(pair[1] - pair[0])
        })
        .sum();
    ensure!(
        credit_ms == reference.credit_ms
            && agent_ms == reference.agent_ms
            && conflicts == reference.conflicting_identities,
        "reference disagrees with independently checked observations"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generator_has_a_stable_test_vector() {
        let mut random = Generator(0);
        assert_eq!(random.next(), 0xe220a8397b1dcdaf);
        assert_eq!(random.next(), 0x6e789e6aa1b965f4);
        assert_eq!(random.next(), 0x06c45d188009454f);
    }

    #[test]
    fn what_the_generator_stamps_is_what_intake_refuses() {
        // The two halves of M62 have to name the same thing: the simulator marks every generated envelope, and
        // the reserved vocabulary is what the production ingest path turns away.
        assert_eq!(
            tandem_events::generated_source(GENERATED_SOURCE),
            Some("fixture")
        );
        for family in FAMILIES {
            let scenario = generate(7, family, false);
            assert!(
                scenario
                    .observations
                    .events
                    .iter()
                    .all(|e| e.source_id.as_str() == GENERATED_SOURCE),
                "{family:?}"
            );
        }
    }

    #[test]
    fn generated_references_validate_without_the_accounting_engine() {
        for seed in 0..32 {
            for family in FAMILIES {
                for control in [false, true] {
                    let scenario = generate(seed, family, control);
                    validate_reference(&scenario.observations, &scenario.reference).unwrap();
                }
            }
        }
    }
}
