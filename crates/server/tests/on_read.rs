// SPDX-License-Identifier: AGPL-3.0-only
//! A server without its own worker (Cloud Run between requests): hours are recalculated when they're read.

mod common;

use common::{Harness, M, ORIGIN};
use serde_json::json;
use sqlx::PgPool;
use tandem_engine::Policy;
use tandem_server::{AppState, Config, app};

static MIGRATOR: &sqlx::migrate::Migrator = &tandem_server::MIGRATOR;

fn without_worker(db: PgPool, recompute_on_read: bool) -> Harness {
    let mut config = Config::new(ORIGIN, Policy::strict()).unwrap();
    config.recompute_on_read = recompute_on_read;
    let state = AppState::new(db, config);
    Harness {
        app: app(state.clone()),
        state,
    }
}

/// Reads the hours once, so a ledger exists, uploads a minute of typing, and reads again without any worker.
/// Returns the seconds shown and whether the upload itself told open dashboards to read again.
async fn upload_then_read(h: &Harness, db: &PgPool) -> (i64, bool) {
    let member = h.sign_in("sleepy-server").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "app").await;
    let path = format!(
        "/api/v1/time?from={}&to={}",
        common::iso(common::recent(120)),
        common::iso(common::recent(-5))
    );
    let before = h.get(&path, &member).await;
    assert_eq!(before.status, 200, "{}", before.body);

    let mut listener = sqlx::postgres::PgListener::connect_with(db).await.unwrap();
    listener.listen("tandem_revision").await.unwrap();
    let mut events = common::Events {
        device: device_id,
        sequence: 0,
    };
    let batch = json!({"events": [events.typing(common::recent(10), M, project)]});
    let sent = h.post("/api/v1/events/batch", &device, batch).await;
    assert_eq!(sent.status, 202, "{}", sent.body);
    let told = tokio::time::timeout(std::time::Duration::from_millis(700), listener.recv())
        .await
        .is_ok();

    let after = h.get(&path, &member).await;
    assert_eq!(after.status, 200, "{}", after.body);
    (after.body["total_seconds"].as_i64().unwrap_or(0), told)
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn without_a_worker_a_read_shows_what_was_just_uploaded(db: PgPool) {
    let h = without_worker(db.clone(), true);
    assert_eq!(upload_then_read(&h, &db).await, (60, true));
    let waiting: i64 = sqlx::query_scalar("SELECT count(*) FROM dirty_users")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(waiting, 0, "the read cleared the queue");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn with_a_worker_a_read_leaves_the_work_to_it(db: PgPool) {
    let h = without_worker(db.clone(), false);
    assert_eq!(upload_then_read(&h, &db).await, (0, false));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn wakatime_upload_wakes_open_dashboards_without_a_worker(db: PgPool) {
    let h = without_worker(db.clone(), true);
    let member = h.sign_in("editor-user").await;
    let key = h
        .post(
            "/api/v1/devices/wakatime-keys",
            &member,
            json!({"label": "Editor"}),
        )
        .await;
    assert_eq!(key.status, 201, "{}", key.body);
    let editor = common::bearer(key.body["api_key"].as_str().unwrap());
    let mut listener = sqlx::postgres::PgListener::connect_with(&db).await.unwrap();
    listener.listen("tandem_revision").await.unwrap();

    let reply = h
        .post(
            "/api/compat/wakatime/v1/users/current/heartbeats",
            &editor,
            json!({"project": "app", "time": common::recent(5) / 1000}),
        )
        .await;
    assert_eq!(reply.status, 201, "{}", reply.body);
    let event = tokio::time::timeout(std::time::Duration::from_secs(2), listener.recv())
        .await
        .expect("upload should notify the dashboard")
        .unwrap();
    let me = h.get("/api/v1/me", &member).await;
    assert_eq!(event.payload(), me.body["id"].as_str().unwrap());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_upload_never_waits_for_a_recompute(db: PgPool) {
    let h = without_worker(db.clone(), false);
    let member = h.sign_in("busy-member").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "app").await;
    let mut events = common::Events {
        device: device_id,
        sequence: 0,
    };
    let mut send = async |minutes_ago| {
        let batch = json!({"events": [events.typing(common::recent(minutes_ago), M, project)]});
        let sent = h.post("/api/v1/events/batch", &device, batch);
        tokio::time::timeout(std::time::Duration::from_secs(5), sent)
            .await
            .expect("the upload waited")
            .status
    };
    assert_eq!(send(30).await, 202);

    // A worker holds this member for as long as its transaction lives.
    let user: uuid::Uuid = sqlx::query_scalar("SELECT user_id FROM dirty_users")
        .fetch_one(&db)
        .await
        .unwrap();
    let mut working = db.begin().await.unwrap();
    let seq = tandem_server::reconcile::claim(&mut working, user)
        .await
        .unwrap();
    assert_eq!(seq, Some(1));

    assert_eq!(send(20).await, 202);
    let mut second = db.begin().await.unwrap();
    let taken = tandem_server::reconcile::claim(&mut second, user)
        .await
        .unwrap();
    assert_eq!(taken, None, "one worker per member");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_evidence_revision_moves_when_events_are_added_or_removed(db: PgPool) {
    let h = without_worker(db.clone(), false);
    let member = h.sign_in("counted").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "app").await;
    let revision = || async {
        sqlx::query_scalar::<_, i64>("SELECT COALESCE(max(revision), 0) FROM evidence_revisions")
            .fetch_one(&db)
            .await
            .unwrap()
    };
    let mut events = common::Events {
        device: device_id,
        sequence: 0,
    };
    let batch = json!({"events": [
        events.typing(common::recent(10), M, project),
        events.typing(common::recent(8), M, project),
    ]});
    h.post("/api/v1/events/batch", &device, batch.clone()).await;
    assert_eq!(revision().await, 1, "one batch moves it once");
    h.post("/api/v1/events/batch", &device, batch).await;
    assert_eq!(revision().await, 1, "a repeat adds nothing");
    sqlx::query("DELETE FROM events")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(revision().await, 2);
    // Deleting the member takes the counter with it and does not trip over the cascade.
    sqlx::query("DELETE FROM users").execute(&db).await.unwrap();
    assert_eq!(revision().await, 0);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_long_recount_wait_ends_when_the_figures_are_read(db: PgPool) {
    let mut config = Config::new(ORIGIN, Policy::strict()).unwrap();
    config.recount_after = std::time::Duration::from_secs(600);
    let state = AppState::new(db.clone(), config);
    let h = Harness {
        app: app(state.clone()),
        state,
    };
    let waiting = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM dirty_users WHERE due_at > now()")
            .fetch_one(&db)
            .await
            .unwrap()
    };
    let member = h.sign_in("patient").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "app").await;
    let mut events = common::Events {
        device: device_id,
        sequence: 0,
    };
    let batch = json!({"events": [events.typing(common::recent(10), M, project)]});
    h.post("/api/v1/events/batch", &device, batch).await;
    assert_eq!(waiting().await, 1, "nobody has asked yet");
    let path = format!(
        "/api/v1/time?from={}&to={}",
        common::iso(common::recent(120)),
        common::iso(common::recent(-5))
    );
    assert_eq!(h.get(&path, &member).await.status, 200);
    assert_eq!(waiting().await, 0, "the read made it due");
}
