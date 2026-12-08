// SPDX-License-Identifier: AGPL-3.0-only
//! A resumed count through the real database: it must publish exactly what a full replay of the same events
//! publishes, and give way to a full replay whenever something reaches back.

mod common;

use axum::Router;
use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::time::Duration;
use tandem_server::{AppState, Config, MIGRATOR, app, reconcile};
use uuid::Uuid;

const HOUR: i64 = 3_600_000;

fn harness(db: PgPool, full_replay_every: Duration) -> Harness {
    let mut config = Config::new(ORIGIN, tandem_engine::Policy::strict()).unwrap();
    config.full_replay_every = full_replay_every;
    let state = AppState::new(db, config);
    let routes: Router = app(state.clone());
    Harness { state, app: routes }
}

async fn send(h: &Harness, device: &Auth, batch: Vec<Value>) {
    let sent = h
        .post("/api/v1/events/batch", device, json!({"events": batch}))
        .await;
    assert!(sent.status.is_success(), "{}", sent.body);
}

/// An editing stretch and a short agent run, with run ids of their own.
fn session(events: &mut Events, project: Uuid, at: i64, run: &str) -> Vec<Value> {
    let mut out = vec![
        events.typing(at, 20 * M, project),
        events.typing(at + 21 * M, 5 * M, project),
    ];
    for mut event in events.run(at + 27 * M, at + 40 * M, project, run, "claude", None) {
        event["run_id"] = json!(run);
        out.push(event);
    }
    out
}

/// (published revision, whether a resumed pass has run since the last full one)
async fn state_of(db: &PgPool) -> (i64, Option<bool>) {
    let revision =
        sqlx::query_scalar("SELECT revision FROM current_ledgers WHERE policy_id = 'strict-v1'")
            .fetch_one(db)
            .await
            .unwrap();
    let stale = sqlx::query_scalar("SELECT stale FROM reconcile_checkpoints")
        .fetch_optional(db)
        .await
        .unwrap();
    (revision, stale)
}

/// Replays everything and says whether that changed what is published.
async fn full_replay_agrees(db: &PgPool) -> bool {
    let before = state_of(db).await.0;
    let full = harness(db.clone(), Duration::ZERO);
    let user: Uuid = sqlx::query_scalar("SELECT user_id FROM current_ledgers LIMIT 1")
        .fetch_one(db)
        .await
        .unwrap();
    let mut tx = db.begin().await.unwrap();
    reconcile::recompute(&full.state, &mut tx, user)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    state_of(db).await.0 == before
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn resumed_counts_match_full_replay_and_late_events_force_one(db: PgPool) {
    let h = harness(db.clone(), Duration::from_secs(3600));
    let member = h.sign_in("ada").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "Orchard").await;
    let now = chrono::Utc::now().timestamp_millis();
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };

    // Two sessions with a long quiet stretch between them give somewhere to cut.
    let mut first = session(&mut events, project, now - 50 * HOUR, "run-1");
    first.extend(session(&mut events, project, now - 30 * HOUR, "run-2"));
    send(&h, &device, first).await;
    h.drain().await;
    let (revision, stale) = state_of(&db).await;
    assert_eq!(stale, Some(false), "the first pass leaves a checkpoint");

    // New work resumes from it.
    send(
        &h,
        &device,
        session(&mut events, project, now - 20 * HOUR, "run-3"),
    )
    .await;
    h.drain().await;
    let (after, stale) = state_of(&db).await;
    assert_eq!(stale, Some(true), "the second pass resumed");
    assert!(after > revision);
    let figure = h
        .get(
            &format!("/api/v1/time?from={}&to={}", iso(now - 72 * HOUR), iso(now)),
            &member,
        )
        .await;
    assert!(figure.status.is_success(), "{}", figure.body);
    assert!(
        full_replay_agrees(&db).await,
        "a full replay publishes the same revision"
    );

    // Something that happened before the cut arrives late: nothing may be resumed over it.
    send(
        &h,
        &device,
        session(&mut events, project, now - 40 * HOUR, "run-4"),
    )
    .await;
    h.drain().await;
    let (late, stale) = state_of(&db).await;
    assert_eq!(stale, Some(false), "replayed in full");
    assert!(late > after);
    assert!(full_replay_agrees(&db).await);

    // A run id that reaches from the first session to now leaves nowhere safe to cut at all.
    send(
        &h,
        &device,
        session(&mut events, project, now - 10 * HOUR, "run-1"),
    )
    .await;
    h.drain().await;
    assert_eq!(state_of(&db).await.1, None);
    assert!(full_replay_agrees(&db).await);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn experiments_wait_for_the_next_full_replay_and_then_catch_up(db: PgPool) {
    let h = harness(db.clone(), Duration::from_secs(3600));
    let member = h.sign_in("ada").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "Orchard").await;
    let now = chrono::Utc::now().timestamp_millis();
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    let mut first = session(&mut events, project, now - 50 * HOUR, "run-1");
    first.extend(session(&mut events, project, now - 30 * HOUR, "run-2"));
    send(&h, &device, first).await;
    h.drain().await;
    let experiment = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT input_cutoff_ms FROM current_ledgers WHERE policy_id <> 'strict-v1'",
        )
        .fetch_one(&db)
        .await
        .unwrap()
    };
    let computed = experiment().await;

    send(
        &h,
        &device,
        session(&mut events, project, now - 20 * HOUR, "run-3"),
    )
    .await;
    h.drain().await;
    assert_eq!(experiment().await, computed, "left for later");
    assert!(!reconcile::run_one(&h.state).await.unwrap(), "not due yet");

    sqlx::query("UPDATE reconcile_checkpoints SET full_at = now() - interval '2 hours'")
        .execute(&db)
        .await
        .unwrap();
    assert!(reconcile::run_one(&h.state).await.unwrap());
    assert!(experiment().await > computed);
    assert_eq!(state_of(&db).await.1, Some(false));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn several_workers_count_every_member_once(db: PgPool) {
    let h = harness(db.clone(), Duration::from_secs(3600));
    let now = chrono::Utc::now().timestamp_millis();
    for n in 0..8 {
        let member = h.sign_in(&format!("member{n}")).await;
        let (device, device_id) = h.pair(&member).await;
        let project = h.project(&device, "Orchard").await;
        let mut events = Events {
            device: device_id,
            sequence: 0,
        };
        send(
            &h,
            &device,
            vec![events.typing(now - HOUR, 10 * M, project)],
        )
        .await;
    }
    sqlx::query("UPDATE dirty_users SET due_at = now()")
        .execute(&db)
        .await
        .unwrap();
    let workers = tokio::spawn(reconcile::work_with(h.state.clone(), 4));
    for _ in 0..200 {
        let waiting: i64 = sqlx::query_scalar("SELECT count(*) FROM dirty_users")
            .fetch_one(&db)
            .await
            .unwrap();
        if waiting == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    workers.abort();
    let (members, revisions): (i64, i64) = sqlx::query_as(
        "SELECT count(DISTINCT user_id), count(*) FROM ledgers WHERE policy_id = 'strict-v1'",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!((members, revisions), (8, 8));
}
