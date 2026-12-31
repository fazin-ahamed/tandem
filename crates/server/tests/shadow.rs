// SPDX-License-Identifier: AGPL-3.0-only
//! The shadow weighted ledger (PRD v4 7.1 to 7.3, 13.2, 13.3; acceptance M22, M34, M36, M42, M45, M47).
//!
//! These tests read the tables a reconcile pass writes, not a mock of them: the ledger is only real if the
//! exclusion constraints, the lane sums and the revision sequence behave.

mod common;

use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::collections::BTreeMap;
use std::sync::Mutex;
use tandem_engine::{Ledger, Policy, Span, WeightedLedger, compute};
use tandem_events::Event;
use tandem_inference::segment::{FeatureValue, MissingReason};
use tandem_inference::{
    BaselineModel, Feature, InferenceError, InferenceModel, MassBreakdown, ReleaseId, SegmentInput,
    StateClass,
};
use tandem_server::{MIGRATOR, reconcile, shadow};
use uuid::Uuid;

const HOUR: i64 = 3_600_000;

/// One member's shadow revision pointer, as the table stores it.
struct Current {
    revision: i64,
}

async fn shadow_current(db: &PgPool, user: Uuid) -> Option<Current> {
    sqlx::query("SELECT revision FROM shadow_ledger_current WHERE user_id = $1 AND policy_id = $2")
        .bind(user)
        .bind(shadow::POLICY_ID)
        .fetch_optional(db)
        .await
        .unwrap()
        .map(|row| Current {
            revision: row.get("revision"),
        })
}

async fn releases(db: &PgPool, user: Uuid) -> Vec<Value> {
    let rows = sqlx::query(
        "SELECT revision, release_digest, engine_digest, feature_digest, model_digest, calibration_digest,
                policy_digest, input_digest, cutoff_ms, frozen_before_ms, total_ms, human_ms, delegated_ms,
                owned_ms, status, fallback_used, fallback_reason, encode(content_digest, 'hex') AS content
         FROM shadow_ledger_releases WHERE user_id = $1 AND policy_id = $2 ORDER BY revision",
    )
    .bind(user)
    .bind(shadow::POLICY_ID)
    .fetch_all(db)
    .await
    .unwrap();
    rows.iter()
        .map(|row| {
            json!({
                "revision": row.get::<i64, _>("revision"),
                "release_digest": row.get::<String, _>("release_digest"),
                "engine_digest": row.get::<String, _>("engine_digest"),
                "feature_digest": row.get::<String, _>("feature_digest"),
                "model_digest": row.get::<String, _>("model_digest"),
                "calibration_digest": row.get::<String, _>("calibration_digest"),
                "policy_digest": row.get::<String, _>("policy_digest"),
                "input_digest": row.get::<String, _>("input_digest"),
                "cutoff_ms": row.get::<i64, _>("cutoff_ms"),
                "frozen_before_ms": row.get::<i64, _>("frozen_before_ms"),
                "total_ms": row.get::<i64, _>("total_ms"),
                "human_ms": row.get::<i64, _>("human_ms"),
                "delegated_ms": row.get::<i64, _>("delegated_ms"),
                "owned_ms": row.get::<i64, _>("owned_ms"),
                "status": row.get::<String, _>("status"),
                "fallback_used": row.get::<bool, _>("fallback_used"),
                "fallback_reason": row.get::<Option<String>, _>("fallback_reason"),
                "content": row.get::<String, _>("content"),
            })
        })
        .collect()
}

use sqlx::Row;

/// One revision's spans, as one string each, in stored order. Two revisions agree when these agree.
async fn spans(db: &PgPool, user: Uuid, revision: i64) -> Vec<String> {
    sqlx::query_as::<_, (Uuid, i64, i64, i32, i32, i32, String, Option<String>)>(
        "SELECT project_id, start_ms, end_ms, weight_ppm, human_ppm, delegated_ppm, reason, release_digest
         FROM weighted_credit_spans WHERE user_id = $1 AND policy_id = $2 AND revision = $3
         ORDER BY start_ms, end_ms, project_id",
    )
    .bind(user)
    .bind(shadow::POLICY_ID)
    .bind(revision)
    .fetch_all(db)
    .await
    .unwrap()
    .into_iter()
    .map(|(p, a, b, w, h, d, r, rel)| format!("{p}|{a}|{b}|{w}|{h}|{d}|{r}|{rel:?}"))
    .collect()
}

async fn daily(db: &PgPool, user: Uuid, revision: i64) -> Vec<(i64, Uuid, i64, i64, i64, i64)> {
    sqlx::query_as::<_, (i64, Uuid, i64, i64, i64, i64)>(
        "SELECT day, project_id, total_ms, human_ms, delegated_ms, owned_ms FROM daily_weighted_totals
         WHERE user_id = $1 AND policy_id = $2 AND revision = $3 ORDER BY day, project_id",
    )
    .bind(user)
    .bind(shadow::POLICY_ID)
    .bind(revision)
    .fetch_all(db)
    .await
    .unwrap()
}

async fn counts(db: &PgPool, user: Uuid) -> (i64, i64) {
    let graphs: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM objective_graphs WHERE user_id = $1 AND policy_id = $2",
    )
    .bind(user)
    .bind(shadow::POLICY_ID)
    .fetch_one(db)
    .await
    .unwrap();
    let edges: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM objective_edges WHERE user_id = $1 AND policy_id = $2",
    )
    .bind(user)
    .bind(shadow::POLICY_ID)
    .fetch_one(db)
    .await
    .unwrap();
    (graphs, edges)
}

async fn send(h: &Harness, device: &Auth, events: Vec<Value>) {
    let reply = h
        .post("/api/v1/events/batch", device, json!({"events": events}))
        .await;
    assert_eq!(reply.status, 202, "{}", reply.body);
}

/// A member with one device, and the event builder for it.
async fn member(h: &Harness, handle: &str) -> (Auth, Uuid, Auth, Events) {
    let auth = h.sign_in(handle).await;
    let user = member_id(&h.state.db, handle).await;
    let (device, device_id) = h.pair(&auth).await;
    (
        auth,
        user,
        device,
        Events {
            device: device_id,
            sequence: 0,
        },
    )
}

async fn member_id(db: &PgPool, handle: &str) -> Uuid {
    sqlx::query_scalar("SELECT id FROM users WHERE handle = $1")
        .bind(handle)
        .fetch_one(db)
        .await
        .unwrap()
}

/// The strict ledger's current revision, to prove a shadow pass never moves it.
async fn strict_revision(db: &PgPool, user: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT revision FROM current_ledgers WHERE user_id = $1 AND policy_id = 'strict-v1'",
    )
    .bind(user)
    .fetch_one(db)
    .await
    .unwrap()
}

/// A window covering every day these tests write.
fn wide() -> String {
    let now = chrono::Utc::now().timestamp_millis();
    format!("from={}&to={}", iso(now - 20 * DAY), iso(now + HOUR))
}

/// Twenty minutes of measured editing at 22:00 on the UTC day `days` before today.
fn day_activity(events: &mut Events, today: i64, days: i64, project: Uuid) -> Value {
    events.typing(today - days * DAY + 22 * HOUR, 20 * M, project)
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn graph_links_are_not_stored_unless_asked_for(db: PgPool) {
    let h = Harness::new(db.clone());
    let (_, user, device, mut events) = member(&h, "ada").await;
    let project = h.project(&device, "Orchard").await;
    let today = chrono::Utc::now().timestamp_millis();
    send(
        &h,
        &device,
        vec![day_activity(&mut events, today, 1, project)],
    )
    .await;
    h.drain().await;

    assert_eq!(counts(&db, user).await, (1, 0), "the graph row, no links");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_reconcile_pass_records_a_shadow_revision(db: PgPool) {
    let h = Harness::keeping_edges(db.clone());
    let (member_auth, user, device, mut events) = member(&h, "ada").await;
    let project = h.project(&device, "Orchard").await;
    let today = chrono::Utc::now().timestamp_millis();
    send(
        &h,
        &device,
        vec![
            day_activity(&mut events, today, 2, project),
            day_activity(&mut events, today, 1, project),
        ],
    )
    .await;
    h.drain().await;

    let current = shadow_current(&db, user).await.expect("a shadow pointer");
    let rows = releases(&db, user).await;
    assert_eq!(rows.len(), 1, "one pass writes one revision");
    let row = &rows[0];
    assert_eq!(row["revision"].as_i64().unwrap(), current.revision);

    // The pass ran through the allocator, so credit exists and the lanes tie out exactly (7.3).
    assert!(
        row["total_ms"].as_i64().unwrap() > 0,
        "twenty minutes of editing must be credited: {row}"
    );
    assert_eq!(
        row["human_ms"].as_i64().unwrap() + row["delegated_ms"].as_i64().unwrap(),
        row["total_ms"].as_i64().unwrap(),
        "the two lanes are the whole figure, never a third of it"
    );
    assert!(row["total_ms"].as_i64().unwrap() <= row["owned_ms"].as_i64().unwrap());

    // Five release parts, and the sixth column is their digest (11.2).
    for part in [
        "engine_digest",
        "feature_digest",
        "model_digest",
        "calibration_digest",
        "policy_digest",
        "release_digest",
    ] {
        assert_eq!(row[part].as_str().unwrap().len(), 64, "{part}");
        assert!(
            row[part]
                .as_str()
                .unwrap()
                .chars()
                .all(|c| c.is_ascii_hexdigit())
        );
    }
    assert_eq!(row["release_digest"], shadow::BASELINE_RELEASE);

    // M42, honestly stated: no learned release exists, so this pass is a fallback and says so.
    assert_eq!(row["fallback_used"], json!(true));
    assert_eq!(row["fallback_reason"], json!("no_release"));
    assert_ne!(
        row["status"],
        json!("supported"),
        "a figure the fallback decided must not claim a model supported it"
    );

    // The stored spans add up to the row's totals, through the same prefix integral a range read uses.
    let stored = shadow::ledger_from_rows(
        user,
        row["cutoff_ms"].as_i64().unwrap(),
        shadow_spans(&db, user, current.revision).await,
    )
    .unwrap();
    let window = Span::new(0, i64::MAX / 2);
    let totals = stored.totals(None, window);
    assert_eq!(totals.credit_ms, row["total_ms"].as_i64().unwrap());
    assert_eq!(totals.human_ms, row["human_ms"].as_i64().unwrap());
    assert_eq!(totals.delegated_ms, row["delegated_ms"].as_i64().unwrap());

    // Every span names the release that decided it, so no two releases share one ledger (6.5).
    let rows = spans(&db, user, current.revision).await;
    assert!(!rows.is_empty());
    assert!(
        rows.iter().all(|s| s.contains(shadow::BASELINE_RELEASE)),
        "one release per ledger: {rows:?}"
    );

    // Day rows are a clip of the same integral, and they add back to the revision exactly.
    let days = daily(&db, user, current.revision).await;
    assert_eq!(days.len(), 2, "two days of activity, two day rows");
    let (mut total, mut human, mut delegated, mut owned) = (0, 0, 0, 0);
    for &(_, _, t, hm, dm, om) in &days {
        assert_eq!(hm + dm, t, "a day's lanes must tie out too");
        total += t;
        human += hm;
        delegated += dm;
        owned += om;
    }
    assert_eq!(total, row["total_ms"].as_i64().unwrap());
    assert_eq!(human, row["human_ms"].as_i64().unwrap());
    assert_eq!(delegated, row["delegated_ms"].as_i64().unwrap());
    assert_eq!(owned, row["owned_ms"].as_i64().unwrap());

    // The graph the pass clustered is kept beside it, bounded and closed-vocabulary (13.2).
    let (graphs, _) = counts(&db, user).await;
    assert_eq!(graphs, 1);
    let edge_rows: Vec<(String, i32, i32, i32)> = sqlx::query_as(
        "SELECT basis, score_pm, proximity_pm, confidence_pm FROM objective_edges
         WHERE user_id = $1 AND policy_id = $2",
    )
    .bind(user)
    .bind(shadow::POLICY_ID)
    .fetch_all(&db)
    .await
    .unwrap();
    let vocabulary = [
        "native_run_id",
        "native_operation_id",
        "same_provider_object",
        "explicit_project_mapping",
        "shared_resource",
        "matching_check_target",
        "recent_objective",
        "same_project",
    ];
    for (basis, score, proximity, confidence) in &edge_rows {
        assert!(vocabulary.contains(&basis.as_str()), "basis {basis}");
        for value in [score, proximity, confidence] {
            assert!((0..=1000).contains(value), "per-mille bound: {value}");
        }
    }

    // The published ledger is untouched by any of it.
    assert_eq!(strict_revision(&db, user).await, 1);
    let time = h
        .get(&format!("/api/v1/time?{}", wide()), &member_auth)
        .await;
    assert_eq!(time.status, 200, "{}", time.body);
    assert_eq!(time.body["policy_id"], "strict-v1");
    assert_eq!(
        time.body["metric_definition"], "human_productive_time_estimate",
        "the published name is not the experimental one"
    );
    assert_eq!(
        time.body.as_object().unwrap().get("shadow"),
        None,
        "no published response grows a shadow field"
    );
}

/// Reads the stored rows back into the shape `shadow` hands the database.
async fn shadow_spans(db: &PgPool, user: Uuid, revision: i64) -> Vec<shadow::StoredSpan> {
    sqlx::query_as::<_, shadow::StoredSpan>(
        "SELECT project_id AS project, start_ms, end_ms, weight_ppm, human_ppm, delegated_ppm, reason,
                release_digest FROM weighted_credit_spans
         WHERE user_id = $1 AND policy_id = $2 AND revision = $3",
    )
    .bind(user)
    .bind(shadow::POLICY_ID)
    .bind(revision)
    .fetch_all(db)
    .await
    .unwrap()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn replaying_the_same_input_mints_no_new_revision(db: PgPool) {
    let h = Harness::new(db.clone());
    let (_, user, device, mut events) = member(&h, "ada").await;
    let project = h.project(&device, "Orchard").await;
    let today = chrono::Utc::now().timestamp_millis();
    send(
        &h,
        &device,
        vec![day_activity(&mut events, today, 1, project)],
    )
    .await;
    h.drain().await;
    let first = releases(&db, user).await;
    let strict_before = strict_revision(&db, user).await;

    // A second pass over unchanged input: the content digest matches, so the revision stays put and only the
    // read freshness moves (M34).
    sqlx::query("UPDATE dirty_users SET due_at = now()")
        .execute(&db)
        .await
        .unwrap();
    while reconcile::run_one(&h.state).await.unwrap() {}
    let second = releases(&db, user).await;
    assert_eq!(second.len(), 1, "a replay must not mint a revision");
    assert_eq!(second[0]["content"], first[0]["content"]);
    assert_eq!(second[0]["revision"], first[0]["revision"]);
    assert_eq!(strict_revision(&db, user).await, strict_before);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_late_upload_makes_a_new_revision_and_mints_nothing(db: PgPool) {
    let h = Harness::new(db.clone());
    let (_, user, device, mut events) = member(&h, "ada").await;
    let project = h.project(&device, "Orchard").await;
    let today = chrono::Utc::now().timestamp_millis();
    let old = today - 10 * DAY + 22 * HOUR;

    // The recorder was offline on day ten. Nothing may stand in for the hours it never saw (M36).
    send(
        &h,
        &device,
        vec![day_activity(&mut events, today, 1, project)],
    )
    .await;
    h.drain().await;
    let before = releases(&db, user).await;
    let revision = before[0]["revision"].as_i64().unwrap();
    let early = day_of(old);
    assert!(
        daily(&db, user, revision)
            .await
            .into_iter()
            .all(|(day, _, _, _, _, _)| day != early),
        "a day nobody reported must hold no shadow credit"
    );
    let spans_before = spans(&db, user, revision).await;
    assert!(
        spans_before.iter().all(|s| {
            let start: i64 = s.split('|').nth(1).unwrap().parse().unwrap();
            start >= early
        }),
        "credit appeared before the events that justify it: {spans_before:?}"
    );

    // The backlog arrives a week late. It becomes a new revision, not an edit of the old one.
    send(&h, &device, vec![events.typing(old, 20 * M, project)]).await;
    sqlx::query("UPDATE dirty_users SET due_at = now()")
        .execute(&db)
        .await
        .unwrap();
    while reconcile::run_one(&h.state).await.unwrap() {}
    let after = releases(&db, user).await;
    assert_eq!(after.len(), 2, "a late upload is a new revision");
    assert_ne!(after[0]["content"], after[1]["content"]);
    assert_ne!(after[0]["input_digest"], after[1]["input_digest"]);
    let later = after[1]["revision"].as_i64().unwrap();
    assert_eq!(later, revision + 1, "the sequence stays gapless");

    // The old revision keeps the figures it was published with, so a pin made against it still reads the same.
    assert_eq!(spans(&db, user, revision).await, spans_before);
    let days: Vec<i64> = daily(&db, user, later)
        .await
        .into_iter()
        .map(|(day, _, _, _, _, _)| day)
        .collect();
    assert!(days.contains(&early), "the late day is now credited");
    assert!(
        days.contains(&day_of(today - DAY + 22 * HOUR)),
        "the day that was already there is still credited: {days:?}"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_late_upload_never_moves_an_existing_pin(db: PgPool) {
    let h = Harness::new(db.clone());
    let (member_auth, user, device, mut events) = member(&h, "ada").await;
    let project = h.project(&device, "Orchard").await;
    let today = chrono::Utc::now().timestamp_millis();
    send(
        &h,
        &device,
        vec![day_activity(&mut events, today, 3, project)],
    )
    .await;
    h.drain().await;

    let time = h
        .get(&format!("/api/v1/time?{}", wide()), &member_auth)
        .await;
    let pin = h
        .post(
            "/api/v1/measurements",
            &member_auth,
            json!({"project_id": project, "from": iso(today - 5 * DAY), "to": iso(today + HOUR),
                   "expected_revision": time.body["revision"]}),
        )
        .await;
    assert_eq!(pin.status, 201, "{}", pin.body);
    let pinned = pin.body.clone();
    let shadow_before = releases(&db, user).await;

    // A new observation lands, and with it a new evaluation of everything before it.
    let mut later = Events {
        device: events.device,
        sequence: events.sequence,
    };
    send(
        &h,
        &device,
        vec![day_activity(&mut later, today, 1, project)],
    )
    .await;
    h.drain().await;

    let again = h
        .get(
            &format!("/api/v1/measurements/{}", pinned["id"].as_str().unwrap()),
            &member_auth,
        )
        .await;
    assert_eq!(again.status, 200, "{}", again.body);
    for field in [
        "revision",
        "total_seconds",
        "policy_digest",
        "metric_definition",
        "as_of",
    ] {
        assert_eq!(
            again.body[field], pinned[field],
            "a pin is the figure it was when it was made: {field} moved"
        );
    }
    assert_eq!(again.body["superseded"], json!(true), "and it says so");

    // What did move is the shadow revision, which no pin has ever read (M22).
    let shadow_after = releases(&db, user).await;
    assert!(shadow_after.len() > shadow_before.len());
    assert_eq!(
        shadow_after.last().unwrap()["status"],
        shadow_before.last().unwrap()["status"],
        "the status vocabulary is stable across a pass"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn deletion_and_export_cover_the_shadow_ledger(db: PgPool) {
    let h = Harness::keeping_edges(db.clone());
    let (member_auth, user, device, mut events) = member(&h, "ada").await;
    let project = h.project(&device, "Orchard").await;
    let today = chrono::Utc::now().timestamp_millis();
    let mut batch = vec![day_activity(&mut events, today, 2, project)];
    batch.extend(events.run(
        today - 2 * DAY + 9 * HOUR,
        today - 2 * DAY + 10 * HOUR,
        project,
        "run-1",
        "claude",
        Some("m"),
    ));
    send(&h, &device, batch).await;
    h.drain().await;
    let revision = shadow_current(&db, user).await.unwrap().revision;
    assert!(!spans(&db, user, revision).await.is_empty());

    // A subject access request hands over the experimental figures too, since Tandem holds them (7.1).
    let exported = h
        .get(
            "/api/v1/export",
            &Auth {
                cookie: member_auth.cookie.clone(),
                origin: Some(ORIGIN),
                ..Default::default()
            },
        )
        .await;
    assert_eq!(exported.status, 200, "{}", exported.body);
    assert_eq!(
        exported.body["shadow_revisions"].as_array().unwrap().len(),
        1
    );
    assert!(!exported.body["shadow_spans"].as_array().unwrap().is_empty());
    assert!(
        !exported.body["shadow_daily_totals"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        exported.body["shadow_objective_graphs"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let text = exported.body.to_string();
    for forbidden in ["raw_prompt", "diff_text", "command_text"] {
        assert!(!text.contains(forbidden), "the export names {forbidden}");
    }

    // Deleting the member removes every shadow row through the release table's cascade.
    let done = h
        .delete(
            "/api/v1/account",
            &Auth {
                cookie: member_auth.cookie.clone(),
                origin: Some(ORIGIN),
                ..Default::default()
            },
            json!({"confirm": "ada"}),
        )
        .await;
    assert_eq!(done.status, 204, "{}", done.body);
    for (table, sql) in [
        (
            "shadow_ledger_releases",
            "SELECT count(*) FROM shadow_ledger_releases WHERE user_id = $1",
        ),
        (
            "shadow_ledger_current",
            "SELECT count(*) FROM shadow_ledger_current WHERE user_id = $1",
        ),
        (
            "weighted_credit_spans",
            "SELECT count(*) FROM weighted_credit_spans WHERE user_id = $1",
        ),
        (
            "daily_weighted_totals",
            "SELECT count(*) FROM daily_weighted_totals WHERE user_id = $1",
        ),
        (
            "objective_graphs",
            "SELECT count(*) FROM objective_graphs WHERE user_id = $1",
        ),
        (
            "objective_edges",
            "SELECT count(*) FROM objective_edges WHERE user_id = $1",
        ),
    ] {
        let left: i64 = sqlx::query_scalar(sql)
            .bind(user)
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(left, 0, "{table} outlived the member");
    }
}

/// M34, at the source of the number rather than through the queue: the same events in a different arrival order
/// produce the same ledger and the same digest.
#[test]
fn shuffled_arrival_gives_the_same_shadow_ledger() {
    let user = Uuid::from_u128(11);
    let project = Uuid::from_u128(4);
    let other = Uuid::from_u128(5);
    let base = chrono::Utc::now().timestamp_millis() - 6 * DAY;
    let cutoff = base + 5 * DAY;
    let mut events = Events {
        device: Uuid::from_u128(9),
        sequence: 0,
    };
    let mut built: Vec<Value> = Vec::new();
    built.push(events.typing(base + 20 * M, 25 * M, project));
    built.push(events.typing(base + 60 * M, 25 * M, other));
    built.extend(events.run(
        base + 2 * HOUR,
        base + 3 * HOUR,
        project,
        "run-a",
        "claude",
        Some("m"),
    ));
    built.push(events.heartbeat(base + 4 * HOUR, project, "vscode", Some("Rust")));
    built.push(events.typing(base + 5 * M, 20 * M, project));
    built.push(events.typing(base + 90 * M, 15 * M, other));

    let parsed: Vec<Event> = built
        .iter()
        .map(|e| Event::parse(e).expect("a well formed envelope"))
        .collect();
    let forward = shadow::compute(user, &parsed, cutoff, None).unwrap();
    let stored = shadow::compute_owned(user, parsed.clone(), cutoff, None).unwrap();
    assert_eq!(stored.content_digest(), forward.content_digest());
    let forward_spans = forward.shadow.spans();

    // A rotation, then a reversal: two different arrival orders of one set.
    let mut rotated = parsed.clone();
    rotated.rotate_left(3);
    let mut reversed = parsed.clone();
    reversed.reverse();

    for (label, order) in [("rotated", &rotated), ("reversed", &reversed)] {
        let pass = shadow::compute(user, order, cutoff, None).unwrap();
        assert_eq!(
            pass.shadow.spans(),
            forward_spans,
            "{label} arrival changed the spans"
        );
        assert_eq!(
            pass.content_digest(),
            forward.content_digest(),
            "{label} arrival changed the digest"
        );
        assert_eq!(
            pass.graph.digest, forward.graph.digest,
            "{label} graph moved"
        );
    }
}

/// A model that claims one release and answers one way, for the paths no trained model reaches yet.
struct Stub {
    release: ReleaseId,
    schema: u32,
    fails: bool,
    class: StateClass,
    seen: Mutex<Vec<SegmentInput>>,
}

impl Stub {
    fn new(release: ReleaseId) -> Self {
        Stub {
            release,
            schema: tandem_inference::segment::FeatureSchema::current().version,
            fails: false,
            class: StateClass::EligibleHuman,
            seen: Mutex::default(),
        }
    }
}

impl InferenceModel for Stub {
    fn release(&self) -> &ReleaseId {
        &self.release
    }
    fn feature_schema_version(&self) -> u32 {
        self.schema
    }
    fn required_features(&self) -> &[Feature] {
        &[]
    }
    fn predict(&self, input: &SegmentInput) -> Result<MassBreakdown, InferenceError> {
        self.seen.lock().unwrap().push(input.clone());
        if self.fails {
            return Err(InferenceError::Unavailable);
        }
        let mut masses = MassBreakdown::ZERO;
        masses.set(self.class, 1.0);
        Ok(masses)
    }
}

/// M42: a release id is recorded only when the model that carries it decided the pass.
#[test]
fn an_unusable_release_changes_the_status_and_nothing_else() {
    let schema = tandem_inference::segment::FeatureSchema::current();
    let baseline = *BaselineModel::strict().release();
    let usable = Stub::new(whole_release(7));
    assert_eq!(
        shadow::select_release(Some(&usable), &baseline, &schema),
        (usable.release, None)
    );
    assert_eq!(
        shadow::select_release(None, &baseline, &schema),
        (baseline, Some(shadow::FallbackReason::NoRelease))
    );
    let incomplete = Stub::new(baseline);
    assert_eq!(
        shadow::select_release(Some(&incomplete), &baseline, &schema),
        (baseline, Some(shadow::FallbackReason::IncompleteRelease))
    );
    let other_schema = Stub {
        schema: schema.version + 1,
        ..Stub::new(whole_release(7))
    };
    assert_eq!(
        shadow::select_release(Some(&other_schema), &baseline, &schema),
        (baseline, Some(shadow::FallbackReason::IncompatibleSchema))
    );
}

/// The identity on a pass is the identity of what computed it: the model's when it ran, the fallback's
/// when it failed part way.
#[test]
fn a_pass_is_recorded_under_what_actually_decided_it() {
    let (user, project) = (Uuid::from_u128(1), Uuid::from_u128(2));
    let mut events = fixture();
    let built = [events.typing(BASE, 5 * M, project)];
    let parsed = parse(&built);
    let cutoff = BASE + DAY;
    let baseline = BaselineModel::strict().release().fingerprint().to_string();

    let model = Stub::new(whole_release(7));
    let ran = shadow::compute(user, &parsed, cutoff, Some(&model)).unwrap();
    assert_eq!(
        ran.shadow.release_digest,
        model.release.fingerprint().to_string()
    );
    assert!(!ran.shadow.fallback_used);
    assert!(!model.seen.lock().unwrap().is_empty());

    let broken = Stub {
        fails: true,
        ..Stub::new(whole_release(7))
    };
    let fell = shadow::compute(user, &parsed, cutoff, Some(&broken)).unwrap();
    let alone = shadow::compute(user, &parsed, cutoff, None).unwrap();
    assert_eq!(fell.shadow.release_digest, baseline);
    assert_eq!(
        fell.shadow.fallback_reason,
        Some(shadow::FallbackReason::ModelError)
    );
    assert_eq!(fell.shadow.spans(), alone.shadow.spans());
}

const BASE: i64 = 1_795_903_200_000;

fn fixture() -> Events {
    Events {
        device: Uuid::from_u128(9),
        sequence: 0,
    }
}

fn parse(built: &[Value]) -> Vec<Event> {
    built
        .iter()
        .map(|e| Event::parse(e).expect("a well formed envelope"))
        .collect()
}

/// What the model is handed for each segment of these events.
fn inputs(built: &[Value]) -> Vec<SegmentInput> {
    let model = Stub::new(whole_release(7));
    shadow::compute(Uuid::from_u128(1), &parse(built), BASE + DAY, Some(&model)).unwrap();
    model.seen.into_inner().unwrap()
}

fn total(inputs: &[SegmentInput], feature: Feature) -> f64 {
    inputs
        .iter()
        .filter_map(|input| match input.features.get(feature) {
            Some(FeatureValue::Observed(value)) => Some(value),
            _ => None,
        })
        .sum()
}

/// A test the agent ran is not a person's test, and its passing is not a person's evaluation.
#[test]
fn an_agents_checks_never_count_as_the_persons() {
    let project = Uuid::from_u128(2);
    let mut events = fixture();
    let mut built = events.run(BASE, BASE + 10_000, project, "run-a", "claude", None);
    let mut check = events.event(
        BASE + 5_000,
        "test.result",
        "agent",
        Some(project),
        json!({"outcome": "pass"}),
    );
    check["run_id"] = json!("run-a");
    check["root_task_id"] = json!("task-a");
    built.push(check);
    let seen = inputs(&built);
    assert_eq!(total(&seen, Feature::HumanTestCount), 0.0);
    assert_eq!(total(&seen, Feature::AgentCheckCount), 1.0);
    assert!(
        total(&seen, Feature::TaskLinked) > 0.0,
        "the task link reaches the model"
    );
    assert_eq!(total(&seen, Feature::TaskEvaluated), 0.0);
}

/// Working beside a running agent is still working: both durations include the overlap.
#[test]
fn simultaneous_work_counts_for_both_sides() {
    let project = Uuid::from_u128(2);
    let mut events = fixture();
    let mut built = events.run(BASE, BASE + 10_000, project, "run-a", "claude", None);
    built.push(events.typing(BASE + 1_000, 4_000, project));
    let seen = inputs(&built);
    assert_eq!(total(&seen, Feature::SharedActiveMs), 4_000.0);
    assert_eq!(total(&seen, Feature::HumanActiveMs), 4_000.0);
    assert!(total(&seen, Feature::AgentRunActive) > 0.0);
}

/// No presence report is not absence. A lock report is, and an absent segment is settled before any model runs.
#[test]
fn only_a_sensor_report_says_a_person_was_away() {
    let project = Uuid::from_u128(2);
    let mut events = fixture();
    let run = events.run(BASE, BASE + 10_000, project, "run-a", "claude", None);
    let unreported = inputs(&run);
    assert!(!unreported.is_empty());
    assert!(unreported.iter().all(|i| !i.gates.known_absent));

    let mut events = fixture();
    let mut locked = vec![events.event(
        BASE - 1_000,
        "presence.change",
        "unknown",
        None,
        json!({"state": "lock"}),
    )];
    locked.extend(events.run(BASE, BASE + 10_000, project, "run-a", "claude", None));
    assert!(inputs(&locked).is_empty());
}

/// A prompt, an hour of agent work behind a locked screen, then a test run by hand: what the two experiments say
/// about it. `assessed` leaves the last step out, `locked_other` locks a second computer instead.
fn delegated_day(assessed: bool) -> (Vec<Value>, Uuid) {
    let project = Uuid::from_u128(2);
    let mut events = fixture();
    let tagged = |mut event: Value| {
        event["root_task_id"] = json!("task-a");
        event
    };
    let mut built = vec![tagged(events.event(
        BASE,
        "human.prompt.submit",
        "human",
        Some(project),
        json!({"turn_id": "t1"}),
    ))];
    built.push(events.event(
        BASE + M,
        "presence.change",
        "unknown",
        None,
        json!({"state": "lock"}),
    ));
    let run = events.run(
        BASE + 2 * M,
        BASE + 32 * M,
        project,
        "run-a",
        "claude",
        None,
    );
    built.extend(run.into_iter().map(tagged));
    // The harness keeps saying it is alive, as a real one does.
    for minute in 3..32 {
        let mut alive = events.event(
            BASE + minute * M,
            "agent.run.liveness",
            "agent",
            Some(project),
            json!({}),
        );
        alive["run_id"] = json!("run-a");
        built.push(tagged(alive));
    }
    built.push(events.event(
        BASE + 40 * M,
        "presence.change",
        "unknown",
        None,
        json!({"state": "unlock"}),
    ));
    if assessed {
        built.push(tagged(events.event(
            BASE + 41 * M,
            "test.result",
            "human",
            Some(project),
            json!({"outcome": "fail"}),
        )));
    }
    (built, project)
}

/// D01, D02, D05: the delegation experiment counts directed, assessed agent work done behind a lock; the stored
/// human experiment counts none of it; without the assessment it stays pending.
#[test]
fn delegated_work_behind_a_lock_counts_only_in_the_delegation_experiment() {
    let user = Uuid::from_u128(1);
    let cutoff = BASE + DAY;
    let model = Stub {
        class: StateClass::EligibleDelegated,
        ..Stub::new(whole_release(7))
    };
    let window = Span::new(BASE + 2 * M, BASE + 32 * M);

    let (built, project) = delegated_day(true);
    let events = parse(&built);
    let rules = Policy::strict();
    let pass = shadow::compute_delegated(user, &events, cutoff, &model, &rules).unwrap();
    let totals = pass.shadow.ledger.totals(Some(project), window);
    assert!(totals.delegated_ms > 20 * M, "{totals:?}");
    assert!(totals.delegated_ms <= 30 * M);
    assert_eq!(totals.human_ms, 0);

    let strict = shadow::compute(user, &events, cutoff, Some(&model)).unwrap();
    assert_eq!(strict.shadow.ledger.totals(None, window).credit_ms, 0);

    let (unreviewed, _) = delegated_day(false);
    let pending =
        shadow::compute_delegated(user, &parse(&unreviewed), cutoff, &model, &rules).unwrap();
    assert_eq!(pending.shadow.ledger.totals(None, window).credit_ms, 0);
}

/// Stretching a segment over quiet execution must not hand the stretch to the person, whatever the model says.
#[test]
fn quiet_execution_adds_no_human_time_in_the_delegation_experiment() {
    let user = Uuid::from_u128(1);
    let cutoff = BASE + DAY;
    // A model that calls everything the person's own work.
    let model = Stub {
        class: StateClass::EligibleHuman,
        ..Stub::new(whole_release(7))
    };
    let (mut built, project) = delegated_day(true);
    built.retain(|event| event["event_type"] != "presence.change");
    let events = parse(&built);
    let window = Span::new(BASE - DAY, cutoff);
    let strict = shadow::compute(user, &events, cutoff, Some(&model)).unwrap();
    let strict = strict.shadow.ledger.totals(Some(project), window);
    let pass = shadow::compute_delegated(user, &events, cutoff, &model, &Policy::strict()).unwrap();
    let delegated = pass.shadow.ledger.totals(Some(project), window);
    assert!(
        delegated.human_ms <= strict.human_ms,
        "{delegated:?} against {strict:?}"
    );
}

/// Whatever a model says, an agent busy long after the person's last act is not the person's time.
#[test]
fn a_person_is_credited_only_near_something_they_did() {
    let user = Uuid::from_u128(1);
    let project = Uuid::from_u128(2);
    let cutoff = BASE + DAY;
    let model = Stub {
        class: StateClass::EligibleHuman,
        ..Stub::new(whole_release(7))
    };
    let mut recorder = fixture();
    let mut built = vec![recorder.event(
        BASE,
        "human.prompt.submit",
        "human",
        Some(project),
        json!({"turn_id": "t"}),
    )];
    // An hour of tool calls, one every ten seconds.
    for step in 1..360 {
        built.push(recorder.event(
            BASE + step * 10_000,
            "agent.tool.start",
            "agent",
            Some(project),
            json!({"tool": "shell", "operation_id": format!("op-{step}")}),
        ));
    }
    let pass = shadow::compute(user, &parse(&built), cutoff, Some(&model)).unwrap();
    let totals = pass
        .shadow
        .ledger
        .totals(Some(project), Span::new(BASE - DAY, cutoff));
    assert!(
        totals.human_ms > 0 && totals.human_ms <= 10 * 60_000,
        "{totals:?}"
    );
}

/// P04, P05: a lock speaks for its own computer. Another one reporting its user present means they had not left.
#[test]
fn a_lock_on_one_computer_does_not_make_the_person_absent_on_another() {
    let project = Uuid::from_u128(2);
    let mut laptop = fixture();
    let mut desk = Events {
        device: Uuid::from_u128(10),
        sequence: 0,
    };
    let mut built = vec![
        desk.event(
            BASE - 2_000,
            "presence.change",
            "unknown",
            None,
            json!({"state": "unlock"}),
        ),
        laptop.event(
            BASE - 1_000,
            "presence.change",
            "unknown",
            None,
            json!({"state": "lock"}),
        ),
    ];
    built.extend(desk.run(BASE, BASE + 10_000, project, "run-a", "claude", None));
    let seen = inputs(&built);
    assert!(!seen.is_empty());
    assert!(seen.iter().all(|i| !i.gates.known_absent));
}

/// Unanswerable questions are missing, not zero; extraction labels reach the model when a record exists.
#[test]
fn extraction_records_reach_the_model_and_their_absence_is_missing() {
    let project = Uuid::from_u128(2);
    let mut events = fixture();
    let plain = [events.typing(BASE, 5_000, project)];
    let seen = inputs(&plain);
    for feature in [
        Feature::SemanticConstraintCount,
        Feature::SemanticDebugIntent,
        Feature::FocusProjectMs,
        Feature::AgentFileChangeMs,
        Feature::InteractionGapMs,
    ] {
        assert!(
            seen.iter().all(|i| i.features.is_missing(feature)),
            "{} should be missing",
            feature.as_str()
        );
    }

    let mut record = events.event(
        BASE + 1_000,
        "feature.record",
        "human",
        Some(project),
        json!({}),
    );
    record["payload"] = json!({
        "schema_version": 2, "feature_schema_version": 1,
        "extractor_id": "local-intent-v1",
        "extractor_digest": format!("sha256:{}", "ab".repeat(32)),
        "event_id": record["event_id"], "project_id": project, "source_group": "hook",
        "features": {"intent": ["debug"], "intent_confidence": 750, "constraint_count": 2, "constraint_bucket": "s",
                     "has_hypothesis": true},
        "observed_at_ms": BASE + 1_000,
    });
    let built = [plain[0].clone(), record];
    let seen = inputs(&built);
    assert_eq!(total(&seen, Feature::SemanticAvailable), 1.0);
    assert_eq!(total(&seen, Feature::SemanticConstraintCount), 2.0);
    assert_eq!(total(&seen, Feature::SemanticDebugIntent), 1.0);
    assert_eq!(total(&seen, Feature::SemanticHypothesis), 1.0);
    assert_eq!(total(&seen, Feature::SemanticDesignIntent), 0.0);
    assert!(
        seen.iter()
            .all(|i| i.features.get(Feature::HumanTerminalCount)
                == Some(FeatureValue::Missing(MissingReason::NotInstrumented)))
    );
}

/// A release with all five parts present, which is the shape a signed pointer has.
fn whole_release(seed: u8) -> ReleaseId {
    let d = |b: u8| tandem_inference::Digest::from_bytes([b; 32]);
    ReleaseId::from_parts(d(seed), d(seed + 1), d(seed + 2), d(seed + 3), d(seed + 4))
}

/// M45: the published v3 ledger converted at full weight reads identically, so keeping strict unchanged and
/// moving it later cannot both be a surprise.
#[sqlx::test(migrator = "MIGRATOR")]
async fn a_legacy_ledger_converted_at_full_weight_reads_the_same(db: PgPool) {
    let h = Harness::new(db.clone());
    let (member_auth, _user, device, mut events) = member(&h, "ada").await;
    let project = h.project(&device, "Orchard").await;
    let other = h.project(&device, "Harbor").await;
    let today = chrono::Utc::now().timestamp_millis();
    send(
        &h,
        &device,
        vec![
            day_activity(&mut events, today, 3, project),
            day_activity(&mut events, today, 2, other),
            events.typing(today - DAY + 8 * HOUR, 40 * M, project),
        ],
    )
    .await;
    h.drain().await;
    let rows: Vec<Value> = sqlx::query_scalar(
        "SELECT envelope FROM events ORDER BY occurred_at_ms, device_id, event_id",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    let parsed: Vec<Event> = rows
        .iter()
        .map(Event::parse)
        .collect::<Result<_, _>>()
        .unwrap();
    let cutoff = today + HOUR;
    let legacy: Ledger = compute(&parsed, &Policy::strict(), cutoff);
    let weighted = WeightedLedger::from_legacy(_user, &legacy).unwrap();
    let window = Span::new(today - 20 * DAY, cutoff);

    // Every converted span holds its whole length: weight 1_000_000 ppm is the same interval, unchanged.
    assert_eq!(weighted.spans.len(), legacy.spans.len());
    for (a, b) in weighted.spans.iter().zip(&legacy.spans) {
        assert_eq!(a.weight_ppm, 1_000_000);
        assert_eq!(
            (a.start_ms, a.end_ms, a.project),
            (b.span.start, b.span.end, b.project)
        );
        assert_eq!(a.reason, b.reason);
        assert_eq!(
            a.credit(window).owned_ms,
            b.span.clip(window).map(|s| s.len()).unwrap_or(0)
        );
    }

    // Totals, per project and per day agree to the millisecond.
    let strict = legacy.totals(None, window);
    let converted = weighted.totals(None, window);
    assert_eq!(converted.credit_ms, strict.credit_ms);
    assert_eq!(
        converted.human_ms + converted.delegated_ms,
        strict.credit_ms
    );
    assert_eq!(converted.human_ms, strict.direct_ms + strict.inferred_ms);
    assert_eq!(converted.delegated_ms, strict.allowance_ms);

    let mut legacy_days: BTreeMap<i64, i64> = BTreeMap::new();
    for (day, totals) in legacy.daily(None, window) {
        legacy_days.insert(day, totals.credit_ms);
    }
    let mut weighted_days: BTreeMap<i64, i64> = BTreeMap::new();
    for (day, totals) in weighted.daily(None, window) {
        weighted_days.insert(day, totals.credit_ms);
    }
    assert_eq!(legacy_days, weighted_days, "day totals differ");

    let mut legacy_projects: BTreeMap<Uuid, i64> = BTreeMap::new();
    for project in legacy.projects.keys() {
        legacy_projects.insert(*project, legacy.totals(Some(*project), window).credit_ms);
    }
    for (project, totals) in weighted.by_project(window) {
        assert_eq!(
            totals.credit_ms, legacy_projects[&project],
            "project {project} differs"
        );
    }
    assert_eq!(legacy_projects.len(), weighted.by_project(window).len());

    // And the API still answers with the strict figure it answered with before any of this existed.
    let time = h
        .get(&format!("/api/v1/time?{}", wide()), &member_auth)
        .await;
    assert_eq!(time.status, 200, "{}", time.body);
    assert_eq!(
        time.body["total_seconds"].as_i64().unwrap(),
        strict.seconds(),
        "the published figure moved"
    );
    assert_eq!(
        time.body["total_milliseconds"].as_i64().unwrap(),
        strict.credit_ms
    );
}

/// Run this test alone under /usr/bin/time -v to measure peak memory on a tool-heavy history.
#[test]
#[ignore = "large history memory benchmark"]
fn profile_tool_history() {
    let user = Uuid::from_u128(1);
    let project = Uuid::from_u128(2);
    let mut recorder = fixture();
    let mut events = Vec::with_capacity(100_000);
    for run in 0..1_000 {
        let run_id = format!("run-{run}");
        for step in 0..100 {
            let at = BASE + (run * 100 + step) * 3_000;
            let op = format!("op-{run}-{}", step / 2);
            let (kind, actor, payload) = match step {
                0 => ("human.prompt.submit", "human", json!({"turn_id":run_id})),
                1 => ("agent.run.start", "agent", json!({"harness":"codex"})),
                98 => ("agent.run.end", "agent", json!({"status":"completed"})),
                99 => (
                    "editor.heartbeat",
                    "unknown",
                    json!({"editor":"vscode","write":true}),
                ),
                n if n % 2 == 0 => (
                    "agent.tool.start",
                    "agent",
                    json!({"tool":"shell","operation_id":op}),
                ),
                _ => (
                    "agent.tool.end",
                    "agent",
                    json!({"tool":"shell","operation_id":op,"result":"ok"}),
                ),
            };
            let mut event = recorder.event(at, kind, actor, Some(project), payload);
            event["root_task_id"] = json!(run_id);
            if actor == "agent" {
                event["run_id"] = json!(run_id);
            }
            events.push(Event::parse(&event).expect(kind));
        }
    }
    let pass = shadow::compute_owned(user, events, BASE + 4 * DAY, None).unwrap();
    assert!(pass.graph.node_count > 0);
}
