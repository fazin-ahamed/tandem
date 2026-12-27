// SPDX-License-Identifier: AGPL-3.0-only
//! Source health (PRD 16, `GET /integrations`): per device and source, when each last reported and the coverage problems
//! the recorder sent. A source with no coverage report is unknown, never healthy.

mod common;

use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use tandem_server::MIGRATOR;
use uuid::Uuid;

/// A recorder `source.health` event, as the recorder's lock watcher or its journal sends it.
fn health(events: &mut Events, at: i64, payload: Value) -> Value {
    let mut event = events.event(at, "source.health", "unknown", None, payload);
    event["source_id"] = json!("recorder");
    event
}

fn device<'a>(list: &'a Value, id: Uuid) -> &'a Value {
    list.as_array()
        .unwrap()
        .iter()
        .find(|d| d["id"] == json!(id))
        .unwrap_or_else(|| panic!("device {id} not listed: {list}"))
}

fn source<'a>(device: &'a Value, source_id: &str) -> &'a Value {
    device["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["source_id"] == source_id)
        .unwrap_or_else(|| panic!("no {source_id} on {device}"))
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn each_source_shows_its_coverage_problems_and_its_newest_lock_state(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("watcher").await;
    let (laptop, laptop_id) = h.pair_as(&member, "linux-x86_64").await;
    let project = h.project(&laptop, "Health").await;
    let mut events = Events {
        device: laptop_id,
        sequence: 0,
    };
    let batch = vec![
        health(
            &mut events,
            recent(300),
            json!({"capabilities": ["screen_lock"]}),
        ),
        health(
            &mut events,
            recent(200),
            json!({"capabilities": [], "code": "lock-unconfirmed", "gap_ms": 0}),
        ),
        health(
            &mut events,
            recent(100),
            json!({"code": "dropped-age", "gap_ms": 180_000}),
        ),
        events.heartbeat(recent(90), project, "vscode", Some("rust")),
    ];
    let sent = h
        .post("/api/v1/events/batch", &laptop, json!({"events": batch}))
        .await;
    assert!(sent.status.is_success(), "{}", sent.body);

    // A retry is one retained observation, even if both HTTP requests succeeded.
    let retry = h
        .post("/api/v1/events/batch", &laptop, json!({"events": batch}))
        .await;
    assert!(retry.status.is_success(), "{}", retry.body);
    let list = h.get("/api/v1/integrations", &member).await;
    assert_eq!(list.status, 200, "{}", list.body);
    let laptop_view = device(&list.body, laptop_id);
    assert!(laptop_view["last_activity_at"].is_string(), "{laptop_view}");
    assert_eq!(laptop_view["kind"], "computer");
    assert_eq!(laptop_view["os"], "linux");
    assert!(laptop_view["last_reported_at"].is_string(), "{laptop_view}");

    let recorder = source(laptop_view, "recorder");
    assert_eq!(recorder["project_activity"]["retained_events"], 0);
    assert!(recorder["project_activity"]["first_received_at"].is_null());
    assert_eq!(recorder["coverage_reported"], true);
    assert_eq!(recorder["status"], "problem", "{recorder}");
    // The lock was last reported unconfirmed, so locked time may still count. The working report is older.
    assert_eq!(
        recorder["screen_lock"]["state"], "unconfirmed",
        "{recorder}"
    );
    assert_eq!(recorder["problems"][0]["code"], "dropped-age");
    assert_eq!(recorder["problems"][0]["gap_seconds"], 180);
    assert_eq!(recorder["problems"].as_array().unwrap().len(), 1);

    // The editor reported no coverage at all, so it's unknown, not healthy.
    let editor = source(laptop_view, "vscode");
    assert_eq!(editor["project_activity"]["retained_events"], 1);
    assert_eq!(
        editor["project_activity"]["first_received_at"],
        laptop_view["last_activity_at"]
    );
    assert_eq!(
        editor["project_activity"]["last_received_at"],
        laptop_view["last_activity_at"]
    );
    assert_eq!(editor["coverage_reported"], false, "{editor}");
    assert_eq!(editor["status"], "unknown", "{editor}");
    assert!(editor["screen_lock"].is_null());
    assert_eq!(editor["problems"], json!([]));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn conflicting_activity_is_removed_from_both_sources_and_setup(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("conflicted-activity").await;
    let (key, id) = h.pair(&member).await;
    let project = h.project(&key, "Setup").await;
    let mut events = Events {
        device: id,
        sequence: 0,
    };
    let original = events.heartbeat(recent(2), project, "vscode", None);
    let mut conflict = original.clone();
    conflict["source_id"] = json!("vim");
    conflict["payload"]["editor"] = json!("vim");
    let upload = "/api/v1/events/batch";
    assert_eq!(
        statuses(&h.post(upload, &key, json!({"events":[original]})).await),
        ["accepted"]
    );
    let list = h.get("/api/v1/integrations", &member).await;
    assert!(device(&list.body, id)["last_activity_at"].is_string());
    assert_eq!(
        statuses(
            &h.post(upload, &key, json!({"events":[conflict, original]}))
                .await
        ),
        ["conflict", "duplicate"]
    );
    let list = h.get("/api/v1/integrations", &member).await;
    let view = device(&list.body, id);
    assert!(view["last_activity_at"].is_null());
    for name in ["vim", "vscode"] {
        let activity = &source(view, name)["project_activity"];
        assert_eq!(activity["retained_events"], 0);
        assert!(activity["first_received_at"].is_null());
        assert!(activity["last_received_at"].is_null());
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_working_screen_lock_is_reported_as_working(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("locked-out").await;
    let (laptop, laptop_id) = h.pair_as(&member, "linux-x86_64").await;
    let mut events = Events {
        device: laptop_id,
        sequence: 0,
    };
    let sent = h
        .post(
            "/api/v1/events/batch",
            &laptop,
            json!({"events": [health(&mut events, recent(20), json!({"capabilities": ["screen_lock"]}))]}),
        )
        .await;
    assert!(sent.status.is_success(), "{}", sent.body);
    let list = h.get("/api/v1/integrations", &member).await;
    assert!(device(&list.body, laptop_id)["last_activity_at"].is_null());
    let recorder = source(device(&list.body, laptop_id), "recorder");
    assert_eq!(recorder["screen_lock"]["state"], "working", "{recorder}");
    assert_eq!(recorder["status"], "ok", "{recorder}");
    assert_eq!(recorder["problems"], json!([]));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn only_the_newest_ten_problems_are_kept_and_they_come_newest_first(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("many-drops").await;
    let (laptop, laptop_id) = h.pair_as(&member, "linux-x86_64").await;
    let mut events = Events {
        device: laptop_id,
        sequence: 0,
    };
    let batch: Vec<Value> = (0..12)
        .map(|i| {
            health(
                &mut events,
                recent(120 - i * 5),
                json!({"code": "dropped-size", "gap_ms": 1000 * (i + 1)}),
            )
        })
        .collect();
    assert!(
        h.post("/api/v1/events/batch", &laptop, json!({"events": batch}))
            .await
            .status
            .is_success()
    );
    let list = h.get("/api/v1/integrations", &member).await;
    let problems = source(device(&list.body, laptop_id), "recorder")["problems"].clone();
    assert_eq!(problems.as_array().unwrap().len(), 10, "{problems}");
    // Drops 0 to 11 are the oldest to newest; the newest ten are kept, so the first is drop 11 (12 s) and the last drop 2 (3 s).
    assert_eq!(problems[0]["gap_seconds"], 12, "{problems}");
    assert_eq!(problems[9]["gap_seconds"], 3, "{problems}");
    assert!(problems[0]["at"].as_str().unwrap() > problems[9]["at"].as_str().unwrap());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_editor_key_has_no_operating_system_and_nothing_reported_yet(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("key-holder").await;
    let key = h
        .post(
            "/api/v1/devices/wakatime-keys",
            &member,
            json!({"label": "Editors"}),
        )
        .await;
    assert_eq!(key.status, 201, "{}", key.body);
    let id: Uuid = key.body["device_id"].as_str().unwrap().parse().unwrap();
    let list = h.get("/api/v1/integrations", &member).await;
    let view = device(&list.body, id);
    assert_eq!(view["kind"], "editor_key");
    assert!(view["os"].is_null(), "{view}");
    assert!(view["last_reported_at"].is_null(), "{view}");
    assert_eq!(view["sources"], json!([]));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn revoked_devices_are_left_out_and_other_members_are_never_listed(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("first-owner").await;
    let (laptop, laptop_id) = h.pair_as(&member, "linux-x86_64").await;
    let mut events = Events {
        device: laptop_id,
        sequence: 0,
    };
    assert!(h.post("/api/v1/events/batch", &laptop, json!({"events": [health(&mut events, recent(5), json!({"code": "dropped-age", "gap_ms": 60_000}))]})).await.status.is_success());

    let other = h.sign_in("second-owner").await;
    let theirs = h.get("/api/v1/integrations", &other).await;
    assert_eq!(theirs.body, json!([]), "{}", theirs.body);

    let mine = h.get("/api/v1/integrations", &member).await;
    assert!(
        mine.body
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["id"] == json!(laptop_id))
    );
    assert_eq!(
        h.remove(&format!("/api/v1/devices/{laptop_id}"), &member)
            .await
            .status,
        204
    );
    let after = h.get("/api/v1/integrations", &member).await;
    assert!(
        after
            .body
            .as_array()
            .unwrap()
            .iter()
            .all(|d| d["id"] != json!(laptop_id)),
        "{}",
        after.body
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn reported_capabilities_do_not_create_independent_observers(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("capability-owner").await;
    let (key, id) = h.pair(&member).await;
    let (other_key, other_id) = h.pair(&member).await;
    let mut events = Events {
        device: id,
        sequence: 0,
    };
    let first = health(
        &mut events,
        recent(1),
        json!({"capabilities": ["screen_lock"]}),
    );
    let mut forwarded = health(
        &mut events,
        recent(1),
        json!({"capabilities": ["screen_lock"]}),
    );
    forwarded["source_id"] = json!("forwarded");
    let mut other = Events {
        device: other_id,
        sequence: 0,
    };
    let copy = health(
        &mut other,
        recent(1),
        json!({"capabilities": ["screen_lock"]}),
    );
    assert_eq!(
        statuses(
            &h.post(
                "/api/v1/events/batch",
                &key,
                json!({"events": [first, forwarded]})
            )
            .await
        ),
        ["accepted", "accepted"]
    );
    assert_eq!(
        statuses(
            &h.post(
                "/api/v1/events/batch",
                &other_key,
                json!({"events": [copy]})
            )
            .await
        ),
        ["accepted"]
    );
    let list = h.get("/api/v1/integrations", &member).await;
    for (device_id, source_id) in [(id, "recorder"), (id, "forwarded"), (other_id, "recorder")] {
        let view = source(device(&list.body, device_id), source_id);
        assert_eq!(view["provenance"]["observer_root"], json!(device_id));
        assert_eq!(view["provenance"]["transports"], json!(["device_key"]));
        assert_eq!(view["provenance"]["contains_unverified"], false);
        assert_eq!(view["provenance"]["independence"], "unknown");
        assert_eq!(
            view["capability_report"]["capabilities"],
            json!(["screen_lock"])
        );
        assert!(view["capability_report"]["source_version"].is_string());
        assert!(view["capability_report"]["received_at"].is_string());
        assert_eq!(view["capability_report"]["state"], "reported");
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn stale_and_conflicting_coverage_cannot_be_reported_as_healthy(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("stale-coverage").await;
    let (key, id) = h.pair(&member).await;
    let mut events = Events {
        device: id,
        sequence: 0,
    };
    let old = health(
        &mut events,
        recent(2 * 24 * 60),
        json!({"capabilities": ["screen_lock"]}),
    );
    assert_eq!(
        statuses(
            &h.post("/api/v1/events/batch", &key, json!({"events": [old]}))
                .await
        ),
        ["accepted"]
    );
    let list = h.get("/api/v1/integrations", &member).await;
    let view = source(device(&list.body, id), "recorder");
    assert_eq!(view["status"], "unknown");
    assert_eq!(view["capability_report"]["state"], "stale");
    assert!(view["screen_lock"].is_null());

    let current = health(
        &mut events,
        recent(1),
        json!({"capabilities": ["screen_lock"]}),
    );
    let mut conflict = current.clone();
    conflict["payload"] = json!({"code": "lock-unavailable"});
    assert_eq!(
        statuses(
            &h.post(
                "/api/v1/events/batch",
                &key,
                json!({"events": [current, conflict]})
            )
            .await
        ),
        ["accepted", "conflict"]
    );
    let list = h.get("/api/v1/integrations", &member).await;
    let view = source(device(&list.body, id), "recorder");
    assert_eq!(view["status"], "unknown");
    assert_eq!(view["capability_report"]["state"], "stale");
    assert!(view["screen_lock"].is_null());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn conflicting_latest_health_does_not_fall_back_to_older_healthy_claims(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("conflicted-health").await;
    let (key, id) = h.pair(&member).await;
    let mut events = Events {
        device: id,
        sequence: 0,
    };
    let old = health(
        &mut events,
        recent(5),
        json!({"capabilities": ["screen_lock"]}),
    );
    let at = recent(1);
    let current = health(&mut events, at, json!({"capabilities": ["screen_lock"]}));
    let mut conflict = current.clone();
    conflict["payload"] = json!({"code": "lock-unavailable"});
    assert_eq!(
        statuses(
            &h.post(
                "/api/v1/events/batch",
                &key,
                json!({"events": [old, current, conflict]})
            )
            .await
        ),
        ["accepted", "accepted", "conflict"]
    );
    let list = h.get("/api/v1/integrations", &member).await;
    let view = source(device(&list.body, id), "recorder");
    assert_eq!(view["status"], "unknown");
    assert_eq!(view["coverage_conflicted"], true);
    assert!(view["screen_lock"].is_null());
    // Neither a clean report at the same instant nor a later unrelated capability
    // resolves a conflicting lock observation.
    let tied = health(&mut events, at, json!({"capabilities":["screen_lock"]}));
    let unrelated = health(&mut events, recent(0), json!({"capabilities":["editor"]}));
    assert_eq!(
        statuses(
            &h.post(
                "/api/v1/events/batch",
                &key,
                json!({"events":[tied, unrelated]})
            )
            .await
        ),
        ["accepted", "accepted"]
    );
    let list = h.get("/api/v1/integrations", &member).await;
    let view = source(device(&list.body, id), "recorder");
    assert_eq!(view["status"], "unknown", "{view}");
    assert_eq!(view["coverage_conflicted"], true);
    assert!(view["screen_lock"].is_null());
    assert_eq!(view["capability_report"]["capabilities"], json!(["editor"]));
    let next = health(
        &mut events,
        recent(0),
        json!({"capabilities": ["screen_lock"]}),
    );
    assert_eq!(
        statuses(
            &h.post("/api/v1/events/batch", &key, json!({"events": [next]}))
                .await
        ),
        ["accepted"]
    );
    let list = h.get("/api/v1/integrations", &member).await;
    let view = source(device(&list.body, id), "recorder");
    assert_eq!(view["status"], "ok");
    assert_eq!(view["coverage_conflicted"], false);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn historical_receipt_cannot_be_refreshed_by_retrying_health(db: PgPool) {
    let h = Harness::new(db.clone());
    let member = h.sign_in("retry-health").await;
    let (key, id) = h.pair(&member).await;
    let mut events = Events {
        device: id,
        sequence: 0,
    };
    let event = health(
        &mut events,
        recent(1),
        json!({"capabilities": ["screen_lock"]}),
    );
    let batch = json!({"events": [event]});
    assert_eq!(
        statuses(&h.post("/api/v1/events/batch", &key, batch.clone()).await),
        ["accepted"]
    );
    sqlx::query("UPDATE events SET received_at = now() - interval '2 days' WHERE device_id = $1")
        .bind(id)
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        statuses(&h.post("/api/v1/events/batch", &key, batch).await),
        ["duplicate"]
    );
    let list = h.get("/api/v1/integrations", &member).await;
    let view = source(device(&list.body, id), "recorder");
    assert_eq!(view["status"], "unknown");
    assert_eq!(view["capability_report"]["state"], "stale");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn apps_and_devices_cannot_read_source_health(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("closed-book").await;
    let (laptop, _) = h.pair_as(&member, "linux-x86_64").await;
    assert_eq!(h.get("/api/v1/integrations", &laptop).await.status, 403);
    let token = authorize(&h, &member, "time:read", None).await;
    assert_eq!(
        h.get("/api/v1/integrations", &bearer(&token)).await.status,
        403
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn opposite_order_browser_approvals_need_their_own_durable_project_activity(db: PgPool) {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use sha2::{Digest, Sha256};
    let h = Harness::new(db);
    let account = h.sign_in("two-laptops").await;
    let mut approvals = Vec::new();
    for ch in ["X", "Y"] {
        let verifier = ch.repeat(43);
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let a = h
            .post(
                "/api/v1/devices/browser-codes",
                &account,
                json!({"challenge":challenge,"label":"Identical"}),
            )
            .await;
        assert_eq!(a.status, 201, "{}", a.body);
        approvals.push((a.body, verifier));
    }
    let mut registered = Vec::new();
    for (a, verifier) in approvals.iter().rev() {
        let r = h
            .post(
                "/api/v1/devices/register",
                &Auth::default(),
                json!({"platform":"linux","code":a["code"],"code_verifier":verifier}),
            )
            .await;
        assert_eq!(r.status, 201, "{}", r.body);
        assert_eq!(r.body["device_id"], a["attempt_id"]);
        let id: Uuid = r.body["device_id"].as_str().unwrap().parse().unwrap();
        registered.push((
            bearer(r.body["token"].as_str().unwrap()),
            Events {
                device: id,
                sequence: 0,
            },
        ));
    }
    let project = h.project(&registered[0].0, "Reversed").await;
    let (token, events) = &mut registered[1];
    let report = health(events, recent(50), json!({"capabilities":["screen_lock"]}));
    assert_eq!(
        h.post("/api/v1/events/batch", token, json!({"events":[report]}))
            .await
            .status,
        202
    );
    for i in 0..2 {
        let (token, events) = &mut registered[i];
        let write = events.heartbeat(recent(20), project, "vscode", None);
        assert_eq!(
            h.post("/api/v1/events/batch", token, json!({"events":[write]}))
                .await
                .status,
            202
        );
        let list = h.get("/api/v1/integrations", &account).await;
        for (j, (_, e)) in registered.iter().enumerate() {
            assert_eq!(
                device(&list.body, e.device)["last_activity_at"].is_string(),
                j <= i
            );
        }
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn one_throttled_recorder_cannot_consume_all_network_slots_and_retry_is_idempotent(
    db: PgPool,
) {
    use tandem_server::{AppState, Config, app, limits::Rate};
    let mut cfg = Config::new(ORIGIN, tandem_engine::Policy::strict()).unwrap();
    cfg.shared_uploads = true;
    cfg.limits.credential = Rate {
        per_second: 0.01,
        burst: 2.0,
    };
    cfg.limits.client = Rate {
        per_second: 0.01,
        burst: 3.0,
    };
    let state = AppState::new(db.clone(), cfg);
    let h = Harness {
        app: app(state.clone()),
        state,
    };
    let user = h.sign_in("campus").await;
    let (a, aid) = h.pair(&user).await;
    let (b, bid) = h.pair(&user).await;
    let project = h.project(&a, "Demo").await;
    let batch = |device| {
        let mut events = Events {
            device,
            sequence: 0,
        };
        json!({"events":[events.heartbeat(recent(50),project,"vim",None)]})
    };
    let upload = "/api/v1/events/batch";
    let noisy = batch(aid);
    let quiet = batch(bid);
    assert_eq!(h.post(upload, &a, noisy.clone()).await.status, 202);
    for _ in 0..6 {
        assert_eq!(h.post(upload, &a, noisy.clone()).await.status, 429);
    }
    for _ in 0..2 {
        assert_eq!(h.post(upload, &b, quiet.clone()).await.status, 202);
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM events WHERE device_id=$1")
        .bind(bid)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(count, 1);
    // Fresh unauthenticated traffic still consumes the finite address budget.
    for _ in 0..3 {
        assert_eq!(
            h.post(upload, &Auth::default(), quiet.clone()).await.status,
            401
        );
    }
    assert_eq!(h.post(upload, &Auth::default(), quiet).await.status, 429);
}
