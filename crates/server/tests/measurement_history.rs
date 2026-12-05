// SPDX-License-Identifier: AGPL-3.0-only

mod common;

use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::collections::BTreeSet;
use tandem_server::MIGRATOR;
use uuid::Uuid;

async fn pin(h: &Harness, member: &Auth, project: Uuid) -> Value {
    let result = h
        .post(
            "/api/v1/measurements",
            member,
            json!({
                "project_id": project, "from": iso(recent(60)), "to": iso(recent(-1)),
            }),
        )
        .await;
    assert_eq!(result.status, 201, "{}", result.body);
    result.body
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn measurement_history_is_owner_only_and_cursors_are_scoped(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("history-owner").await;
    let other = h.sign_in("history-other").await;
    let (device, _) = h.pair(&member).await;
    let project = h.project(&device, "history").await;
    let pinned = pin(&h, &member, project).await;
    let list = h.get("/api/v1/measurements", &member).await;
    assert_eq!(list.status, 200, "{}", list.body);
    assert_eq!(list.body["measurements"], json!([pinned.clone()]));
    assert!(list.body["next"].is_null());
    let empty = h.get("/api/v1/measurements", &other).await;
    assert_eq!(empty.body["measurements"], json!([]));
    let cursor = format!(
        "/api/v1/measurements?before={}",
        pinned["id"].as_str().unwrap()
    );
    assert_eq!(h.get(&cursor, &other).await.status, 404);
    assert_eq!(h.get("/api/v1/measurements", &device).await.status, 403);
    assert_eq!(
        h.get("/api/v1/measurements", &Auth::default()).await.status,
        401
    );
    let token = authorize(
        &h,
        &member,
        "time:read measurements:create",
        Some(vec![project]),
    )
    .await;
    assert_eq!(
        h.get("/api/v1/measurements", &bearer(&token)).await.status,
        403
    );
    for query in ["limit=0", "limit=101", "before=invalid", "unknown=true"] {
        assert!(
            h.get(&format!("/api/v1/measurements?{query}"), &member)
                .await
                .status
                .is_client_error()
        );
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn measurement_history_pages_equal_timestamps_without_expired_records(db: PgPool) {
    let h = Harness::new(db.clone());
    let member = h.sign_in("history-pages").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "history").await;
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    let activity = events.typing(recent(20), M, project);
    h.post(
        "/api/v1/events/batch",
        &device,
        json!({"events": [activity]}),
    )
    .await;
    h.drain().await;
    let pinned = pin(&h, &member, project).await;
    let id: Uuid = pinned["id"].as_str().unwrap().parse().unwrap();
    for number in 1..=52 {
        sqlx::query("INSERT INTO measurements (id, user_id, project_id, from_ms, to_ms, policy_id, revision, response, request_digest, expires_at)
            SELECT $1, user_id, project_id, from_ms, to_ms, policy_id, revision, response, request_digest, expires_at FROM measurements WHERE id = $2")
            .bind(Uuid::from_u128(number)).bind(id).execute(&db).await.unwrap();
    }
    sqlx::query("UPDATE measurements SET created_at = '2026-01-01T00:00:00Z'")
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("UPDATE measurements SET expires_at = now() - interval '1 second' WHERE id = $1")
        .bind(Uuid::from_u128(1))
        .execute(&db)
        .await
        .unwrap();
    let first = h.get("/api/v1/measurements", &member).await;
    assert_eq!(first.status, 200, "{}", first.body);
    assert_eq!(first.body["measurements"].as_array().unwrap().len(), 50);
    let second = h
        .get(
            &format!(
                "/api/v1/measurements?before={}",
                first.body["next"].as_str().unwrap()
            ),
            &member,
        )
        .await;
    assert_eq!(second.status, 200, "{}", second.body);
    assert_eq!(second.body["measurements"].as_array().unwrap().len(), 2);
    assert!(second.body["next"].is_null());
    let rows: Vec<_> = first.body["measurements"]
        .as_array()
        .unwrap()
        .iter()
        .chain(second.body["measurements"].as_array().unwrap())
        .collect();
    let ids: BTreeSet<_> = rows.iter().map(|row| row["id"].as_str().unwrap()).collect();
    assert_eq!(ids.len(), 52);
    assert!(!ids.contains(Uuid::from_u128(1).to_string().as_str()));
    for row in rows {
        assert_eq!(row["total_seconds"], 60);
        assert_eq!(row["input_digest"], pinned["input_digest"]);
        assert_eq!(row["estimator_version"], pinned["estimator_version"]);
    }
    assert_eq!(
        h.get(
            &format!("/api/v1/measurements?before={}", Uuid::from_u128(1)),
            &member
        )
        .await
        .status,
        404
    );
    let updated = events.typing(recent(10), M, project);
    h.post(
        "/api/v1/events/batch",
        &device,
        json!({"events": [updated]}),
    )
    .await;
    h.drain().await;
    let newest = h.get("/api/v1/measurements?limit=1", &member).await;
    assert_eq!(newest.body["measurements"][0]["total_seconds"], 60);
    assert_eq!(newest.body["measurements"][0]["superseded"], true);
    assert_eq!(
        newest.body["measurements"][0]["input_digest"],
        pinned["input_digest"]
    );
}
