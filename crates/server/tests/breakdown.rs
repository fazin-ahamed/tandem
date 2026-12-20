// SPDX-License-Identifier: AGPL-3.0-only
//! The personal breakdown (PRD P09): counted time and agent runtime by editor, language, operating system, harness and
//! model. Parts must add up to the same counted total that `GET /api/v1/time` gives, agent time is never added to it, and
//! moments whose raw events were deleted are shown as such rather than guessed.

mod common;

use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use tandem_server::MIGRATOR;
use tandem_server::retention;

const DAY: i64 = 86_400_000;
const HOUR: i64 = 60 * M;

fn range(from: i64, to: i64) -> String {
    format!("from={}&to={}", iso(from), iso(to))
}

/// The counted-time dimension named `name` (harness, editor, language or os).
fn dimension<'a>(body: &'a Value, name: &str) -> &'a Value {
    find(body["counted"].as_array().unwrap(), name, body)
}

/// The agent-runtime dimension named `name` (harness, model or os). `os` exists in both, so the two are kept apart.
fn agent_dimension<'a>(body: &'a Value, name: &str) -> &'a Value {
    find(body["agent"]["dimensions"].as_array().unwrap(), name, body)
}

fn find<'a>(dimensions: &'a [Value], name: &str, body: &Value) -> &'a Value {
    dimensions
        .iter()
        .find(|d| d["name"] == name)
        .unwrap_or_else(|| panic!("no {name} in {body}"))
}

fn parts_sum(dimension: &Value) -> i64 {
    dimension["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["seconds"].as_i64().unwrap())
        .sum()
}

fn seconds_of(dimension: &Value, state: &str, value: Option<&str>) -> i64 {
    dimension["parts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["state"] == state && p["value"].as_str() == value)
        .map(|p| p["seconds"].as_i64().unwrap())
        .sum()
}

/// Every counted dimension adds up to the total, and the total is the one `/api/v1/time` gives for the same range.
async fn assert_adds_up(h: &Harness, member: &Auth, query: &str) -> Value {
    let time = h.get(&format!("/api/v1/time?{query}"), member).await;
    assert_eq!(time.status, 200, "{}", time.body);
    let breakdown = h.get(&format!("/api/v1/breakdown?{query}"), member).await;
    assert_eq!(breakdown.status, 200, "{}", breakdown.body);
    assert_eq!(breakdown.body["policy_id"], "strict-v1");
    assert_eq!(
        breakdown.body["total_seconds"], time.body["total_seconds"],
        "{}",
        breakdown.body
    );
    if let Some(total) = breakdown.body["total_seconds"].as_i64() {
        for name in ["harness", "editor", "language", "os"] {
            assert_eq!(
                parts_sum(dimension(&breakdown.body, name)),
                total,
                "{name}: {}",
                breakdown.body
            );
        }
    }
    breakdown.body
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn counted_parts_add_up_to_the_total_across_midnight(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("night-owl").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "Night shift").await;
    let midnight = chrono::Utc::now().timestamp_millis().div_euclid(DAY) * DAY - DAY;
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    let batch: Vec<Value> = (0..60)
        .map(|i| {
            let at = midnight - 30 * M + i * M;
            let language = if at < midnight { "rust" } else { "go" };
            events.heartbeat(at, project, "vscode", Some(language))
        })
        .collect();
    let sent = h
        .post("/api/v1/events/batch", &device, json!({"events": batch}))
        .await;
    assert!(sent.status.is_success(), "{}", sent.body);
    h.drain().await;

    let body = assert_adds_up(
        &h,
        &member,
        &range(midnight - 2 * HOUR, midnight + 2 * HOUR),
    )
    .await;
    assert!(body["total_seconds"].as_i64().unwrap() > 0, "{body}");
    let language = dimension(&body, "language");
    assert!(
        seconds_of(language, "reported", Some("rust")) > 0,
        "{language}"
    );
    assert!(
        seconds_of(language, "reported", Some("go")) > 0,
        "{language}"
    );
    assert!(
        seconds_of(dimension(&body, "editor"), "reported", Some("vscode")) > 0,
        "{body}"
    );
    // No agent ran, so agent runtime is empty and nothing was added to the counted total.
    assert_eq!(body["agent"]["total_seconds"], 0, "{body}");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn two_devices_that_disagree_leave_the_moment_unreported(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("two-laptops").await;
    let (laptop, laptop_id) = h.pair_as(&member, "linux-x86_64").await;
    let (desk, desk_id) = h.pair_as(&member, "macos-aarch64").await;
    let project = h.project(&laptop, "Shared repo").await;
    let start = recent(40);
    let mut a = Events {
        device: laptop_id,
        sequence: 0,
    };
    let mut b = Events {
        device: desk_id,
        sequence: 0,
    };
    // Both computers report every minute, at the same instants, and name different languages.
    let first: Vec<Value> = (0..30)
        .map(|i| a.heartbeat(start + i * M, project, "vscode", Some("rust")))
        .collect();
    let second: Vec<Value> = (0..30)
        .map(|i| b.heartbeat(start + i * M, project, "vscode", Some("go")))
        .collect();
    assert!(
        h.post("/api/v1/events/batch", &laptop, json!({"events": first}))
            .await
            .status
            .is_success()
    );
    assert!(
        h.post("/api/v1/events/batch", &desk, json!({"events": second}))
            .await
            .status
            .is_success()
    );
    h.drain().await;

    let body = assert_adds_up(&h, &member, &range(start - HOUR, recent(0))).await;
    let total = body["total_seconds"].as_i64().unwrap();
    assert!(total > 0, "{body}");
    // Every instant disagrees, so no moment is attributed to a language.
    let language = dimension(&body, "language");
    assert_eq!(
        language["parts"],
        json!([{"state": "not_reported", "value": null, "seconds": total}]),
        "{body}"
    );
    // Both computers say vscode, so that's attributed. They also disagree about the system at every instant.
    assert!(
        seconds_of(dimension(&body, "editor"), "reported", Some("vscode")) > 0,
        "{body}"
    );
    assert_eq!(
        dimension(&body, "os")["parts"],
        json!([{"state": "not_reported", "value": null, "seconds": total}]),
        "{body}"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn each_computers_operating_system_follows_its_heartbeats(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("travelling").await;
    let (laptop, laptop_id) = h.pair_as(&member, "linux-x86_64").await;
    let (desk, desk_id) = h.pair_as(&member, "macos-aarch64").await;
    let project = h.project(&laptop, "Trip").await;
    let mut a = Events {
        device: laptop_id,
        sequence: 0,
    };
    let mut b = Events {
        device: desk_id,
        sequence: 0,
    };
    let morning: Vec<Value> = (0..30)
        .map(|i| a.heartbeat(recent(60) + i * M, project, "vscode", Some("rust")))
        .collect();
    let evening: Vec<Value> = (0..30)
        .map(|i| b.heartbeat(recent(30) + i * M, project, "vscode", Some("rust")))
        .collect();
    assert!(
        h.post("/api/v1/events/batch", &laptop, json!({"events": morning}))
            .await
            .status
            .is_success()
    );
    assert!(
        h.post("/api/v1/events/batch", &desk, json!({"events": evening}))
            .await
            .status
            .is_success()
    );
    h.drain().await;
    let body = assert_adds_up(&h, &member, &range(recent(90), recent(0))).await;
    let os = dimension(&body, "os");
    assert!(seconds_of(os, "reported", Some("linux")) > 0, "{body}");
    assert!(seconds_of(os, "reported", Some("macos")) > 0, "{body}");
    // The two halves don't overlap, so macOS never claims the morning.
    assert!(
        seconds_of(os, "reported", Some("linux")) <= 30 * 60 + 120,
        "{body}"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn agent_runs_that_overlap_are_counted_once_and_never_added_to_counted_time(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("parallel").await;
    let (laptop, laptop_id) = h.pair_as(&member, "linux").await;
    let (desk, desk_id) = h.pair_as(&member, "macos").await;
    let project = h.project(&laptop, "Two agents").await;
    let mut a = Events {
        device: laptop_id,
        sequence: 0,
    };
    let mut b = Events {
        device: desk_id,
        sequence: 0,
    };
    let mut typed = vec![a.typing(recent(60), 20 * M, project)];
    typed[0]["payload"]["language"] = json!("Rust");
    // The first run is 25 minutes, and a second one on another computer runs inside it.
    typed.extend(a.run(
        recent(50),
        recent(25),
        project,
        "first",
        "claude-code",
        Some("opus-x"),
    ));
    let second = b.run(recent(45), recent(35), project, "second", "codex", None);
    assert!(
        h.post("/api/v1/events/batch", &laptop, json!({"events": typed}))
            .await
            .status
            .is_success()
    );
    assert!(
        h.post("/api/v1/events/batch", &desk, json!({"events": second}))
            .await
            .status
            .is_success()
    );
    h.drain().await;

    let body = assert_adds_up(&h, &member, &range(recent(120), recent(0))).await;
    // Overlapping runs count once: the union is the first run's 25 minutes, which started first.
    assert_eq!(body["agent"]["total_seconds"], 25 * 60, "{body}");
    let harness = agent_dimension(&body, "harness");
    assert_eq!(parts_sum(harness), 25 * 60);
    assert_eq!(
        seconds_of(harness, "reported", Some("claude-code")),
        25 * 60,
        "{body}"
    );
    assert_eq!(seconds_of(harness, "reported", Some("codex")), 0, "{body}");
    assert_eq!(
        seconds_of(agent_dimension(&body, "model"), "reported", Some("opus-x")),
        25 * 60,
        "{body}"
    );
    assert_eq!(
        seconds_of(agent_dimension(&body, "os"), "reported", Some("linux")),
        25 * 60,
        "{body}"
    );
    // The counted total is the typing alone: agent runtime isn't added to it.
    assert_eq!(body["total_seconds"], 20 * 60, "{body}");
    assert_eq!(
        seconds_of(dimension(&body, "language"), "reported", Some("Rust")),
        20 * 60
    );
    // The run started halfway through the typing. It gets the rest, and two minutes before it for its prompt.
    let tool = dimension(&body, "harness");
    assert_eq!(parts_sum(tool), 20 * 60, "{body}");
    assert_eq!(
        seconds_of(tool, "reported", Some("claude-code")),
        12 * 60,
        "{body}"
    );
    assert_eq!(seconds_of(tool, "not_reported", None), 8 * 60, "{body}");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn moments_whose_raw_events_were_deleted_are_shown_as_detail_expired(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("long-memory").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "Long running").await;
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    let old: Vec<Value> = (0..20)
        .map(|i| {
            events.heartbeat(
                recent(10 * 24 * 60) + i * M,
                project,
                "vscode",
                Some("rust"),
            )
        })
        .collect();
    let fresh: Vec<Value> = (0..10)
        .map(|i| events.heartbeat(recent(60) + i * M, project, "vscode", Some("go")))
        .collect();
    assert!(
        h.post("/api/v1/events/batch", &device, json!({"events": old}))
            .await
            .status
            .is_success()
    );
    assert!(
        h.post("/api/v1/events/batch", &device, json!({"events": fresh}))
            .await
            .status
            .is_success()
    );
    h.drain().await;
    let query = range(recent(12 * 24 * 60), recent(0));

    let before = assert_adds_up(&h, &member, &query).await;
    let total = before["total_seconds"].as_i64().unwrap();
    assert!(
        seconds_of(dimension(&before, "language"), "reported", Some("rust")) > 0,
        "{before}"
    );
    assert_eq!(
        seconds_of(dimension(&before, "language"), "detail_expired", None),
        0
    );

    // Run retention as if 29 days had passed: the old heartbeats are deleted, their credit is kept.
    let later = chrono::Utc::now().timestamp_millis() + 29 * DAY;
    let summary = retention::expire(&h.state, later).await.unwrap();
    assert!(summary.events_deleted >= 20, "{summary:?}");
    let overview = h
        .get(
            &format!("/api/v1/overview?edges={},{}", recent(60), recent(0)),
            &member,
        )
        .await;
    let first =
        chrono::DateTime::parse_from_rfc3339(overview.body["first_activity_at"].as_str().unwrap())
            .unwrap();
    assert!(
        first.timestamp_millis() < recent(9 * 24 * 60),
        "retained credit must stay inside All time"
    );
    let after = assert_adds_up(&h, &member, &query).await;
    assert_eq!(
        after["total_seconds"], total,
        "retention keeps every total: {after}"
    );
    let language = dimension(&after, "language");
    assert_eq!(seconds_of(language, "reported", Some("rust")), 0, "{after}");
    assert!(seconds_of(language, "detail_expired", None) > 0, "{after}");
    assert!(seconds_of(language, "reported", Some("go")) > 0, "{after}");
    assert_eq!(
        seconds_of(dimension(&after, "os"), "detail_expired", None),
        seconds_of(language, "detail_expired", None)
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_moment_keeps_its_value_in_a_range_that_starts_in_the_middle(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("mid-range").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "Continuous").await;
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    let beats: Vec<Value> = (0..20)
        .map(|i| events.heartbeat(recent(30) + i * M, project, "vscode", Some("rust")))
        .collect();
    assert!(
        h.post("/api/v1/events/batch", &device, json!({"events": beats}))
            .await
            .status
            .is_success()
    );
    h.drain().await;
    // The range starts after the first heartbeat, so its value comes from a heartbeat outside the range.
    let body = assert_adds_up(&h, &member, &range(recent(25), recent(0))).await;
    let language = dimension(&body, "language");
    assert!(seconds_of(language, "reported", Some("rust")) > 0, "{body}");
    assert_eq!(seconds_of(language, "not_reported", None), 0, "{body}");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_breakdown_is_for_the_member_only(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("private-hours").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "Mine").await;
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    assert!(
        h.post(
            "/api/v1/events/batch",
            &device,
            json!({"events": [events.typing(recent(30), 5 * M, project)]})
        )
        .await
        .status
        .is_success()
    );
    h.drain().await;
    let other = h.sign_in("someone-else").await;
    let theirs = h
        .get(
            &format!("/api/v1/breakdown?{}", range(recent(120), recent(0))),
            &other,
        )
        .await;
    assert_eq!(theirs.status, 200, "{}", theirs.body);
    assert!(theirs.body["total_seconds"].is_null(), "{}", theirs.body);
    assert_eq!(theirs.body["counted"], json!([]));

    let query = range(recent(120), recent(0));
    let access = authorize(&h, &member, "time:read", None).await;
    assert_eq!(
        h.get(&format!("/api/v1/breakdown?{query}"), &bearer(&access))
            .await
            .status,
        403
    );
    assert_eq!(
        h.get(&format!("/api/v1/breakdown?{query}"), &device)
            .await
            .status,
        403
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_moment_keeps_its_value_when_no_heartbeat_falls_inside_the_range(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("sparse-beats").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "Sparse").await;
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    // One long credited span (70 to 10 minutes ago), a rust heartbeat 55 minutes ago, and a go heartbeat
    // 20 minutes ago. The asked range (50 to 45 minutes ago) is inside the span but holds no heartbeat.
    let batch = vec![
        events.typing(recent(70), 60 * M, project),
        events.heartbeat(recent(55), project, "vscode", Some("rust")),
        events.heartbeat(recent(20), project, "vscode", Some("go")),
    ];
    assert!(
        h.post("/api/v1/events/batch", &device, json!({"events": batch}))
            .await
            .status
            .is_success()
    );
    h.drain().await;
    let body = assert_adds_up(&h, &member, &range(recent(50), recent(45))).await;
    assert_eq!(body["total_seconds"], 5 * 60, "{body}");
    // The range starts with the rust heartbeat's value, and the go heartbeat after the range claims nothing.
    let language = dimension(&body, "language");
    assert_eq!(
        seconds_of(language, "reported", Some("rust")),
        5 * 60,
        "{body}"
    );
    assert_eq!(seconds_of(language, "reported", Some("go")), 0, "{body}");
    assert_eq!(seconds_of(language, "not_reported", None), 0, "{body}");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_range_without_time_is_zero_with_no_parts(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("quiet-week").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "Old").await;
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    assert!(
        h.post(
            "/api/v1/events/batch",
            &device,
            json!({"events": [events.heartbeat(recent(5 * 24 * 60), project, "vscode", Some("rust"))]})
        )
        .await
        .status
        .is_success()
    );
    h.drain().await;
    let body = assert_adds_up(&h, &member, &range(recent(60), recent(0))).await;
    assert_eq!(body["total_seconds"], 0, "{body}");
    assert_eq!(dimension(&body, "language")["parts"], json!([]));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn reported_lines_and_tokens_are_summed_and_missing_ones_stay_null(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("producing").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "Output").await;
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    let query = format!("/api/v1/breakdown?{}", range(recent(60), recent(-1)));
    let empty = h.get(&query, &member).await;
    assert_eq!(empty.body["produced"]["agent_lines_added"], json!(null));
    assert_eq!(empty.body["produced"]["input_tokens"], json!(null));

    let mut change = events.event(
        recent(30),
        "artifact.change",
        "agent",
        Some(project),
        json!({"category": "source", "lines_added": 12, "lines_removed": 3}),
    );
    change["run_id"] = json!("r1");
    // A hand edit's counts are not the agent's.
    let hand = events.event(
        recent(29),
        "artifact.change",
        "human",
        Some(project),
        json!({"category": "source", "lines_added": 500}),
    );
    let mut batch = vec![change.clone(), hand];
    batch.extend(events.run(recent(35), recent(25), project, "r1", "claude-code", None));
    batch[3]["payload"] = json!({"status": "completed", "input_tokens": 100, "output_tokens": 40});
    batch.extend(events.run(recent(20), recent(15), project, "r2", "codex", None));
    let reply = h
        .post("/api/v1/events/batch", &device, json!({"events": batch}))
        .await;
    assert_eq!(reply.status, 202, "{}", reply.body);
    h.drain().await;

    let body = h.get(&query, &member).await.body;
    let produced = &body["produced"];
    assert_eq!(produced["agent_lines_added"], 12, "{body}");
    assert_eq!(produced["agent_lines_removed"], 3);
    assert_eq!(produced["input_tokens"], 100);
    assert_eq!(produced["output_tokens"], 40);
    assert_eq!(produced["runs_ended"], 2);
    assert_eq!(produced["runs_with_tokens"], 1);
    assert_eq!(produced["detail_expired"], false);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn limits_are_device_written_and_visible_only_to_the_signed_in_owner(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("quota-owner").await;
    let other = h.sign_in("quota-other").await;
    let (device, _) = h.pair(&member).await;
    let path = "/api/v1/me/tool-limits";
    let mut limits = json!({"tool":"codex","tier":"prolite","windows":[{"minutes":10080,"used_percent":12,"resets_at":chrono::Utc::now().timestamp()+3600}]});
    let put = h.send("PUT", path, &device, limits.to_string()).await;
    assert_eq!(put.status, 204, "{}", put.body);
    assert_eq!(h.get(path, &member).await.body, json!([limits]));
    assert_eq!(h.get(path, &device).await.status, 403);
    assert_eq!(h.get(path, &other).await.body, json!([]));
    limits["windows"][0]["used_percent"] = json!(101);
    assert_eq!(
        h.send("PUT", path, &device, limits.to_string())
            .await
            .status,
        400
    );
}
