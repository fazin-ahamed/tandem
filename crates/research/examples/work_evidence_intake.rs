// SPDX-License-Identifier: AGPL-3.0-only
//! cargo run --offline --locked -p tandem-research --example work_evidence_intake
//! No file/network/recorder input. Only explicit synthetic, content-free rows are constructed.
use serde_json::json;
use tandem_events::Event;
use tandem_research::work_evidence::project;
use tandem_research::work_evidence_intake::{Frame, normalize};
use uuid::Uuid;

fn main() {
    let specs = [
        (0, "human.intervention", json!({"kind":"plan_change"})),
        (
            10_000,
            "terminal.run.start",
            json!({"operation_id":"check-1"}),
        ),
        (
            30_000,
            "focus.sample",
            json!({"surface":"editor","focused":true}),
        ),
        (
            90_000,
            "terminal.run.end",
            json!({"operation_id":"check-1","category":"test","status":"error"}),
        ),
        (
            91_000,
            "test.result",
            json!({"outcome":"fail","operation_id":"check-1"}),
        ),
    ];
    let events = specs
        .iter()
        .enumerate()
        .map(|(i, (at, kind, payload))| {
            Event::check(serde_json::from_value(json!({
            "schema_version":1,"event_id":Uuid::from_u128(10+i as u128),
            "device_id":Uuid::from_u128(1),"boot_id":Uuid::from_u128(2),
            "source_id":"fixture.review","source_version":"1","sequence":i,
            "event_type":kind,"project_id":Uuid::from_u128(7),"project_basis":"explicit_mapping",
            "actor":if i<2 {"human"} else {"unknown"},
            "actor_basis":if i<2 {"observed_interaction"} else {"unknown"},
            "session_id":"shell-1","occurred_at_ms":at,"payload":payload
        })).unwrap()).unwrap()
        })
        .collect::<Vec<_>>();
    let frames = events
        .iter()
        .zip(specs)
        .map(|(event, (at, _, _))| Frame {
            event,
            at,
            family: 1,
            foreground_epoch: Some(1),
        })
        .collect::<Vec<_>>();
    println!("Synthetic checked envelopes. No official credit, no measured thinking time.");
    for cutoff in [60_000, 100_000] {
        let intake = normalize(&frames, cutoff).unwrap();
        let part = project(0, cutoff, &intake.signals);
        let labels = intake
            .points
            .iter()
            .map(|p| format!("{:?}@{}ms", p.act, p.at))
            .collect::<Vec<_>>();
        println!(
            "At {cutoff}ms: {}. Observed interaction: {}ms; eligible window: {}ms; no admitted duration evidence: {}ms.",
            labels.join(", "),
            part.observed_ms.values().sum::<u64>(),
            part.candidate_window_ms.values().sum::<u64>(),
            part.unknown_ms
        );
    }
}
