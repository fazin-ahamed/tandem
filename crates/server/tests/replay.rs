// SPDX-License-Identifier: AGPL-3.0-only

mod common;

use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use tandem_events::Event;
use tandem_server::{MIGRATOR, reconcile};
use uuid::Uuid;

async fn ledger(db: &PgPool, user: Uuid) -> Value {
    sqlx::query_scalar("SELECT to_jsonb(l) FROM ledgers l JOIN current_ledgers c USING (user_id, policy_id, revision)
        WHERE l.user_id = $1 AND l.policy_id = 'strict-v1'")
        .bind(user).fetch_one(db).await.unwrap()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn new_inputs_without_changed_outputs_keep_the_revision_and_frozen_identity(db: PgPool) {
    let h = Harness::new(db.clone());
    let member = h.sign_in("input-owner").await;
    let user: Uuid = h.get("/api/v1/me", &member).await.body["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let (device, id) = h.pair(&member).await;
    let project = h.project(&device, "app").await;
    let mut events = Events {
        device: id,
        sequence: 0,
    };
    let typing = events.typing(recent(20), M, project);
    let reply = h
        .post(
            "/api/v1/events/batch",
            &device,
            json!({"events": [typing.clone()]}),
        )
        .await;
    assert_eq!(reply.status, 202, "{}", reply.body);
    h.drain().await;
    let before = ledger(&db, user).await;
    assert_eq!(
        before["input_digest"],
        tandem_engine::input_digest(
            &[Event::parse(&typing).unwrap()],
            before["cutoff_ms"].as_i64().unwrap()
        )
    );
    let time = h
        .get(
            &format!(
                "/api/v1/projects/{project}/time?from={}&to={}",
                iso(recent(60)),
                iso(recent(-1))
            ),
            &member,
        )
        .await;
    assert_eq!(time.status, 200, "{}", time.body);
    let pinned = h
        .post(
            "/api/v1/measurements",
            &member,
            json!({
                "project_id": project, "from": time.body["from"], "to": time.body["to"],
                "expected_revision": time.body["revision"]
            }),
        )
        .await;
    assert_eq!(pinned.status, 201, "{}", pinned.body);
    assert_eq!(pinned.body["total_seconds"], 60);

    let health = events.event(
        recent(2),
        "source.health",
        "unknown",
        None,
        json!({"capabilities": ["lock_state"]}),
    );
    let reply = h
        .post(
            "/api/v1/events/batch",
            &device,
            json!({"events": [health.clone()]}),
        )
        .await;
    assert_eq!(reply.status, 202, "{}", reply.body);
    h.drain().await;
    assert_eq!(ledger(&db, user).await, before);
    let current: Value = sqlx::query_scalar(
        "SELECT to_jsonb(c) FROM current_ledgers c WHERE user_id = $1 AND policy_id = 'strict-v1'",
    )
    .bind(user)
    .fetch_one(&db)
    .await
    .unwrap();
    let latest_cutoff = current["input_cutoff_ms"].as_i64().unwrap();
    assert!(latest_cutoff >= before["cutoff_ms"].as_i64().unwrap());
    assert_eq!(
        current["input_digest"],
        tandem_engine::input_digest(
            &[
                Event::parse(&typing).unwrap(),
                Event::parse(&health).unwrap()
            ],
            latest_cutoff
        )
    );
    assert_ne!(current["input_digest"], before["input_digest"]);
    assert_eq!(current["revision"], before["revision"]);
    let kept = h
        .get(
            &format!(
                "/api/v1/measurements/{}",
                pinned.body["id"].as_str().unwrap()
            ),
            &member,
        )
        .await;
    assert_eq!(kept.status, 200, "{}", kept.body);
    assert_eq!(kept.body["total_seconds"], 60);
    assert_eq!(kept.body["superseded"], false);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn conflicting_inputs_are_fingerprinted_and_recompute_does_not_mint_revisions(db: PgPool) {
    let h = Harness::new(db.clone());
    let member = h.sign_in("conflict-inputs").await;
    let user: Uuid = h.get("/api/v1/me", &member).await.body["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let (device, id) = h.pair(&member).await;
    let a = h.project(&device, "first").await;
    let b = h.project(&device, "second").await;
    let mut events = Events {
        device: id,
        sequence: 0,
    };
    let one = events.typing(recent(20), M, a);
    let mut two = one.clone();
    two["project_id"] = json!(b);
    let reply = h
        .post(
            "/api/v1/events/batch",
            &device,
            json!({"events": [one.clone(), two.clone()]}),
        )
        .await;
    assert_eq!(statuses(&reply), ["accepted", "conflict"]);
    h.drain().await;
    let before = ledger(&db, user).await;
    let cutoff = before["cutoff_ms"].as_i64().unwrap();
    assert_eq!(
        before["input_digest"],
        tandem_engine::input_digest(
            &[Event::parse(&one).unwrap(), Event::parse(&two).unwrap()],
            cutoff
        )
    );
    assert_ne!(
        before["input_digest"],
        tandem_engine::input_digest(&[], cutoff)
    );
    assert_eq!(before["detail"]["findings"].as_array().unwrap().len(), 2);
    for _ in 0..3 {
        let mut tx = db.begin().await.unwrap();
        reconcile::recompute(&h.state, &mut tx, user).await.unwrap();
        tx.commit().await.unwrap();
        assert_eq!(ledger(&db, user).await, before);
    }
    let reply = h
        .post(
            "/api/v1/events/batch",
            &device,
            json!({"events": [two, one]}),
        )
        .await;
    assert_eq!(statuses(&reply), ["duplicate", "duplicate"]);
    assert_eq!(ledger(&db, user).await, before);
}

#[sqlx::test(migrations = false)]
async fn additive_migrations_do_not_relabel_populated_history(db: PgPool) {
    for migration in [
        include_str!("../../../migrations/0001_v3.sql"),
        include_str!("../../../migrations/0002_hackclub.sql"),
        include_str!("../../../migrations/0003_leaderboard_repo.sql"),
        include_str!("../../../migrations/0004_pairing.sql"),
        include_str!("../../../migrations/0005_recent_access_sources.sql"),
    ] {
        sqlx::raw_sql(migration).execute(&db).await.unwrap();
    }
    let user = Uuid::new_v4();
    let device = Uuid::new_v4();
    sqlx::query("INSERT INTO users (id, handle) VALUES ($1, 'historical-owner')")
        .bind(user)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO devices (id, user_id, label, token_digest) VALUES ($1, $2, 'Historical', $3)",
    )
    .bind(device)
    .bind(user)
    .bind(vec![1_u8; 32])
    .execute(&db)
    .await
    .unwrap();
    let mut events = Events {
        device,
        sequence: 0,
    };
    let event = events.event(recent(5), "source.health", "unknown", None, json!({}));
    let checked = Event::parse(&event).unwrap();
    sqlx::query("INSERT INTO events (user_id, device_id, event_id, digest, occurred_at_ms, source_id, event_type, envelope)
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8)")
        .bind(user).bind(device).bind(checked.envelope.event_id).bind(checked.digest().to_vec())
        .bind(checked.envelope.occurred_at_ms).bind(checked.envelope.source_id.as_str())
        .bind(&checked.envelope.event_type).bind(event).execute(&db).await.unwrap();
    sqlx::query("INSERT INTO ledgers (user_id, policy_id, revision, policy_digest, engine_version, content_digest, ledger_digest, cutoff_ms, detail)
        VALUES ($1, 'strict-v1', 1, 'historical-policy', '1.3.0', $2, 'historical-ledger', $3, '{}')")
        .bind(user).bind(vec![2_u8; 32]).bind(recent(1)).execute(&db).await.unwrap();
    sqlx::query(
        "INSERT INTO current_ledgers (user_id, policy_id, revision) VALUES ($1, 'strict-v1', 1)",
    )
    .bind(user)
    .execute(&db)
    .await
    .unwrap();
    let before_event: Value = sqlx::query_scalar("SELECT to_jsonb(e) FROM events e")
        .fetch_one(&db)
        .await
        .unwrap();
    let before_ledger = ledger(&db, user).await;
    for migration in [
        include_str!("../../../migrations/0006_observation_provenance.sql"),
        include_str!("../../../migrations/0007_replay_inputs.sql"),
    ] {
        sqlx::raw_sql(migration).execute(&db).await.unwrap();
    }
    let mut after_event: Value = sqlx::query_scalar("SELECT to_jsonb(e) FROM events e")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(
        after_event
            .as_object_mut()
            .unwrap()
            .remove("ingest_channel"),
        Some(Value::Null)
    );
    assert_eq!(
        after_event.as_object_mut().unwrap().remove("observer_root"),
        Some(Value::Null)
    );
    assert_eq!(after_event, before_event);
    let mut after_ledger = ledger(&db, user).await;
    assert_eq!(
        after_ledger.as_object_mut().unwrap().remove("input_digest"),
        Some(Value::Null)
    );
    assert_eq!(after_ledger, before_ledger);
    let current: Value = sqlx::query_scalar("SELECT to_jsonb(c) FROM current_ledgers c")
        .fetch_one(&db)
        .await
        .unwrap();
    assert!(current["input_digest"].is_null());
    assert!(current["input_cutoff_ms"].is_null());
}
