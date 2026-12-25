// SPDX-License-Identifier: AGPL-3.0-only
//! Exact full-replay parity for the policy set used to reconcile one member.

use serde_json::{Value, json};
use tandem_engine::{Ledger, Policy, Reason, compute, compute_batch, input_digest};
use tandem_events::Event;
use uuid::Uuid;

const T0: i64 = 1_800_000_000_000;
const CUTOFF: i64 = T0 + 86_400_000;

fn history(groups: usize) -> Vec<Event> {
    let mut events = Vec::with_capacity(3 * groups);
    for i in 0..groups {
        let t = T0 + i as i64 * 160_000;
        let project = Uuid::from_u128(100 + (i % 4) as u128);
        for (j, offset, kind, actor, payload) in [
            (
                1,
                1_000,
                "agent.run.start",
                "agent",
                json!({"harness":"codex"}),
            ),
            (
                2,
                4_000,
                "human.activity.span",
                "human",
                json!({"surface":"editor","activity":"edit"}),
            ),
            (
                3,
                8_000,
                "agent.run.end",
                "agent",
                json!({"status":"completed"}),
            ),
        ] {
            let sequence = 3 * i + j;
            let mut env = json!({
                "schema_version":1, "event_id":Uuid::from_u128(sequence as u128), "device_id":Uuid::from_u128(20), "boot_id":Uuid::from_u128(21),
                "source_id":if actor=="human" {"vscode"} else {"codex"}, "source_version":"1", "sequence":sequence,
                "event_type":kind, "actor":actor, "actor_basis":if actor=="human" {"observed_interaction"} else {"native_agent_event"},
                "project_basis":"workspace", "project_id":project, "occurred_at_ms":t + offset, "payload":payload
            });
            if actor == "agent" {
                env["run_id"] = json!(format!("run-{i}"));
            } else {
                env["duration_ms"] = json!(2_000);
            }
            events.push(Event::parse(&env).unwrap());
        }
    }
    events
}

fn variant(original: &Event, updates: Value) -> Event {
    let mut env = serde_json::to_value(&original.envelope).unwrap();
    for (k, v) in updates.as_object().unwrap() {
        env[k] = v.clone();
    }
    Event::parse(&env).unwrap()
}

fn divergent() -> Vec<Event> {
    let mut e = history(4);
    // Same ID, different device is independent; identical deliveries are duplicates; different content
    // with the same device/ID is rejected on all sides (all variants still belong in the input reference).
    let base = e[1].clone();
    let other = variant(
        &base,
        json!({"duration_ms":4000,"project_id":Uuid::from_u128(117)}),
    );
    e.extend([
        base.clone(),
        other.clone(),
        other,
        variant(&base, json!({"duration_ms":5000})),
        variant(&base, json!({"device_id":Uuid::from_u128(22)})),
        e[4].clone(),
    ]);
    // A FUTURE conflicting variant must not suppress a valid present event.
    e.push(variant(&e[7], json!({"occurred_at_ms":CUTOFF+1})));
    // Clock order disagrees with wall order. Tolerance is policy-specific, unlike input preparation.
    e[0] = variant(&e[0], json!({"monotonic_ms":2000}));
    e[3] = variant(&e[3], json!({"monotonic_ms":1000}));
    e
}

fn separate(events: &[Event], policies: &[Policy], cutoff: i64) -> (String, Vec<Ledger>) {
    (
        input_digest(events, cutoff),
        policies
            .iter()
            .map(|p| compute(events, p, cutoff))
            .collect(),
    )
}

#[test]
fn frozen_pre_batch_output_covers_every_serialized_ledger_field() {
    use sha2::{Digest, Sha256};

    // The original snapshot came from the pre-batch path at dc0ece1. For 1.4.1, run separate()
    // at f49cfb9 with ONLY the engine version changed; these histories contain no colliding run
    // names. This re-seals the versioned digests without blessing candidate implementation changes.
    let mut policies = [
        Policy::strict(),
        Policy::model(),
        Policy::attended(),
        Policy::delegated(),
        Policy::diminishing(),
    ];
    policies[1].evidence.clock_tolerance_ms = 500_000;
    let (input, ledgers) = compute_batch(&divergent(), &policies, CUTOFF);
    assert_eq!(
        input,
        "sha256:e7cc13514dae40514bba14cf06a89cdd653b53fbb96376322178d9c9590f4c7e"
    );
    let golden = [
        "4fa03e2002c24ae69580b5caab326956009eda23da11a8e3babae9b4c255cbed",
        "b4b43f573164e844e454f11c14845a5b3c120755f3581c03d91e2ad58e3729f6",
        "f9b179cff7b7ddfc90fd95c5bcbdf1e6ecdeea1a12b99457686c9e21f8964186",
        "59aa59f5e2b09cd75c5a43b010c5a2e0c39162639c8d7b5cfd50cb5cf4927813",
        "fad53d7c8d566b359cbe0bfd8d9b711fd8dca6bee750f45e2b33457abb47be25",
    ];
    assert_eq!(golden.len(), ledgers.len());
    for (expected, ledger) in golden.iter().zip(ledgers) {
        assert_eq!(
            &format!("{:x}", Sha256::digest(serde_json::to_vec(&ledger).unwrap())),
            expected,
            "{}",
            ledger.policy_id
        );
    }
}

#[test]
fn batch_preserves_all_fields_and_digests_across_cutoffs_and_input_order() {
    let mut policies = vec![
        Policy::strict(),
        Policy::model(),
        Policy::attended(),
        Policy::delegated(),
        Policy::diminishing(),
    ];
    policies[1].evidence.clock_tolerance_ms = 500_000;
    policies.push(policies[0].clone());
    let mut events = divergent();
    for cutoff in [T0 - 1, T0 + 4_000, T0 + 321_000, CUTOFF, CUTOFF + 1] {
        let expected = separate(&events, &policies, cutoff);
        for _ in 0..2 {
            assert_eq!(compute_batch(&events, &policies, cutoff), expected);
            assert_eq!(
                compute_batch(&events, &[], cutoff),
                (expected.0.clone(), vec![])
            );
            events.reverse();
        }
    }
    let (_, counts) = compute_batch(&events, &policies, CUTOFF);
    let clock_issue = |l: &Ledger| l.findings.iter().any(|f| f.reason == Reason::ClockConflict);
    assert!(clock_issue(&counts[0]));
    assert!(!clock_issue(&counts[1]));
    assert!(
        counts[0]
            .findings
            .iter()
            .any(|f| f.reason == Reason::ConflictingEventPayload)
    );
    assert!(
        counts[0]
            .findings
            .iter()
            .any(|f| f.reason == Reason::Duplicate)
    );
}

#[test]
fn generated_deliveries_retain_both_kept_and_observed_identity() {
    let pool = history(6);
    let policies = [Policy::strict(), Policy::diminishing()];
    for seed in 0_u64..96 {
        let mut state = seed + 1;
        let mut next = || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            state >> 32
        };
        let count = next() as usize % 32;
        let mut deliveries = Vec::with_capacity(count);
        for _ in 0..count {
            let e = &pool[next() as usize % pool.len()];
            let event = match next() % 5 {
                0 => variant(e, json!({"device_id":Uuid::from_u128(22)})),
                1 => variant(
                    e,
                    json!({"project_id":Uuid::from_u128(140 + u128::from(next()%3))}),
                ),
                2 => variant(e, json!({"occurred_at_ms":CUTOFF + 1})),
                _ => e.clone(),
            };
            deliveries.push(event);
        }
        let cutoff = if seed % 2 == 0 { CUTOFF } else { CUTOFF + 1 };
        assert_eq!(
            compute_batch(&deliveries, &policies, cutoff),
            separate(&deliveries, &policies, cutoff),
            "seed={seed}"
        );
    }
}

#[test]
fn batch_ignores_no_conflicting_variant_in_the_input_reference() {
    let mut only = history(1);
    only.push(variant(&only[1], json!({"duration_ms":3000})));
    let a = compute_batch(&only, &[Policy::strict()], CUTOFF);
    only.push(variant(&only[1], json!({"duration_ms":4000})));
    let b = compute_batch(&only, &[Policy::strict()], CUTOFF);
    assert_ne!(
        a.0, b.0,
        "a third distinct rejected variant changes the input reference"
    );
    assert_eq!(
        a.1, b.1,
        "rejected variants do not enter the credited ledger"
    );
    only.push(only.last().unwrap().clone());
    assert_eq!(b, compute_batch(&only, &[Policy::strict()], CUTOFF));
    assert_eq!(compute_batch(&[], &[], CUTOFF), separate(&[], &[], CUTOFF));
}

#[test]
#[ignore = "release-mode synthetic in-memory timing, not a correctness or service-latency gate"]
fn time_policy_set() {
    use std::{hint::black_box, time::Instant};
    for groups in [8, 128, 512] {
        let e = history(groups);
        for ps in [
            vec![Policy::strict(), Policy::diminishing()],
            vec![Policy::model(), Policy::diminishing(), Policy::strict()],
        ] {
            assert_eq!(separate(&e, &ps, CUTOFF), compute_batch(&e, &ps, CUTOFF));
            let measure = |batch| {
                let n = if groups == 8 { 10 } else { 1 };
                let start = Instant::now();
                for _ in 0..n {
                    let out = if batch {
                        compute_batch(black_box(&e), black_box(&ps), CUTOFF)
                    } else {
                        separate(black_box(&e), black_box(&ps), CUTOFF)
                    };
                    black_box(out);
                }
                start.elapsed().as_secs_f64() * 1000.0 / f64::from(n)
            };
            for _ in 0..3 {
                measure(false);
                measure(true);
            }
            let mut old = Vec::new();
            let mut new = Vec::new();
            let mut ratio = Vec::new();
            for i in 0..31 {
                let (o, n) = if i % 2 == 0 {
                    (measure(false), measure(true))
                } else {
                    let n = measure(true);
                    (measure(false), n)
                };
                println!("pair,{},{},{i},{o:.6},{n:.6}", e.len(), ps.len());
                old.push(o);
                new.push(n);
                ratio.push(o / n);
            }
            for sample in [&mut old, &mut new, &mut ratio] {
                sample.sort_by(f64::total_cmp);
            }
            println!(
                "events={},policies={},separate_median_wall_ms={:.4},batch_median_wall_ms={:.4},paired_p10={:.3},paired_median={:.3},paired_p90={:.3}",
                e.len(),
                ps.len(),
                old[15],
                new[15],
                ratio[3],
                ratio[15],
                ratio[27]
            );
        }
    }
}
