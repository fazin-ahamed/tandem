// SPDX-License-Identifier: AGPL-3.0-only
mod common;
use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use tandem_engine::Policy;
use tandem_server::MIGRATOR;
use uuid::Uuid;

#[sqlx::test(migrator = "MIGRATOR")]
async fn cloud_keys_can_only_record_machine_time_on_one_project(db: PgPool) {
    let h = Harness::sweeping_with_policy(db.clone(), Policy::strict_v5());
    let member = h.sign_in("maker").await;
    let other = h.sign_in("someone").await;
    let (device, _) = h.pair(&member).await;
    let project = h.project(&device, "Cloud").await;
    let path = "/api/v1/devices/agent-keys";
    let runs = "/api/v1/agent-runs";
    let start = recent(10);
    for provider in [
        "amp-orb",
        "capy-cloud",
        "claude-cloud",
        "copilot-cloud",
        "cursor-cloud",
        "codex-cloud",
    ] {
        let request = json!({"project_id":project,"provider":provider});
        assert_eq!(h.post(path, &other, request.clone()).await.status, 404);
        assert_eq!(h.post(path, &device, request.clone()).await.status, 403);
        let created = h.post(path, &member, request).await;
        assert_eq!(created.status, 201, "{}", created.body);
        let key = bearer(created.body["api_key"].as_str().unwrap());
        let id = created.body["device_id"].as_str().unwrap();
        let mut turn = json!({"provider":provider, "run_id":Uuid::new_v4(),"started_ms":start,"ended_ms":start+M,
            "status":"completed","tools":[{"started_ms":start+10,"ended_ms":start+200,"tool":"read","result":"ok"}]});
        assert_eq!(h.get("/api/v1/me", &key).await.status, 401);
        assert_eq!(
            h.post("/api/v1/events/batch", &key, json!({"events":[]}))
                .await
                .status,
            401
        );
        assert_eq!(h.post(runs, &device, turn.clone()).await.status, 401);
        let mut wrong = turn.clone();
        wrong["provider"] = json!(if provider == "amp-orb" {
            "claude-cloud"
        } else {
            "amp-orb"
        });
        assert_eq!(h.post(runs, &key, wrong).await.status, 401);
        for field in ["actor", "project_id", "prompt"] {
            let mut bad = turn.clone();
            bad[field] = json!("untrusted");
            assert_eq!(h.post(runs, &key, bad).await.status, 422);
        }
        let mut bad = turn.clone();
        bad["tools"][0]["ended_ms"] = json!(start + 2 * M);
        assert_eq!(h.post(runs, &key, bad).await.status, 400);
        let mut stale = turn.clone();
        stale["started_ms"] = json!(start - 86_400_000);
        assert_eq!(h.post(runs, &key, stale).await.status, 400);
        for _ in 0..2 {
            let result = h.post(runs, &key, turn.clone()).await;
            assert_eq!(result.status, 202, "{}", result.body);
        }
        turn["status"] = json!("failed");
        assert_eq!(h.post(runs, &key, turn.clone()).await.status, 409);
        let events: Vec<Value> =
            sqlx::query_scalar("SELECT envelope FROM events WHERE device_id=$1")
                .bind(Uuid::parse_str(id).unwrap())
                .fetch_all(&db)
                .await
                .unwrap();
        assert_eq!(events.len(), 4);
        assert!(events.iter().all(|e| e["actor"] == "agent"
            && e["project_id"] == json!(project)
            && e["source_id"] == provider));
        assert!(
            h.delete(&format!("/api/v1/devices/{id}"), &member, Value::Null)
                .await
                .status
                .is_success()
        );
        assert_eq!(h.post(runs, &key, turn).await.status, 401);
    }
    h.drain().await;
    let range = format!("from={}&to={}", iso(start - M), iso(start + 2 * M));
    let analytics = h
        .get(
            &format!("/api/v1/projects/{project}/analytics?{range}"),
            &member,
        )
        .await
        .body;
    assert_eq!(analytics["agent_wall_seconds"], 60, "{analytics}");
    assert_eq!(analytics["harnesses"].as_array().unwrap().len(), 6);
    assert_eq!(analytics["proposal"]["total_seconds"], 0);
    assert_eq!(analytics["proposal"]["delegated_seconds"], 0);
    assert_eq!(
        h.get(&format!("/api/v1/projects/{project}/time?{range}"), &member)
            .await
            .body["total_seconds"],
        0
    );
}
