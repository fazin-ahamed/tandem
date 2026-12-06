// SPDX-License-Identifier: AGPL-3.0-only

mod common;

use common::*;
use serde_json::json;
use sqlx::PgPool;
use tandem_events::Event;
use tandem_server::{MIGRATOR, retention};

#[sqlx::test(migrator = "MIGRATOR")]
async fn provenance_comes_from_the_channel_not_the_envelope(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("provenance-owner").await;
    let other = h.sign_in("other-owner").await;
    let (device, id) = h.pair(&member).await;
    let project = h.project(&device, "app").await;
    let mut events = Events {
        device: id,
        sequence: 0,
    };
    let mut event = events.typing(recent(5), M, project);
    event["source_id"] = json!("wakatime");
    let mut forged = events.typing(recent(3), M, project);
    forged["provider_verified"] = json!(true);
    let reply = h
        .post(
            "/api/v1/events/batch",
            &device,
            json!({"events": [event, forged]}),
        )
        .await;
    assert_eq!(reply.status, 202, "{}", reply.body);
    assert_eq!(statuses(&reply), ["accepted", "rejected"]);

    let exported = h.get("/api/v1/export", &member).await;
    assert_eq!(exported.status, 200, "{}", exported.body);
    let receipts = exported.body["event_receipts"]
        .as_array()
        .expect("receipts are exported");
    assert_eq!(receipts.len(), 1);
    assert_eq!(receipts[0]["transport"], "device_key");
    assert_eq!(receipts[0]["observer_root"], id.to_string());
    assert_eq!(receipts[0]["derived"], false);
    assert_eq!(exported.body["events"][0]["source_id"], "wakatime");
    assert!(
        exported.body["events"][0]
            .get("provider_verified")
            .is_none()
    );
    assert_eq!(
        h.get("/api/v1/export", &other).await.body["event_receipts"],
        json!([])
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn research_artifact_shapes_are_not_production_batches(db: PgPool) {
    let h = Harness::new(db.clone());
    let member = h.sign_in("synthetic-boundary").await;
    let (device, _) = h.pair(&member).await;
    for artifact in [
        json!({"digest": "sha256:fixture", "report": {"synthetic_only": true}}),
        json!({"manifest": {"generator_version": 1}, "observations": {}, "reference": {}}),
        json!({"cutoff_ms": recent(1), "events": []}),
        json!({"synthetic_only": true, "events": []}),
    ] {
        let reply = h.post("/api/v1/events/batch", &device, artifact).await;
        assert_eq!(reply.status, 422, "{}", reply.body);
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM events")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn retries_preserve_the_first_receipt_and_conflicts_keep_their_own(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("retry-owner").await;
    let (device, id) = h.pair(&member).await;
    let project = h.project(&device, "app").await;
    let mut events = Events {
        device: id,
        sequence: 0,
    };
    let event = events.typing(recent(5), M, project);
    let batch = json!({"events": [event.clone()]});
    assert_eq!(
        statuses(&h.post("/api/v1/events/batch", &device, batch.clone()).await),
        ["accepted"]
    );
    let first = h.get("/api/v1/export", &member).await.body["event_receipts"][0].clone();
    assert!(first.is_object(), "first receipt must exist");
    assert_eq!(
        statuses(&h.post("/api/v1/events/batch", &device, batch).await),
        ["duplicate"]
    );
    assert_eq!(
        h.get("/api/v1/export", &member).await.body["event_receipts"][0],
        first
    );

    let mut conflicting = event.clone();
    conflicting["duration_ms"] = json!(2 * M);
    let reply = h
        .post(
            "/api/v1/events/batch",
            &device,
            json!({"events": [conflicting, event]}),
        )
        .await;
    assert_eq!(statuses(&reply), ["conflict", "duplicate"]);
    let exported = h.get("/api/v1/export", &member).await;
    let receipts = exported.body["event_receipts"].as_array().unwrap();
    assert_eq!(receipts.len(), 2);
    assert!(receipts.contains(&first));
    assert_ne!(receipts[0]["event_digest"], receipts[1]["event_digest"]);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn concurrent_retries_are_duplicates_not_server_errors(db: PgPool) {
    let h = Harness::new(db.clone());
    let member = h.sign_in("parallel-retries").await;
    let (device, id) = h.pair(&member).await;
    let project = h.project(&device, "app").await;
    let mut events = Events {
        device: id,
        sequence: 0,
    };
    for _ in 0..8 {
        let batch = json!({"events": [events.typing(recent(5), M, project)]});
        let replies = tokio::join!(
            h.post("/api/v1/events/batch", &device, batch.clone()),
            h.post("/api/v1/events/batch", &device, batch.clone()),
            h.post("/api/v1/events/batch", &device, batch.clone()),
            h.post("/api/v1/events/batch", &device, batch),
        );
        let mut accepted = 0;
        for reply in [replies.0, replies.1, replies.2, replies.3] {
            assert_eq!(reply.status, 202, "{}", reply.body);
            let result = statuses(&reply);
            assert!(
                result == ["accepted"] || result == ["duplicate"],
                "{result:?}"
            );
            accepted += usize::from(result == ["accepted"]);
        }
        assert_eq!(accepted, 1);
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM events")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(count, 8);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn concurrent_conflicts_keep_at_most_two_variants(db: PgPool) {
    let h = Harness::new(db.clone());
    let member = h.sign_in("parallel-conflicts").await;
    let (device, id) = h.pair(&member).await;
    let project = h.project(&device, "app").await;
    let mut events = Events {
        device: id,
        sequence: 0,
    };
    let event = events.typing(recent(5), M, project);
    let batch = |duration| {
        let mut variant = event.clone();
        variant["duration_ms"] = json!(duration);
        json!({"events": [variant]})
    };
    let replies = tokio::join!(
        h.post("/api/v1/events/batch", &device, batch(M)),
        h.post("/api/v1/events/batch", &device, batch(2 * M)),
        h.post("/api/v1/events/batch", &device, batch(3 * M)),
        h.post("/api/v1/events/batch", &device, batch(4 * M)),
    );
    let mut results = Vec::new();
    for reply in [replies.0, replies.1, replies.2, replies.3] {
        assert_eq!(reply.status, 202, "{}", reply.body);
        results.extend(statuses(&reply));
    }
    results.sort();
    assert_eq!(results, ["accepted", "conflict", "rejected", "rejected"]);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM events")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(count, 2);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn compat_receipts_are_derived_and_bound_to_the_editor_key(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("compat-owner").await;
    let key = h
        .post(
            "/api/v1/devices/wakatime-keys",
            &member,
            json!({"label": "Editor"}),
        )
        .await;
    assert_eq!(key.status, 201, "{}", key.body);
    let editor = bearer(key.body["api_key"].as_str().unwrap());
    let reply = h
        .post(
            "/api/compat/wakatime/v1/users/current/heartbeats",
            &editor,
            json!({"project": "app", "time": recent(5) / 1000}),
        )
        .await;
    assert_eq!(reply.status, 201, "{}", reply.body);
    let exported = h.get("/api/v1/export", &member).await;
    let receipt = &exported.body["event_receipts"][0];
    assert_eq!(receipt["transport"], "wakatime_compat");
    assert_eq!(receipt["observer_root"], key.body["device_id"]);
    assert_eq!(receipt["derived"], true);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn legacy_rows_remain_unverified_even_after_an_authenticated_retry(db: PgPool) {
    let h = Harness::new(db.clone());
    let member = h.sign_in("legacy-owner").await;
    let user = h.get("/api/v1/me", &member).await.body["id"]
        .as_str()
        .unwrap()
        .parse::<uuid::Uuid>()
        .unwrap();
    let (device, id) = h.pair(&member).await;
    let project = h.project(&device, "app").await;
    let mut events = Events {
        device: id,
        sequence: 0,
    };
    let event = events.typing(recent(5), M, project);
    let checked = Event::parse(&event).unwrap();
    sqlx::query("INSERT INTO events (user_id,device_id,event_id,digest,occurred_at_ms,project_id,source_id,event_type,envelope)
        VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)")
        .bind(user).bind(id).bind(checked.envelope.event_id).bind(checked.digest().to_vec())
        .bind(checked.envelope.occurred_at_ms).bind(project).bind(checked.envelope.source_id.as_str())
        .bind(&checked.envelope.event_type).bind(&event).execute(&db).await.unwrap();
    let reply = h
        .post("/api/v1/events/batch", &device, json!({"events": [event]}))
        .await;
    assert_eq!(statuses(&reply), ["duplicate"]);
    let exported = h.get("/api/v1/export", &member).await;
    let receipt = &exported.body["event_receipts"][0];
    assert_eq!(receipt["transport"], "legacy_unverified");
    assert!(receipt["observer_root"].is_null());
    assert!(receipt["derived"].is_null());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn event_retention_and_account_deletion_remove_receipts(db: PgPool) {
    let h = Harness::new(db.clone());
    let member = h.sign_in("expiry-owner").await;
    let (device, id) = h.pair(&member).await;
    let project = h.project(&device, "app").await;
    let mut events = Events {
        device: id,
        sequence: 0,
    };
    let now = chrono::Utc::now().timestamp_millis();
    let reply = h
        .post(
            "/api/v1/events/batch",
            &device,
            json!({"events": [events.typing(now - 5 * M, M, project)]}),
        )
        .await;
    assert_eq!(reply.status, 202, "{}", reply.body);
    assert_eq!(
        h.get("/api/v1/export", &member).await.body["event_receipts"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let summary = retention::expire(&h.state, now + 40 * 86_400_000)
        .await
        .unwrap();
    assert_eq!(summary.events_deleted, 1);
    let remaining: i64 = sqlx::query_scalar("SELECT count(*) FROM events")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(remaining, 0);

    let reply = h
        .post(
            "/api/v1/events/batch",
            &device,
            json!({"events": [events.typing(now - 3 * M, M, project)]}),
        )
        .await;
    assert_eq!(reply.status, 202, "{}", reply.body);
    let deleted = h
        .delete(
            "/api/v1/account",
            &member,
            json!({"confirm": "expiry-owner"}),
        )
        .await;
    assert_eq!(deleted.status, 204, "{}", deleted.body);
    let remaining: i64 = sqlx::query_scalar("SELECT count(*) FROM events")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(remaining, 0);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_generated_source_id_never_becomes_a_measured_hour(db: PgPool) {
    // M62, I16: the research simulator stamps `fixture` on the traces it generates. The generator's own
    // envelopes stay parseable, so the wall has to be the intake path itself.
    let h = Harness::new(db.clone());
    let member = h.sign_in("generated-source").await;
    let (device, id) = h.pair(&member).await;
    let project = h.project(&device, "app").await;
    let mut events = Events {
        device: id,
        sequence: 0,
    };
    let mut batch = Vec::new();
    for reserved in [
        "fixture",
        "synthetic",
        "simulator",
        "generator",
        "fixture.slow_hardware",
    ] {
        let mut event = events.typing(recent(5), M, project);
        event["source_id"] = json!(reserved);
        batch.push(event);
    }
    // A source that only sounds like a reserved one is still an ordinary adapter.
    let mut ordinary = events.typing(recent(4), M, project);
    ordinary["source_id"] = json!("fixtures");
    batch.push(ordinary);
    let reply = h
        .post("/api/v1/events/batch", &device, json!({"events": batch}))
        .await;
    assert_eq!(reply.status, 202, "{}", reply.body);
    let results = reply.body["results"].as_array().unwrap();
    assert_eq!(
        statuses(&reply),
        [
            "rejected", "rejected", "rejected", "rejected", "rejected", "accepted"
        ],
        "{results:?}"
    );
    for result in results.iter().take(5) {
        assert_eq!(
            result["reason"].as_str().unwrap(),
            "the source id is reserved for research generation",
            "{result:?}"
        );
    }
    let stored: i64 =
        sqlx::query_scalar("SELECT count(*) FROM events WHERE source_id <> 'fixtures'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(stored, 0, "a refused event leaves nothing behind");
    let kept: Vec<String> = sqlx::query_scalar("SELECT source_id FROM events")
        .fetch_all(&db)
        .await
        .unwrap();
    assert_eq!(kept, ["fixtures"]);
}
