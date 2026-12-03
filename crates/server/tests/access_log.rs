// SPDX-License-Identifier: AGPL-3.0-only
//! The access log (PRD P13): every program read is recorded with the app's name, and the member can page through it.

mod common;

use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use tandem_server::MIGRATOR;
use uuid::Uuid;

const ALL_SCOPES: &str =
    "profile:read projects:read time:read measurements:create analytics:read evidence:read";

/// A member with a computer, a project and some time, and an app that holds every scope.
async fn setup(h: &Harness) -> (Auth, Uuid, String) {
    let member = h.sign_in("ledger-keeper").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "Orchard work").await;
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    let batch = vec![
        events.typing(recent(180), 10 * M, project),
        events.typing(recent(60), 5 * M, project),
    ];
    let sent = h
        .post("/api/v1/events/batch", &device, json!({"events": batch}))
        .await;
    assert!(sent.status.is_success(), "{}", sent.body);
    h.drain().await;
    let token = authorize(h, &member, ALL_SCOPES, None).await;
    (member, project, token)
}

fn window() -> String {
    format!(
        "from={}&to={}",
        iso(recent(24 * 60)),
        iso(chrono::Utc::now().timestamp_millis())
    )
}

/// The newest entry in the member's log, which must be `action` for `project`, read by the app "Orchard".
async fn newest_read(h: &Harness, member: &Auth, action: &str, project: Option<Uuid>) -> Value {
    let log = h.get("/api/v1/access-log", member).await;
    assert_eq!(log.status, 200, "{}", log.body);
    let newest = log.body["reads"][0].clone();
    assert_eq!(newest["action"], action, "{}", log.body);
    assert_eq!(newest["app_name"], "Orchard", "{}", log.body);
    assert_eq!(
        newest["project_id"],
        project.map_or(Value::Null, |p| json!(p)),
        "{}",
        log.body
    );
    newest
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn profile_reads_are_logged(db: PgPool) {
    let h = Harness::new(db);
    let (member, _, token) = setup(&h).await;
    let reply = h.get("/api/v1/me", &bearer(&token)).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    newest_read(&h, &member, "profile.read", None).await;
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn project_list_reads_are_logged(db: PgPool) {
    let h = Harness::new(db);
    let (member, _, token) = setup(&h).await;
    assert_eq!(h.get("/api/v1/projects", &bearer(&token)).await.status, 200);
    newest_read(&h, &member, "projects.read", None).await;
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn project_reads_are_logged(db: PgPool) {
    let h = Harness::new(db);
    let (member, project, token) = setup(&h).await;
    let reply = h
        .get(&format!("/api/v1/projects/{project}"), &bearer(&token))
        .await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    newest_read(&h, &member, "project.read", Some(project)).await;
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn all_hours_reads_are_logged(db: PgPool) {
    let h = Harness::new(db);
    let (member, _, token) = setup(&h).await;
    assert_eq!(
        h.get(&format!("/api/v1/time?{}", window()), &bearer(&token))
            .await
            .status,
        200
    );
    newest_read(&h, &member, "time.read", None).await;
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn project_hours_reads_are_logged(db: PgPool) {
    let h = Harness::new(db);
    let (member, project, token) = setup(&h).await;
    let path = format!("/api/v1/projects/{project}/time?{}", window());
    assert_eq!(h.get(&path, &bearer(&token)).await.status, 200);
    newest_read(&h, &member, "time.read", Some(project)).await;
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn all_daily_reads_are_logged(db: PgPool) {
    let h = Harness::new(db);
    let (member, _, token) = setup(&h).await;
    let path = format!("/api/v1/days?{}", window());
    assert_eq!(h.get(&path, &bearer(&token)).await.status, 200);
    newest_read(&h, &member, "days.read", None).await;
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn project_daily_reads_are_logged(db: PgPool) {
    let h = Harness::new(db);
    let (member, project, token) = setup(&h).await;
    let path = format!("/api/v1/projects/{project}/days?{}", window());
    assert_eq!(h.get(&path, &bearer(&token)).await.status, 200);
    newest_read(&h, &member, "days.read", Some(project)).await;
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn evidence_reads_are_logged(db: PgPool) {
    let h = Harness::new(db);
    let (member, project, token) = setup(&h).await;
    let path = format!("/api/v1/projects/{project}/evidence?{}", window());
    assert_eq!(h.get(&path, &bearer(&token)).await.status, 200);
    newest_read(&h, &member, "evidence.read", Some(project)).await;
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn analytics_reads_are_logged(db: PgPool) {
    let h = Harness::new(db);
    let (member, project, token) = setup(&h).await;
    let path = format!("/api/v1/projects/{project}/analytics?{}", window());
    assert_eq!(h.get(&path, &bearer(&token)).await.status, 200);
    newest_read(&h, &member, "analytics.read", Some(project)).await;
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn pinning_a_figure_is_logged_including_when_it_is_handed_over_again(db: PgPool) {
    let h = Harness::new(db);
    let (member, project, token) = setup(&h).await;
    let body = json!({"project_id": project, "from": iso(recent(24 * 60)), "to": iso(chrono::Utc::now().timestamp_millis())});
    let key = [("idempotency-key", "pin-1")];
    let pinned = h
        .send_with(
            "POST",
            "/api/v1/measurements",
            &bearer(&token),
            body.to_string(),
            &key,
        )
        .await;
    assert_eq!(pinned.status, 201, "{}", pinned.body);
    newest_read(&h, &member, "measurement.create", Some(project)).await;
    let before = h.get("/api/v1/access-log", &member).await.body["reads"]
        .as_array()
        .unwrap()
        .len();
    // The same key with the same request gets the same figure back, which is a read too.
    let again = h
        .send_with(
            "POST",
            "/api/v1/measurements",
            &bearer(&token),
            body.to_string(),
            &key,
        )
        .await;
    assert_eq!(again.status, 201, "{}", again.body);
    let after = h.get("/api/v1/access-log", &member).await.body["reads"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(after, before + 1);
    newest_read(&h, &member, "measurement.create", Some(project)).await;
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn measurement_reads_are_logged(db: PgPool) {
    let h = Harness::new(db);
    let (member, project, token) = setup(&h).await;
    let body = json!({"project_id": project, "from": iso(recent(24 * 60)), "to": iso(chrono::Utc::now().timestamp_millis())});
    let pinned = h.post("/api/v1/measurements", &bearer(&token), body).await;
    assert_eq!(pinned.status, 201, "{}", pinned.body);
    let id = pinned.body["id"].as_str().unwrap();
    let reply = h
        .get(&format!("/api/v1/measurements/{id}"), &bearer(&token))
        .await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    newest_read(&h, &member, "measurement.read", Some(project)).await;
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn measurement_evidence_reads_are_logged(db: PgPool) {
    let h = Harness::new(db);
    let (member, project, token) = setup(&h).await;
    let body = json!({"project_id": project, "from": iso(recent(24 * 60)), "to": iso(chrono::Utc::now().timestamp_millis())});
    let pinned = h.post("/api/v1/measurements", &bearer(&token), body).await;
    assert_eq!(pinned.status, 201, "{}", pinned.body);
    let id = pinned.body["id"].as_str().unwrap();
    let reply = h
        .get(
            &format!("/api/v1/measurements/{id}/evidence"),
            &bearer(&token),
        )
        .await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    newest_read(&h, &member, "evidence.read", Some(project)).await;
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_members_own_reads_are_not_logged(db: PgPool) {
    let h = Harness::new(db);
    let (member, project, _) = setup(&h).await;
    assert_eq!(h.get("/api/v1/me", &member).await.status, 200);
    assert_eq!(
        h.get(
            &format!("/api/v1/projects/{project}/time?{}", window()),
            &member
        )
        .await
        .status,
        200
    );
    let log = h.get("/api/v1/access-log", &member).await;
    assert_eq!(log.body["reads"], json!([]), "{}", log.body);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_revoked_grant_keeps_the_app_name_in_the_log(db: PgPool) {
    let h = Harness::new(db);
    let (member, _, token) = setup(&h).await;
    assert_eq!(h.get("/api/v1/me", &bearer(&token)).await.status, 200);
    let grants = h.get("/api/v1/grants", &member).await;
    let grant = grants.body[0]["id"].as_str().unwrap();
    assert_eq!(
        h.remove(&format!("/api/v1/grants/{grant}"), &member)
            .await
            .status,
        204
    );
    assert_eq!(h.get("/api/v1/me", &bearer(&token)).await.status, 401);
    newest_read(&h, &member, "profile.read", None).await;
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_deleted_app_keeps_its_name_in_the_log(db: PgPool) {
    let h = Harness::new(db);
    let (member, _, token) = setup(&h).await;
    assert_eq!(h.get("/api/v1/me", &bearer(&token)).await.status, 200);
    let apps = h.get("/api/v1/apps", &member).await;
    let app_id = apps.body[0]["client_id"].as_str().unwrap();
    assert_eq!(
        h.remove(&format!("/api/v1/apps/{app_id}"), &member)
            .await
            .status,
        204
    );
    // The grant is gone with the app, so only the name written at read time remains.
    newest_read(&h, &member, "profile.read", None).await;
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn each_member_sees_only_their_own_reads(db: PgPool) {
    let h = Harness::new(db);
    let (_, _, token) = setup(&h).await;
    assert_eq!(h.get("/api/v1/me", &bearer(&token)).await.status, 200);
    let other = h.sign_in("someone-else").await;
    let log = h.get("/api/v1/access-log", &other).await;
    assert_eq!(log.body["reads"], json!([]), "{}", log.body);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn apps_and_devices_cannot_read_the_log(db: PgPool) {
    let h = Harness::new(db);
    let (member, _, token) = setup(&h).await;
    assert_eq!(
        h.get("/api/v1/access-log", &bearer(&token)).await.status,
        403
    );
    let (device, _) = h.pair(&member).await;
    assert_eq!(h.get("/api/v1/access-log", &device).await.status, 403);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_log_pages_newest_first_and_stays_within_its_limit(db: PgPool) {
    let h = Harness::new(db);
    let (member, _, token) = setup(&h).await;
    for _ in 0..3 {
        assert_eq!(h.get("/api/v1/me", &bearer(&token)).await.status, 200);
    }
    let first = h.get("/api/v1/access-log?limit=2", &member).await;
    assert_eq!(first.status, 200, "{}", first.body);
    let first_ids: Vec<i64> = first.body["reads"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_i64().unwrap())
        .collect();
    assert_eq!(first_ids.len(), 2);
    assert!(first_ids[0] > first_ids[1], "newest first");
    let next = first.body["next"].as_i64().expect("an older page");
    let second = h
        .get(
            &format!("/api/v1/access-log?limit=2&before={next}"),
            &member,
        )
        .await;
    assert_eq!(second.status, 200, "{}", second.body);
    let second_ids: Vec<i64> = second.body["reads"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_i64().unwrap())
        .collect();
    assert_eq!(second_ids.len(), 1, "the third read is on the last page");
    assert!(second_ids[0] < first_ids[1], "no repeats");
    assert!(second.body["next"].is_null(), "{}", second.body);
    for bad in ["limit=0", "limit=101"] {
        assert_eq!(
            h.get(&format!("/api/v1/access-log?{bad}"), &member)
                .await
                .status,
            400,
            "{bad}"
        );
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_log_holds_names_and_kinds_of_read_never_content(db: PgPool) {
    let h = Harness::new(db);
    let (member, project, token) = setup(&h).await;
    assert_eq!(
        h.get(
            &format!("/api/v1/projects/{project}/time?{}", window()),
            &bearer(&token)
        )
        .await
        .status,
        200
    );
    let log = h.get("/api/v1/access-log", &member).await;
    let allowed = [
        "id",
        "app_name",
        "action",
        "project_id",
        "project_name",
        "at",
    ];
    for read in log.body["reads"].as_array().unwrap() {
        let keys: Vec<&str> = read
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert!(keys.iter().all(|k| allowed.contains(k)), "{keys:?}");
    }
    assert_eq!(
        log.body["reads"].as_array().unwrap().len(),
        1,
        "{}",
        log.body
    );
}
