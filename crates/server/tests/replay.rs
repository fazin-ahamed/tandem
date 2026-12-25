// SPDX-License-Identifier: AGPL-3.0-only

mod common;

use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use tandem_events::Event;
use tandem_server::{MIGRATOR, reconcile, retention};
use uuid::Uuid;

async fn ledger(db: &PgPool, user: Uuid) -> Value {
    sqlx::query_scalar("SELECT to_jsonb(l) FROM ledgers l JOIN current_ledgers c USING (user_id, policy_id, revision)
        WHERE l.user_id = $1 AND l.policy_id = 'strict-v1'")
        .bind(user).fetch_one(db).await.unwrap()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn full_reconcile_stores_each_policy_and_shared_input_identity(db: PgPool) {
    let h = Harness::new(db.clone());
    let member = h.sign_in("policy-replay").await;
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
    let start = recent(20);
    let mut batch = events.run(start, start + 4 * M, project, "example", "codex", None);
    batch.push(events.typing(start + M, M, project));
    let parsed: Vec<_> = batch.iter().map(|row| Event::parse(row).unwrap()).collect();
    let uploaded = h
        .post("/api/v1/events/batch", &device, json!({"events": batch}))
        .await;
    assert_eq!(statuses(&uploaded), ["accepted", "accepted", "accepted"]);
    h.drain().await;

    let stored: Vec<(String, i64, String, String, String)> = sqlx::query_as(
        "SELECT l.policy_id, l.cutoff_ms, l.ledger_digest, l.input_digest, c.input_digest
         FROM ledgers l JOIN current_ledgers c USING (user_id, policy_id, revision)
         WHERE l.user_id = $1 ORDER BY l.policy_id",
    )
    .bind(user)
    .fetch_all(&db)
    .await
    .unwrap();
    let policies = [
        tandem_engine::Policy::diminishing(),
        tandem_engine::Policy::strict(),
    ];
    assert_eq!(stored.len(), policies.len());
    assert_eq!(stored[0].1, stored[1].1, "one cutoff for this reconcile");
    assert_eq!(stored[0].3, stored[1].3, "one observed input reference");
    for ((id, cutoff, digest, frozen_input, current_input), policy) in
        stored.into_iter().zip(policies)
    {
        assert_eq!(id, policy.id);
        assert_eq!(
            digest,
            tandem_engine::compute(&parsed, &policy, cutoff).digest
        );
        assert_eq!(frozen_input, tandem_engine::input_digest(&parsed, cutoff));
        assert_eq!(current_input, frozen_input);
    }
    let official = h
        .get(
            &format!(
                "/api/v1/projects/{project}/time?from={}&to={}",
                iso(start),
                iso(start + 5 * M)
            ),
            &member,
        )
        .await;
    assert_eq!(official.status, 200, "{}", official.body);
    assert_eq!(official.body["policy_id"], "strict-v1");
    assert_eq!(official.body["total_seconds"], 60);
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
    assert_eq!(time.body["estimator_version"], before["engine_version"]);
    assert_eq!(time.body["input_digest"], before["input_digest"]);
    assert_eq!(time.body["input_cutoff_ms"], before["cutoff_ms"]);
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
    for field in ["estimator_version", "input_digest", "input_cutoff_ms"] {
        assert_eq!(kept.body[field], pinned.body[field]);
        assert_eq!(kept.body[field], time.body[field]);
    }
    let latest = h
        .get(
            &format!(
                "/api/v1/projects/{project}/time?from={}&to={}",
                time.body["from"].as_str().unwrap(),
                time.body["to"].as_str().unwrap()
            ),
            &member,
        )
        .await;
    assert_eq!(latest.body["input_digest"], before["input_digest"]);
    assert_ne!(latest.body["input_digest"], current["input_digest"]);

    let id: Uuid = pinned.body["id"].as_str().unwrap().parse().unwrap();
    sqlx::query("UPDATE measurements SET response = response - ARRAY['estimator_version','input_digest','input_cutoff_ms'] WHERE id = $1")
        .bind(id).execute(&db).await.unwrap();
    let legacy = h.get(&format!("/api/v1/measurements/{id}"), &member).await;
    assert_eq!(legacy.status, 200, "{}", legacy.body);
    assert_eq!(legacy.body["total_seconds"], 60);
    for field in ["estimator_version", "input_digest", "input_cutoff_ms"] {
        assert!(legacy.body.get(field).is_none());
    }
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

#[sqlx::test(migrator = "MIGRATOR")]
async fn frozen_evidence_reports_current_expiry_without_rewriting_the_measurement(db: PgPool) {
    let h = Harness::new(db.clone());
    let member = h.sign_in("frozen-evidence").await;
    let (device, id) = h.pair(&member).await;
    let project = h.project(&device, "history").await;
    let mut events = Events {
        device: id,
        sequence: 0,
    };
    let reply = h
        .post(
            "/api/v1/events/batch",
            &device,
            json!({"events": [events.typing(recent(20), M, project)]}),
        )
        .await;
    assert_eq!(reply.status, 202, "{}", reply.body);
    h.drain().await;
    let pinned = h
        .post(
            "/api/v1/measurements",
            &member,
            json!({
                "project_id": project, "from": iso(recent(60)), "to": iso(recent(-1))
            }),
        )
        .await;
    assert_eq!(pinned.status, 201, "{}", pinned.body);
    let path = format!(
        "/api/v1/measurements/{}/evidence",
        pinned.body["id"].as_str().unwrap()
    );
    let before = h.get(&path, &member).await;
    assert_eq!(before.status, 200, "{}", before.body);
    assert_eq!(before.body["sources"], json!(["vscode"]));
    let later = chrono::Utc::now().timestamp_millis() + 40 * tandem_engine::DAY_MS;
    assert_eq!(
        retention::expire(&h.state, later)
            .await
            .unwrap()
            .events_deleted,
        1
    );
    let after = h.get(&path, &member).await;
    assert_eq!(after.status, 200, "{}", after.body);
    assert_eq!(
        after.body["reasons"][0]["code"], "RETENTION_EXPIRED",
        "{}",
        after.body
    );
    assert_eq!(after.body["source_availability"], "expired");
    assert_eq!(before.body["source_availability"], "available");
    assert_eq!(after.body["sources"], json!([]));
    assert_eq!(after.body["credit"], before.body["credit"]);
    assert_eq!(after.body["status"], before.body["status"]);
    assert_eq!(after.body["revision"], pinned.body["revision"]);
    assert_eq!(after.body["policy_id"], pinned.body["policy_id"]);
    assert_eq!(after.body["from"], pinned.body["from"]);
    assert_eq!(after.body["to"], pinned.body["to"]);
    assert_eq!(after.body["evaluated_at"], before.body["evaluated_at"]);
    assert!(
        after.body["evaluated_at"]
            .as_str()
            .unwrap()
            .parse::<chrono::DateTime<chrono::Utc>>()
            .is_ok()
    );
    let kept = h
        .get(
            &format!(
                "/api/v1/measurements/{}",
                pinned.body["id"].as_str().unwrap()
            ),
            &member,
        )
        .await;
    for field in [
        "total_seconds",
        "revision",
        "input_digest",
        "input_cutoff_ms",
        "estimator_version",
    ] {
        assert_eq!(kept.body[field], pinned.body[field]);
    }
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
        include_str!("../../../migrations/0008_measurement_history.sql"),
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

#[sqlx::test(migrator = "MIGRATOR")]
async fn switching_to_v2_keeps_frozen_time_and_pins_but_recounts_recent_work(db: PgPool) {
    use tandem_server::{AppState, Config, app};

    let old = Harness::new(db.clone());
    let member = old.sign_in("policy-switch").await;
    let (device, id) = old.pair(&member).await;
    let project = old.project(&device, "app").await;
    let mut events = Events {
        device: id,
        sequence: 0,
    };
    let at = recent(10) / 1000 * 1000;
    let batch = [
        events.typing(at - 120 * M, M, project),
        events.event(
            at,
            "human.prompt.submit",
            "human",
            Some(project),
            json!({"turn_id": "typed", "typed_ms": 70_000}),
        ),
    ];
    let upload = old
        .post("/api/v1/events/batch", &device, json!({"events": batch}))
        .await;
    assert_eq!(statuses(&upload), ["accepted", "accepted"]);
    old.drain().await;
    let from = iso(at - 150 * M);
    let to = iso(at);
    let path = format!("/api/v1/projects/{project}/time?from={from}&to={to}");
    let before = old.get(&path, &member).await.body;
    assert_eq!(before["total_seconds"], 60, "{before}");
    let request = json!({"project_id": project, "from": from, "to": to,
        "expected_revision": before["revision"]});
    let pin = old
        .post("/api/v1/measurements", &member, request.clone())
        .await;
    assert_eq!(pin.status, 201, "{}", pin.body);

    // Only the prompt is still available to replay.
    sqlx::query("INSERT INTO retention (user_id, frozen_before_ms) SELECT id, $1 FROM users")
        .bind(at - 60 * M)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("DELETE FROM events WHERE occurred_at_ms < $1")
        .bind(at - 60 * M)
        .execute(&db)
        .await
        .unwrap();
    let state = AppState::new(
        db,
        Config::new(ORIGIN, tandem_engine::Policy::strict_v2()).unwrap(),
    );
    let new = Harness {
        app: app(state.clone()),
        state,
    };
    assert_eq!(reconcile::queue_unpublished(&new.state).await.unwrap(), 1);
    new.drain().await;
    let after = new.get(&path, &member).await.body;
    assert_eq!(after["policy_id"], "strict-v2", "{after}");
    assert_eq!(after["total_seconds"], 130, "{after}");
    assert_ne!(after["revision"], before["revision"]);
    assert_eq!(
        new.post("/api/v1/measurements", &member, request)
            .await
            .status,
        409
    );
    let kept = new
        .get(
            &format!("/api/v1/measurements/{}", pin.body["id"].as_str().unwrap()),
            &member,
        )
        .await;
    assert_eq!(kept.body["policy_id"], "strict-v1");
    assert_eq!(kept.body["total_seconds"], 60);
    assert_eq!(reconcile::queue_unpublished(&new.state).await.unwrap(), 0);

    // Move the boundary past the typed prompt. Only v2 counted those 70 seconds.
    let db = new.state.db.clone();
    sqlx::query("UPDATE retention SET frozen_before_ms = $1")
        .bind(at + 1)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("DELETE FROM events")
        .execute(&db)
        .await
        .unwrap();
    let state = AppState::new(
        db,
        Config::new(ORIGIN, tandem_engine::Policy::published_strict()).unwrap(),
    );
    let latest = Harness {
        app: app(state.clone()),
        state,
    };
    assert_eq!(
        reconcile::queue_unpublished(&latest.state).await.unwrap(),
        1
    );
    latest.drain().await;
    let upgraded = latest.get(&path, &member).await.body;
    assert_eq!(upgraded["policy_id"], "strict-v5", "{upgraded}");
    assert_eq!(upgraded["total_seconds"], 130, "{upgraded}");
    assert_ne!(after["revision"], upgraded["revision"]);
    assert_ne!(before["revision"], upgraded["revision"]);
    assert_eq!(
        reconcile::queue_unpublished(&latest.state).await.unwrap(),
        0
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn v4_preserves_published_legacy_time_only_before_measured_input(db: PgPool) {
    use tandem_server::{AppState, Config, app};
    let serve = |policy| {
        let state = AppState::new(db.clone(), Config::new(ORIGIN, policy).unwrap());
        Harness {
            app: app(state.clone()),
            state,
        }
    };
    let old = serve(tandem_engine::Policy::strict_v2());
    let member = old.sign_in("upgrade").await;
    let (device, id) = old.pair(&member).await;
    let project = old.project(&device, "project").await;
    let mut events = Events {
        device: id,
        sequence: 0,
    };
    let at = recent(30) / 1000 * 1000;
    let batch = [
        events.event(
            at,
            "human.prompt.submit",
            "human",
            Some(project),
            json!({"turn_id":"old"}),
        ),
        events.typing(at + 3 * M, 10_000, project),
        events.event(
            at + 6 * M,
            "human.prompt.submit",
            "human",
            Some(project),
            json!({"turn_id":"new","typed_ms":15000}),
        ),
        events.event(
            at + 9 * M,
            "human.prompt.submit",
            "human",
            Some(project),
            json!({"turn_id":"missing"}),
        ),
    ];
    let upload = old
        .post("/api/v1/events/batch", &device, json!({"events":batch}))
        .await;
    assert_eq!(statuses(&upload), ["accepted"; 4]);
    old.drain().await;
    let path = format!(
        "/api/v1/projects/{project}/time?from={}&to={}",
        iso(at - M),
        iso(at + 20 * M)
    );
    let original = old.get(&path, &member).await.body;
    assert_eq!(original["total_seconds"], 65, "{original}");
    let new = serve(tandem_engine::Policy::strict_v4());
    assert_eq!(reconcile::queue_unpublished(&new.state).await.unwrap(), 1);
    new.drain().await;
    let upgraded = new.get(&path, &member).await.body;
    assert_eq!(upgraded["total_seconds"], 45, "{upgraded}");
    let preserved: i64 = sqlx::query_scalar(
        "SELECT sum(upper(span)-lower(span))::bigint FROM credit_spans JOIN current_ledgers
         USING(user_id,policy_id,revision) WHERE policy_id='strict-v4'
         AND kind='inferred' AND reason='PRIOR_ESTIMATE'",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(preserved, 20_000);
    let late = events.event(
        at + M,
        "human.prompt.submit",
        "human",
        Some(project),
        json!({"turn_id":"late"}),
    );
    let upload = new
        .post("/api/v1/events/batch", &device, json!({"events":[late]}))
        .await;
    assert_eq!(statuses(&upload), ["accepted"]);
    new.drain().await;
    assert_eq!(new.get(&path, &member).await.body["total_seconds"], 45);
    sqlx::query("UPDATE ledgers SET engine_version='1.4.0' WHERE policy_id='strict-v4'")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(reconcile::queue_unpublished(&new.state).await.unwrap(), 1);
    new.drain().await;
    let latest = serve(tandem_engine::Policy::strict_v5());
    assert_eq!(
        reconcile::queue_unpublished(&latest.state).await.unwrap(),
        1
    );
    latest.drain().await;
    let v5 = latest.get(&path, &member).await.body;
    assert_eq!(v5["policy_id"], "strict-v5");
    assert_eq!(v5["total_seconds"], 45);
    let number = |rev: &serde_json::Value| {
        rev.as_str()
            .unwrap()
            .strip_prefix("rev_")
            .unwrap()
            .parse::<i64>()
            .unwrap()
    };
    assert!(number(&v5["revision"]) > number(&upgraded["revision"]));
    assert_eq!(
        reconcile::queue_unpublished(&latest.state).await.unwrap(),
        0
    );
}
