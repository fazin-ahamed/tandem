// SPDX-License-Identifier: AGPL-3.0-only
//! One timed full replay. Pair baseline and candidate with research/scale-validation/project-evidence.py.
use serde_json::json;
use sha2::{Digest, Sha256};
use std::time::Instant;
use tandem_engine::{Policy, Status, compute};
use tandem_events::Event;
use uuid::Uuid;

fn main() {
    let mut args = std::env::args().skip(1);
    let projects: u64 = args.next().unwrap().parse().unwrap();
    let conflicts: u64 = args.next().unwrap().parse().unwrap();
    let count: u64 = args.next().unwrap().parse().unwrap();
    assert!((1..=count / 2).contains(&projects) && conflicts <= projects && count <= 250_000);
    let base = 1_800_000_000_000;
    let mut events = Vec::new();
    for i in 0..count {
        let p = Uuid::from_u128(1 + u128::from(i % projects));
        let mut row = json!({
            "schema_version":1, "event_id":Uuid::from_u128(u128::from(i)+4),
            "device_id":Uuid::from_u128(1), "boot_id":Uuid::from_u128(2),
            "source_id":"vscode", "source_version":"1.0",
            "sequence":i+1, "event_type":"human.activity.span", "actor":"human",
            "actor_basis":"observed_interaction", "project_basis":"workspace",
            "project_id":p, "occurred_at_ms":base+i as i64*2000,
            "duration_ms":500, "payload":{"surface":"editor","activity":"edit"}
        });
        if i % 17 == 0 {
            row["event_type"] = json!("focus.sample");
            row["payload"] = json!({"surface":"editor","focused":true});
            row.as_object_mut().unwrap().remove("duration_ms");
        }
        events.push(Event::parse(&row).unwrap());
        if i < conflicts {
            row["source_version"] = json!("2.0");
            events.push(Event::parse(&row).unwrap());
        }
    }
    let policy = Policy::strict_v5();
    let cutoff = base + count as i64 * 2000 + 20_000;
    let start = Instant::now();
    let ledger = compute(&events, &policy, cutoff);
    let elapsed = start.elapsed();
    assert_eq!(ledger.projects.len() as u64, projects);
    assert_eq!(
        ledger
            .projects
            .values()
            .filter(|e| e.status == Status::Inconsistent)
            .count() as u64,
        conflicts
    );
    let bytes = serde_json::to_vec(&ledger).unwrap();
    println!(
        "{}",
        json!({
            "ns": elapsed.as_nanos(), "events":events.len(), "projects":projects,
            "contradictions": conflicts, "spans": ledger.spans.len(),
            "ledger_sha256":format!("{:x}", Sha256::digest(&bytes))
        })
    );
}
