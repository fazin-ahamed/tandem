// SPDX-License-Identifier: AGPL-3.0-only
//! The production upload route, through a disposable SQLx test database.
mod common;
use common::{Events, Harness, M, recent};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

static MIGRATOR: &sqlx::migrate::Migrator = &tandem_server::MIGRATOR;
const BATCH: &str = "/api/v1/events/batch";

async fn counters(db: &PgPool, user: Uuid) -> (i64, i64, i64) {
    sqlx::query_as(
        "SELECT coalesce((SELECT seq FROM dirty_users WHERE user_id=$1),0),
                coalesce((SELECT revision FROM evidence_revisions WHERE user_id=$1),0),
                (SELECT count(*) FROM events WHERE user_id=$1)",
    )
    .bind(user)
    .fetch_one(db)
    .await
    .unwrap()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn upload_and_recount_wake_stay_atomic_and_idempotent(db: PgPool) {
    let h = Harness::new(db.clone());
    let member = h.sign_in("queue-fixture").await;
    let (device, d) = h.pair(&member).await;
    let p = h.project(&device, "queue-test").await;
    let u: Uuid = sqlx::query_scalar("SELECT user_id FROM devices WHERE id=$1")
        .bind(d)
        .fetch_one(&db)
        .await
        .unwrap();
    let mut events = Events {
        device: d,
        sequence: 0,
    };
    // Unsupported measurements must not enter the journal or schedule a recount.
    let mut span = events.typing(recent(12), 1000, p);
    span["payload"]["typed_ms"] = json!(20_001);
    let prompt = events.event(
        recent(11),
        "human.prompt.submit",
        "human",
        Some(p),
        json!({"turn_id": "t", "present_ms": 900_001}),
    );
    let invalid = h
        .post(BATCH, &device, json!({"events": [span, prompt]}))
        .await;
    assert_eq!(common::statuses(&invalid), ["rejected", "rejected"]);
    assert_eq!(counters(&db, u).await, (0, 0, 0));

    // Authentication must not commit a device stamp before the batch transaction.
    sqlx::query("UPDATE devices SET last_seen_at = NULL WHERE id=$1")
        .bind(d)
        .execute(&db)
        .await
        .unwrap();
    let first = events.typing(recent(10), M, p);
    let second = events.typing(recent(8), M, p);
    let payload = json!({"events":[first,second]});
    // A queue failure must roll back event rows and the evidence-revision trigger.
    sqlx::query(
        "ALTER TABLE dirty_users ADD CONSTRAINT reject_recount_fixture CHECK (false) NOT VALID",
    )
    .execute(&db)
    .await
    .unwrap();
    assert_eq!(h.post(BATCH, &device, payload.clone()).await.status, 503);
    assert_eq!(counters(&db, u).await, (0, 0, 0));
    let seen = "SELECT last_seen_at IS NOT NULL FROM devices WHERE id=$1";
    assert!(
        !sqlx::query_scalar::<_, bool>(seen)
            .bind(d)
            .fetch_one(&db)
            .await
            .unwrap()
    );
    sqlx::query("ALTER TABLE dirty_users DROP CONSTRAINT reject_recount_fixture")
        .execute(&db)
        .await
        .unwrap();
    let sent = h.post(BATCH, &device, payload.clone()).await;
    assert_eq!(sent.status, 202, "{}", sent.body);
    assert!(
        sqlx::query_scalar::<_, bool>(seen)
            .bind(d)
            .fetch_one(&db)
            .await
            .unwrap()
    );
    assert!(
        sent.body["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["status"] == "accepted")
    );
    assert_eq!(counters(&db, u).await, (1, 1, 2));
    let due: chrono::DateTime<chrono::Utc> =
        sqlx::query_scalar("SELECT due_at FROM dirty_users WHERE user_id=$1")
            .bind(u)
            .fetch_one(&db)
            .await
            .unwrap();
    let retry = h.post(BATCH, &device, payload).await;
    assert!(
        retry.body["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["status"] == "duplicate")
    );
    assert_eq!(counters(&db, u).await, (1, 1, 2));
    let mut worker = db.begin().await.unwrap();
    assert_eq!(
        tandem_server::reconcile::claim(&mut worker, u)
            .await
            .unwrap(),
        Some(1)
    );
    let mut variant: Value = first;
    variant["duration_ms"] = json!(M / 2);
    let conflict = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        h.post(BATCH, &device, json!({"events":[variant]})),
    )
    .await
    .expect("holding the recount claim must not block ingestion");
    assert_eq!(conflict.body["results"][0]["status"], "conflict");
    assert_eq!(counters(&db, u).await, (2, 2, 3));
    let still_due: chrono::DateTime<chrono::Utc> =
        sqlx::query_scalar("SELECT due_at FROM dirty_users WHERE user_id=$1")
            .bind(u)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(
        due, still_due,
        "a later upload must not reset the first deadline"
    );
    variant["duration_ms"] = json!(M / 3);
    let capped = h.post(BATCH, &device, json!({"events":[variant]})).await;
    assert_eq!(capped.body["results"][0]["status"], "rejected");
    assert_eq!(counters(&db, u).await, (2, 2, 3));
    // A worker holding the initial sequence must not delete the next arrival.
    let cleared = sqlx::query("DELETE FROM dirty_users WHERE user_id=$1 AND seq=1")
        .bind(u)
        .execute(&mut *worker)
        .await
        .unwrap()
        .rows_affected();
    assert_eq!(cleared, 0);
    worker.commit().await.unwrap();
}
