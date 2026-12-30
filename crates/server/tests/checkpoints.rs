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

    let pin = h
        .send_with(
            "POST",
            "/api/v1/measurements",
            &member,
            json!({"project_id": project, "from": iso(now - 72 * HOUR), "to": iso(now)})
                .to_string(),
            &[("idempotency-key", "before-resume")],
        )
        .await;
    assert_eq!(pin.status, 201, "{}", pin.body);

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
    let frozen = h
        .get(
            &format!("/api/v1/measurements/{}", pin.body["id"].as_str().unwrap()),
            &member,
        )
        .await;
    assert_eq!(frozen.status, 200);
    assert_eq!(frozen.body["superseded"], true);
    assert_eq!(frozen.body["revision"], pin.body["revision"]);
    assert!(pin.body["total_milliseconds"].as_i64().unwrap() > 0);
    assert_eq!(
        frozen.body["total_milliseconds"],
        pin.body["total_milliseconds"]
    );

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

/// Run against an isolated local database to compare the same prefix and suffix across builds.
#[sqlx::test(migrator = "MIGRATOR")]
#[ignore = "diagnostic with ten thousand historical events"]
async fn profile_checkpoint_history(db: PgPool) {
    let _ = tracing_subscriber::fmt()
        .with_env_filter("tandem_checkpoint_profile=debug")
        .with_ansi(false)
        .try_init();
    let h = harness(db.clone(), Duration::from_secs(3600));
    let member = h.sign_in("profile").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "Orchard").await;
    let now = chrono::Utc::now().timestamp_millis();
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    for batch in 0..100 {
        let older = (0..100)
            .map(|i| events.typing(now - 70 * HOUR + (100 * batch + i) * 1_500, 1_000, project))
            .collect();
        send(&h, &device, older).await;
    }
    send(
        &h,
        &device,
        session(&mut events, project, now - 30 * HOUR, "run"),
    )
    .await;
    h.drain().await;
    assert_eq!(state_of(&db).await.1, Some(false));
    for i in 0..10 {
        send(
            &h,
            &device,
            vec![events.typing(now - HOUR + i * 2_000, 1_000, project)],
        )
        .await;
        let start = std::time::Instant::now();
        h.drain().await;
        eprintln!("drain_us={}", start.elapsed().as_micros());
        assert_eq!(state_of(&db).await.1, Some(true));
    }
    assert!(full_replay_agrees(&db).await);
}

/// PostgreSQL keeps the memory a long history needed for as long as the connection lives, so it must not live on.
#[sqlx::test(migrator = "MIGRATOR")]
async fn a_long_history_gives_its_connection_up_and_a_short_one_keeps_it(db: PgPool) {
    let single = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with((*db.connect_options()).clone())
        .await
        .unwrap();
    let h = harness(single.clone(), Duration::from_secs(3600));
    let member = h.sign_in("ada").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "Orchard").await;
    let now = chrono::Utc::now().timestamp_millis();
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    let connection = || async {
        sqlx::query_scalar::<_, i32>("SELECT pg_backend_pid()")
            .fetch_one(&single)
            .await
            .unwrap()
    };
    send(
        &h,
        &device,
        session(&mut events, project, now - 30 * HOUR, "run"),
    )
    .await;
    let first = connection().await;
    h.drain().await;
    assert_eq!(connection().await, first);
    for batch in 0..52 {
        let older = (0..100)
            .map(|i| events.typing(now - 70 * HOUR + (100 * batch + i) * 1_500, 1_000, project))
            .collect();
        send(&h, &device, older).await;
    }
    assert_eq!(connection().await, first);
    h.drain().await;
    assert_ne!(connection().await, first);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn checkpoint_guard_survives_restart_and_refuses_uncertain_history(db: PgPool) {
    use tandem_events::Event;
    use tandem_server::checkpoints;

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
    let old = first[0].clone();
    send(&h, &device, first).await;
    h.drain().await;
    let (user, generation): (Uuid, i64) =
        sqlx::query_as("SELECT user_id,revision FROM evidence_revisions")
            .fetch_one(&db)
            .await
            .unwrap();
    let restarted = harness(db.clone(), Duration::from_secs(3600));
    let resume = || async {
        let mut tx = db.begin().await.unwrap();
        let result = checkpoints::resume(&restarted.state, &mut tx, user, now)
            .await
            .unwrap();
        tx.rollback().await.unwrap();
        result
    };
    let history = || async {
        let rows: Vec<Value> =
            sqlx::query_scalar("SELECT envelope FROM events ORDER BY occurred_at_ms")
                .fetch_all(&db)
                .await
                .unwrap();
        rows.iter()
            .map(|v| Event::parse(v).unwrap())
            .collect::<Vec<_>>()
    };
    // Redelivering an identical event leaves both the generation and credit intact.
    send(&restarted, &device, vec![old.clone()]).await;
    let prepared = checkpoints::prepare(&history().await, &h.state.config.policy, now).unwrap();
    assert!(resume().await.is_some());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT revision FROM evidence_revisions")
            .fetch_one(&db)
            .await
            .unwrap(),
        generation
    );

    // Conflicting variants on the recent side are excluded from ledger credit
    // but both belong to the input reference.
    let recent = events.typing(now - HOUR, 1000, project);
    let mut conflict = recent.clone();
    conflict["duration_ms"] = json!(2000);
    send(&restarted, &device, vec![recent, conflict]).await;
    let resumed = resume().await.unwrap();
    let all = history().await;
    assert_eq!(resumed.inputs, tandem_engine::input_digest(&all, now));
    assert_eq!(
        resumed.ledger,
        tandem_engine::compute(&all, &h.state.config.policy, now)
    );

    // A variant of a prefix ID cannot be resolved from suffix contents alone.
    let mut crossed = old.clone();
    crossed["occurred_at_ms"] = json!(now - 2 * HOUR);
    send(&restarted, &device, vec![crossed]).await;
    assert!(resume().await.is_none());
    sqlx::query("DELETE FROM events WHERE occurred_at_ms = $1")
        .bind(now - 2 * HOUR)
        .execute(&db)
        .await
        .unwrap();
    assert!(resume().await.is_some());
    // An in-place correction and deletion before the cut each force full replay.
    sqlx::query("UPDATE events SET received_at = now() WHERE occurred_at_ms = $1")
        .bind(now - 50 * HOUR)
        .execute(&db)
        .await
        .unwrap();
    assert!(resume().await.is_none());
    h.drain().await;
    assert!(resume().await.is_some());
    sqlx::query("DELETE FROM events WHERE occurred_at_ms = $1")
        .bind(now - 50 * HOUR)
        .execute(&db)
        .await
        .unwrap();
    assert!(resume().await.is_none());

    // An old worker cannot re-arm a checkpoint over concurrent changes.
    let mut tx = db.begin().await.unwrap();
    checkpoints::save(&mut tx, user, Some(generation), Some(prepared))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert!(resume().await.is_none());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_single_old_session_resumes_until_late_input_changes_the_prefix(db: PgPool) {
    let h = harness(db.clone(), Duration::from_secs(3600));
    let member = h.sign_in("ada").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "Orchard").await;
    let now = chrono::Utc::now().timestamp_millis();
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    send(
        &h,
        &device,
        session(&mut events, project, now - 30 * HOUR, "first"),
    )
    .await;
    h.drain().await;
    assert_eq!(state_of(&db).await.1, Some(false));

    for hour in [8, 4] {
        let suffix = vec![events.typing(now - hour * HOUR, 5 * M, project)];
        send(&h, &device, suffix).await;
        h.drain().await;
        assert_eq!(state_of(&db).await.1, Some(true));
        assert!(full_replay_agrees(&db).await);
    }
    let late = vec![events.typing(now - 29 * HOUR, 5 * M, project)];
    send(&h, &device, late).await;
    h.drain().await;
    assert_eq!(state_of(&db).await.1, Some(false));
    assert!(full_replay_agrees(&db).await);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn future_variant_forces_full_replay_and_disqualifies_its_past_twin(db: PgPool) {
    let h = harness(db.clone(), Duration::from_secs(3600));
    let member = h.sign_in("future-suffix").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "Clock").await;
    let now = chrono::Utc::now().timestamp_millis();
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    let mut first = session(&mut events, project, now - 50 * HOUR, "first");
    first.extend(session(&mut events, project, now - 30 * HOUR, "second"));
    send(&h, &device, first).await;
    h.drain().await;
    let user: Uuid = sqlx::query_scalar("SELECT user_id FROM evidence_revisions")
        .fetch_one(&db)
        .await
        .unwrap();
    let resume = || async {
        let mut tx = db.begin().await.unwrap();
        tandem_server::checkpoints::resume(&h.state, &mut tx, user, now)
            .await
            .unwrap()
    };
    assert!(resume().await.is_some());
    let past = events.typing(now - HOUR, 1000, project);
    let mut ahead = past.clone();
    ahead["occurred_at_ms"] = json!(now + 60_000);
    send(&h, &device, vec![past, ahead]).await;
    assert!(resume().await.is_none());
    h.drain().await;
    let late: i64=sqlx::query_scalar(
        "SELECT count(*) FROM credit_spans c JOIN current_ledgers l USING(user_id,policy_id,revision)
         WHERE lower(span)>=$1"
    ).bind(now-2*HOUR).fetch_one(&db).await.unwrap();
    assert_eq!(late, 0);
}
