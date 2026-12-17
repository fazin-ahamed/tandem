// SPDX-License-Identifier: AGPL-3.0-only
//! Revision links are evidence about a check, never an input to the official count: the same session counts the same
//! with them, without them, and when a recorder that does not send them reports it.

mod common;

use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use tandem_server::MIGRATOR;
use uuid::Uuid;

const M: i64 = 60_000;

fn window() -> String {
    let now = chrono::Utc::now();
    let iso =
        |t: chrono::DateTime<chrono::Utc>| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    format!(
        "from={}&to={}",
        iso(now - chrono::Duration::days(7)),
        iso(now + chrono::Duration::hours(1))
    )
}

/// One agent session with typing around it: edits twice and runs the tests after each, linked or not.
fn session(events: &mut Events, project: Uuid, linked: bool) -> Vec<Value> {
    let mut batch = vec![events.typing(recent(200), 20 * M, project)];
    for e in events.run(
        recent(170),
        recent(120),
        project,
        "run-1",
        "claude-code",
        None,
    ) {
        batch.push(e);
    }
    let rev = |name: &str| json!(format!("{name:0>32}"));
    let mut change = |at: i64, name: &str, parent: Option<&str>| {
        let mut payload = json!({"category": "source", "resource": "a".repeat(32)});
        if linked {
            payload["revision"] = rev(name);
            if let Some(parent) = parent {
                payload["parent_revision"] = rev(parent);
            }
        }
        let mut e = events.event(at, "artifact.change", "agent", Some(project), payload);
        e["run_id"] = json!("run-1");
        e
    };
    batch.push(change(recent(160), "r1", None));
    batch.push(change(recent(140), "r2", Some("r1")));
    for (at, name) in [(recent(150), "r1"), (recent(130), "r2")] {
        let mut payload = json!({"outcome": "pass", "tool": "cargo test", "broad": true});
        if linked {
            payload["revisions"] = json!([rev(name)]);
            // A list that was cut says how many files it left out.
            payload["omitted_revisions"] = json!(2);
        }
        let mut e = events.event(at, "test.result", "agent", Some(project), payload);
        e["run_id"] = json!("run-1");
        batch.push(e);
    }
    batch
}

async fn total(h: &Harness, member: &Auth, project: Uuid) -> Value {
    let reply = h
        .get(
            &format!("/api/v1/projects/{project}/time?{}", window()),
            member,
        )
        .await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    json!({
        "ms": reply.body["total_milliseconds"],
        "policy": reply.body["policy_id"],
        "definition": reply.body["metric_definition"],
    })
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn revision_fields_never_change_the_official_figure(db: PgPool) {
    let h = Harness::new(db);
    let mut totals = Vec::new();
    for (handle, linked) in [("with-links", true), ("without-links", false)] {
        let member = h.sign_in(handle).await;
        let (device, device_id) = h.pair(&member).await;
        let project = h.project(&device, "same work").await;
        let mut events = Events {
            device: device_id,
            sequence: 0,
        };
        let batch = session(&mut events, project, linked);
        let reply = h
            .post("/api/v1/events/batch", &device, json!({"events": batch}))
            .await;
        assert_eq!(reply.status, 202, "{}", reply.body);
        assert!(
            statuses(&reply).iter().all(|s| s == "accepted"),
            "{:?}",
            reply.body
        );
        h.drain().await;
        totals.push(total(&h, &member, project).await);
    }
    assert_eq!(totals[0], totals[1], "the links are evidence, not credit");
    assert!(totals[0]["ms"].as_i64().unwrap() > 0, "{totals:?}");
    assert_eq!(totals[0]["policy"], "strict-v1");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_list_of_more_than_eight_revisions_is_refused_and_the_rest_still_arrive(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("too-many").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "p").await;
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    let long: Vec<String> = (0..9).map(|i| format!("{i:0>32}")).collect();
    let bad = events.event(
        recent(100),
        "test.result",
        "agent",
        Some(project),
        json!({"outcome": "pass", "revisions": long}),
    );
    let good = events.typing(recent(60), 10 * M, project);
    let reply = h
        .post(
            "/api/v1/events/batch",
            &device,
            json!({"events": [bad, good]}),
        )
        .await;
    assert_eq!(statuses(&reply), ["rejected", "accepted"]);
}
