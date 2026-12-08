// SPDX-License-Identifier: AGPL-3.0-only
//! Credit chunks (PRD §15, migrations 0011 and 0021). A new revision writes rows only for the days its credit changed
//! on, while every read, total, `frozen_before_ms` carry-forward, pin and older revision gets back the same spans it
//! had when each revision copied the whole history.

mod common;

use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use tandem_server::{MIGRATOR, reconcile, retention};
use uuid::Uuid;

const HOUR: i64 = 3_600_000;

/// The strict ledger's current revision.
async fn revision(db: &PgPool, user: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT revision FROM current_ledgers WHERE user_id = $1 AND policy_id = 'strict-v1'",
    )
    .bind(user)
    .fetch_one(db)
    .await
    .unwrap()
}

async fn count(db: &PgPool, sql: &'static str, user: Uuid) -> i64 {
    sqlx::query_scalar::<_, i64>(sql)
        .bind(user)
        .fetch_one(db)
        .await
        .unwrap()
}

/// How many chunk rows and span rows the strict ledger stores, which is what a revision pays for.
async fn stored_chunks(db: &PgPool, user: Uuid) -> i64 {
    count(
        db,
        "SELECT count(*) FROM credit_chunks WHERE user_id = $1 AND policy_id = 'strict-v1'",
        user,
    )
    .await
}

async fn stored_spans(db: &PgPool, user: Uuid) -> i64 {
    count(
        db,
        "SELECT count(*) FROM credit_chunk_spans WHERE user_id = $1 AND policy_id = 'strict-v1'",
        user,
    )
    .await
}

/// One revision's credit, in the order a read returns it. Two revisions agree when these strings agree.
async fn credit_of(db: &PgPool, user: Uuid, revision: i64) -> Vec<String> {
    let rows = sqlx::query_as::<_, (Uuid, i64, i64, String, String)>(
        "SELECT project_id, lower(span), upper(span), kind, reason FROM credit_spans
         WHERE user_id = $1 AND policy_id = 'strict-v1' AND revision = $2
         ORDER BY lower(span), upper(span), project_id, kind COLLATE \"C\", reason COLLATE \"C\"",
    )
    .bind(user)
    .bind(revision)
    .fetch_all(db)
    .await
    .unwrap();
    rows.into_iter()
        .map(|(p, a, b, k, r)| format!("{p}|{a}|{b}|{k}|{r}"))
        .collect()
}

async fn credit_ms(db: &PgPool, user: Uuid, revision: i64) -> i64 {
    sqlx::query_scalar::<_, i64>(
        "SELECT coalesce(sum(upper(span) - lower(span)), 0)::bigint FROM credit_spans
         WHERE user_id = $1 AND policy_id = 'strict-v1' AND revision = $2",
    )
    .bind(user)
    .bind(revision)
    .fetch_one(db)
    .await
    .unwrap()
}

async fn member_id(db: &PgPool, handle: &str) -> Uuid {
    sqlx::query_scalar("SELECT id FROM users WHERE handle = $1")
        .bind(handle)
        .fetch_one(db)
        .await
        .unwrap()
}

/// A window covering every day these tests write, in the form the hours routes take.
fn wide() -> String {
    let now = chrono::Utc::now().timestamp_millis();
    format!("from={}&to={}", iso(now - 20 * DAY), iso(now + HOUR))
}

/// Twenty minutes of measured editing at 22:00 on the UTC day `days` before today, so it is always in the past and
/// always alone in its day.
fn day_activity(events: &mut Events, today: i64, days: i64, project: Uuid) -> Value {
    events.typing(today - days * DAY + 22 * HOUR, 20 * M, project)
}

async fn send_events(h: &Harness, device: &Auth, events: Vec<Value>) {
    let reply = h
        .post("/api/v1/events/batch", device, json!({"events": events}))
        .await;
    assert_eq!(reply.status, 202, "{}", reply.body);
}

async fn day_figures(h: &Harness, member: &Auth) -> Vec<(String, i64)> {
    let body = h
        .get(&format!("/api/v1/days?{}", wide()), member)
        .await
        .body;
    body["days"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["date"].as_str().unwrap().to_owned(),
                row["total_seconds"].as_i64().unwrap(),
            )
        })
        .collect()
}

async fn total_seconds(h: &Harness, member: &Auth) -> i64 {
    let body = h
        .get(&format!("/api/v1/time?{}", wide()), member)
        .await
        .body;
    body["total_seconds"]
        .as_i64()
        .unwrap_or_else(|| panic!("{}", body))
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_new_revision_writes_only_the_day_that_changed(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("chunk-history").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "orchard").await;
    let user = member_id(&h.state.db, "chunk-history").await;
    let today = chrono::Utc::now().timestamp_millis().div_euclid(DAY) * DAY;
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };

    // A long history: twelve separate UTC days of credit.
    send_events(
        &h,
        &device,
        (1..=12)
            .map(|day| day_activity(&mut events, today, day, project))
            .collect(),
    )
    .await;
    h.drain().await;
    let first = revision(&h.state.db, user).await;
    assert_eq!(
        stored_chunks(&h.state.db, user).await,
        12,
        "one chunk for each day of credit"
    );
    assert_eq!(stored_spans(&h.state.db, user).await, 12);
    assert_eq!(credit_of(&h.state.db, user, first).await.len(), 12);
    let before = day_figures(&h, &member).await;
    assert_eq!(before.len(), 12);
    let before_total = total_seconds(&h, &member).await;
    assert_eq!(before_total, 12 * 1200);

    // A measurement pins this revision, so its credit stays readable while later revisions arrive.
    let pinned = h
        .post(
            "/api/v1/measurements",
            &member,
            json!({"project_id": project, "from": iso(today - 20 * DAY), "to": iso(today + HOUR)}),
        )
        .await;
    assert_eq!(pinned.status, 201, "{}", pinned.body);
    assert_eq!(pinned.body["revision"], format!("rev_{first}"));

    // One more stretch, in the same hour of the sixth day.
    send_events(
        &h,
        &device,
        vec![events.typing(today - 6 * DAY + 22 * HOUR + 30 * M, 10 * M, project)],
    )
    .await;
    h.drain().await;
    let second = revision(&h.state.db, user).await;
    assert_eq!(second, first + 1, "the change is a new revision");
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM credit_chunks WHERE user_id = $1 AND policy_id = 'strict-v1' AND to_revision = $2",
        )
        .bind(user)
        .bind(second)
        .fetch_one(&h.state.db)
        .await
        .unwrap(),
        1,
        "only the sixth day was superseded"
    );
    assert_eq!(
        stored_chunks(&h.state.db, user).await,
        13,
        "one day closed and one chunk added, the other eleven left alone"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM credit_chunks WHERE user_id = $1 AND policy_id = 'strict-v1' AND to_revision IS NULL AND from_revision = $2",
        )
        .bind(user)
        .bind(first)
        .fetch_one(&h.state.db)
        .await
        .unwrap(),
        11,
        "eleven days still read the chunks the first revision wrote"
    );
    // Two rows were written: the sixth day's pair, while its old chunk stays to serve the pinned revision.
    let written = stored_spans(&h.state.db, user).await - 12;
    let readable = credit_of(&h.state.db, user, second).await.len() as i64;
    assert_eq!(written, 2, "the changed day's spans and no others");
    assert_eq!(readable, 13);
    assert!(
        written < readable,
        "a revision no longer copies the history it reads: {written} rows written for {readable} read back"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM credit_chunks WHERE user_id = $1 AND policy_id = 'strict-v1' AND to_revision = $2",
        )
        .bind(user)
        .bind(second)
        .fetch_one(&h.state.db)
        .await
        .unwrap(),
        1,
        "only the sixth day was superseded"
    );
    assert_eq!(
        stored_chunks(&h.state.db, user).await,
        13,
        "one day closed and one chunk added, the other eleven left alone"
    );
    assert_eq!(
        count(
            &h.state.db,
            "SELECT count(*) FROM credit_chunks WHERE user_id = $1 AND policy_id = 'strict-v1' AND to_revision IS NULL",
            user,
        )
        .await,
        12,
        "still exactly one live chunk per day"
    );
    // The revision reads thirteen spans and stores two more: the changed day's pair, while the old chunk of that day
    // stays behind to serve the revision before it.
    let written = stored_spans(&h.state.db, user).await - 12;
    let readable = credit_of(&h.state.db, user, second).await.len() as i64;
    assert_eq!(written, 2, "the changed day's spans and no others");
    assert_eq!(readable, 13);
    assert!(
        written < readable,
        "a revision no longer copies the history it reads: {written} rows written for {readable} read back"
    );

    // The figures are the ones the copied-history model gave: one day grew, every other day held still.
    let touched = iso(today - 6 * DAY)[..10].to_owned();
    let after = day_figures(&h, &member).await;
    assert_eq!(after.len(), 12, "{after:?}");
    for (day, seconds) in &after {
        let expected = if *day == touched { 1800 } else { 1200 };
        assert_eq!(*seconds, expected, "{after:?}");
    }
    assert_eq!(total_seconds(&h, &member).await, before_total + 600);
    assert_eq!(credit_ms(&h.state.db, user, second).await, 15_000 * 1000);
    assert_eq!(credit_of(&h.state.db, user, first).await.len(), 12);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_pinned_revision_keeps_reading_its_own_credit(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("chunk-pin").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "ledger").await;
    let user = member_id(&h.state.db, "chunk-pin").await;
    let today = chrono::Utc::now().timestamp_millis().div_euclid(DAY) * DAY;
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    send_events(
        &h,
        &device,
        (1..=4)
            .map(|day| day_activity(&mut events, today, day, project))
            .collect(),
    )
    .await;
    h.drain().await;

    let pinned_at = revision(&h.state.db, user).await;
    let frozen_credit = credit_of(&h.state.db, user, pinned_at).await;
    let frozen_ms = credit_ms(&h.state.db, user, pinned_at).await;
    let measurement = h
        .post(
            "/api/v1/measurements",
            &member,
            json!({"project_id": project, "from": iso(today - 10 * DAY), "to": iso(today + HOUR)}),
        )
        .await;
    assert_eq!(measurement.status, 201, "{}", measurement.body);
    assert_eq!(measurement.body["revision"], format!("rev_{pinned_at}"));
    let id = measurement.body["id"].as_str().unwrap().to_owned();
    let mut pinned_row = h
        .get(&format!("/api/v1/measurements/{id}"), &member)
        .await
        .body;
    let was_current = pinned_row.as_object_mut().unwrap().remove("superseded");
    assert_eq!(was_current, Some(Value::Bool(false)));
    let pinned_evidence = h
        .get(&format!("/api/v1/measurements/{id}/evidence"), &member)
        .await
        .body;
    assert_eq!(
        pinned_evidence["credit"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["seconds"].as_i64().unwrap())
            .sum::<i64>()
            * 1000,
        frozen_ms,
        "the pin's evidence lists the credit its revision held"
    );

    // Two more revisions: a fifth day, then a longer stretch on a day the pin already covers.
    for event in [
        events.typing(today - 1 * DAY + 23 * HOUR, 10 * M, project),
        events.typing(today - 3 * DAY + 23 * HOUR, 30 * M, project),
    ] {
        send_events(&h, &device, vec![event]).await;
        h.drain().await;
    }
    let last = revision(&h.state.db, user).await;
    assert_eq!(last, pinned_at + 2, "the pin's revision is history now");
    assert_eq!(
        count(
            &h.state.db,
            "SELECT count(*) FROM ledgers WHERE user_id = $1 AND policy_id = 'strict-v1'",
            user,
        )
        .await,
        2,
        "the pin kept its revision and the unpinned one between them was dropped"
    );

    // The pinned revision still reads exactly what it did, and its evidence is unchanged.
    assert_eq!(credit_of(&h.state.db, user, pinned_at).await, frozen_credit);
    assert_eq!(credit_ms(&h.state.db, user, pinned_at).await, frozen_ms);
    assert_eq!(credit_of(&h.state.db, user, last).await.len(), 6);
    let mut kept_row = h
        .get(&format!("/api/v1/measurements/{id}"), &member)
        .await
        .body;
    let superseded = kept_row.as_object_mut().unwrap().remove("superseded");
    assert_eq!(
        superseded,
        Some(Value::Bool(true)),
        "the pin now says a newer revision exists"
    );
    assert_eq!(kept_row, pinned_row, "a pin keeps its figure");
    assert_eq!(
        h.get(&format!("/api/v1/measurements/{id}/evidence"), &member)
            .await
            .body,
        pinned_evidence,
        "and the credit its evidence listed"
    );
    assert_eq!(
        count(
            &h.state.db,
            "SELECT count(*) FROM credit_chunks c WHERE c.user_id = $1 AND c.policy_id = 'strict-v1'
             AND NOT EXISTS (SELECT 1 FROM ledgers l WHERE l.user_id = c.user_id AND l.policy_id = c.policy_id
               AND l.revision >= c.from_revision AND l.revision < coalesce(c.to_revision, 9223372036854775807))",
            user,
        )
        .await,
        0,
        "no chunk version outlives the revisions that read it"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_backfill_digest_is_the_digest_the_server_computes(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("chunk-digest").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "orchard").await;
    let user = member_id(&h.state.db, "chunk-digest").await;
    let today = chrono::Utc::now().timestamp_millis().div_euclid(DAY) * DAY;
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    let mut batch: Vec<Value> = (1..=3)
        .map(|day| day_activity(&mut events, today, day, project))
        .collect();
    batch.extend(events.run(
        today - 2 * DAY + 22 * HOUR + 20 * M,
        today - 2 * DAY + 22 * HOUR + 25 * M,
        project,
        "run-1",
        "claude-code",
        Some("model-x"),
    ));
    send_events(&h, &device, batch).await;
    h.drain().await;
    let chunks = stored_chunks(&h.state.db, user).await;
    let spans = stored_spans(&h.state.db, user).await;
    assert!(chunks >= 3, "{chunks} chunks for three days of credit");
    assert_eq!(
        total_seconds(&h, &member).await * 1000,
        credit_ms(&h.state.db, user, revision(&h.state.db, user).await).await,
        "the hours route adds up the same chunks the ledger stores"
    );

    // Migration 0011 hashes a day's credit with this SQL. If it disagreed with the server, every day of a member's
    // history would look changed on the first recompute after the migration.
    let disagreed = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM credit_chunks c WHERE c.user_id = $1 AND c.policy_id = 'strict-v1' AND c.digest <> (
           SELECT sha256(string_agg(
               s.project_id::text || '|' || lower(s.span)::text || '|' || upper(s.span)::text || '|' || s.kind || '|' || s.reason,
               chr(10) ORDER BY s.project_id, lower(s.span), upper(s.span), s.kind COLLATE \"C\", s.reason COLLATE \"C\"
           )::bytea)
           FROM credit_chunk_spans s
           WHERE (s.user_id, s.policy_id, s.day, s.from_revision) = (c.user_id, c.policy_id, c.day, c.from_revision))",
    )
    .bind(user)
    .fetch_one(&h.state.db)
    .await
    .unwrap();
    assert_eq!(
        disagreed, 0,
        "both digests cover the same spans the same way"
    );

    // Recomputing with nothing new writes no chunk rows and no new revision.
    let before = revision(&h.state.db, user).await;
    let mut tx = h.state.db.begin().await.unwrap();
    reconcile::recompute(&h.state, &mut tx, user).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(stored_chunks(&h.state.db, user).await, chunks);
    assert_eq!(stored_spans(&h.state.db, user).await, spans);
    assert_eq!(revision(&h.state.db, user).await, before);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn frozen_days_keep_their_chunks(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("chunk-frozen").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "orchard").await;
    let user = member_id(&h.state.db, "chunk-frozen").await;
    let today = chrono::Utc::now().timestamp_millis().div_euclid(DAY) * DAY;
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    send_events(
        &h,
        &device,
        (1..=8)
            .map(|day| day_activity(&mut events, today, day, project))
            .collect(),
    )
    .await;
    h.drain().await;
    let first = revision(&h.state.db, user).await;
    let before = total_seconds(&h, &member).await;
    let credit_before = credit_of(&h.state.db, user, first).await;
    let frozen_day = today - 8 * DAY;
    let chunks = stored_chunks(&h.state.db, user).await;

    // Retention run as if 29 days had passed: everything before two days ago is frozen, and its raw events go.
    let summary = retention::expire(&h.state, today + 29 * DAY).await.unwrap();
    assert_eq!(summary.events_deleted, 4, "the four days past the lookback");
    let later = revision(&h.state.db, user).await;
    assert!(later > first, "freezing is a new revision");
    let boundary = (today + 29 * DAY - 31 * DAY).div_euclid(DAY) * DAY;
    assert_eq!(boundary, frozen_day + 6 * DAY);

    assert_eq!(total_seconds(&h, &member).await, before, "{boundary}");
    assert_eq!(
        credit_of(&h.state.db, user, later).await,
        credit_before,
        "nothing was lost when the raw events went"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM credit_chunks WHERE user_id = $1 AND policy_id = 'strict-v1' AND day = $2
             AND from_revision = $3 AND to_revision IS NULL",
        )
        .bind(user)
        .bind(frozen_day + 22 * HOUR)
        .bind(first)
        .fetch_one(&h.state.db)
        .await
        .unwrap(),
        1,
        "the frozen day is carried forward by reference, not rewritten"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM credit_chunks WHERE user_id = $1 AND policy_id = 'strict-v1' AND to_revision = $2 AND day < $3",
        )
        .bind(user)
        .bind(later)
        .bind(boundary)
        .fetch_one(&h.state.db)
        .await
        .unwrap(),
        0,
        "no day before the boundary changed"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM credit_chunks WHERE user_id = $1 AND policy_id = 'strict-v1' AND from_revision = $2",
        )
        .bind(user)
        .bind(later)
        .fetch_one(&h.state.db)
        .await
        .unwrap(),
        0,
        "freezing wrote no chunk at all: the whole history was carried forward by reference"
    );
    assert_eq!(
        stored_chunks(&h.state.db, user).await,
        chunks,
        "and the ledger holds the same chunk versions it did before"
    );
}

#[sqlx::test(migrations = false)]
async fn the_migration_moves_existing_credit_without_changing_it(db: PgPool) {
    for migration in [
        include_str!("../../../migrations/0001_v3.sql"),
        include_str!("../../../migrations/0002_hackclub.sql"),
        include_str!("../../../migrations/0003_leaderboard_repo.sql"),
        include_str!("../../../migrations/0004_pairing.sql"),
        include_str!("../../../migrations/0005_recent_access_sources.sql"),
        include_str!("../../../migrations/0006_observation_provenance.sql"),
        include_str!("../../../migrations/0007_replay_inputs.sql"),
        include_str!("../../../migrations/0008_measurement_history.sql"),
        include_str!("../../../migrations/0009_display_name.sql"),
        include_str!("../../../migrations/0010_evidence_requests.sql"),
    ] {
        sqlx::raw_sql(migration).execute(&db).await.unwrap();
    }
    let user = Uuid::new_v4();
    let (orchard, ledger) = (Uuid::new_v4(), Uuid::new_v4());
    sqlx::query("INSERT INTO users (id, handle) VALUES ($1, 'before-chunks')")
        .bind(user)
        .execute(&db)
        .await
        .unwrap();
    for (id, name) in [(orchard, "orchard"), (ledger, "ledger")] {
        sqlx::query("INSERT INTO projects (id, user_id, name) VALUES ($1, $2, $3)")
            .bind(id)
            .bind(user)
            .bind(name)
            .execute(&db)
            .await
            .unwrap();
    }
    for revision in 1i64..=3 {
        sqlx::query(
            "INSERT INTO ledgers (user_id, policy_id, revision, policy_digest, engine_version, content_digest, ledger_digest, cutoff_ms, detail)
             VALUES ($1, 'strict-v1', $2, 'x', 'e', $3, 'd', 0, '{}')",
        )
        .bind(user)
        .bind(revision)
        .bind(vec![revision as u8])
        .execute(&db)
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO current_ledgers (user_id, policy_id, revision) VALUES ($1, 'strict-v1', 3)",
    )
    .bind(user)
    .execute(&db)
    .await
    .unwrap();
    let (d0, d1, d2) = (1_735_689_600_000_i64, 1_735_776_000_000, 1_735_862_400_000);
    // Revision 1 credits three days. Revision 2 adds a stretch on the middle day. Revision 3 drops the last one.
    let spans: Vec<(i64, Uuid, i64, i64, &str, &str)> = vec![
        (1, orchard, d0, d0 + M, "direct", "HUMAN_EDIT"),
        (
            1,
            orchard,
            d0 + 2 * M,
            d0 + 3 * M,
            "inferred",
            "IDLE_BOUNDARY",
        ),
        (1, ledger, d1, d1 + M, "direct", "HUMAN_EDIT"),
        (1, orchard, d2, d2 + 30_000, "direct", "HUMAN_EDIT"),
        (2, orchard, d0, d0 + M, "direct", "HUMAN_EDIT"),
        (
            2,
            orchard,
            d0 + 2 * M,
            d0 + 3 * M,
            "inferred",
            "IDLE_BOUNDARY",
        ),
        (2, ledger, d1, d1 + M, "direct", "HUMAN_EDIT"),
        (2, ledger, d1 + 10 * M, d1 + 11 * M, "direct", "HUMAN_EDIT"),
        (2, orchard, d2, d2 + 30_000, "direct", "HUMAN_EDIT"),
        (3, orchard, d0, d0 + M, "direct", "HUMAN_EDIT"),
        (
            3,
            orchard,
            d0 + 2 * M,
            d0 + 3 * M,
            "inferred",
            "IDLE_BOUNDARY",
        ),
        (3, ledger, d1, d1 + M, "direct", "HUMAN_EDIT"),
        (3, ledger, d1 + 10 * M, d1 + 11 * M, "direct", "HUMAN_EDIT"),
    ];
    for &(revision, project, start, end, kind, reason) in &spans {
        sqlx::query(
            "INSERT INTO credit_spans (user_id, policy_id, revision, project_id, span, kind, reason)
             VALUES ($1, 'strict-v1', $2, $3, int8range($4, $5), $6, $7)",
        )
        .bind(user)
        .bind(revision)
        .bind(project)
        .bind(start)
        .bind(end)
        .bind(kind)
        .bind(reason)
        .execute(&db)
        .await
        .unwrap();
    }
    let mut before: Vec<Vec<String>> = Vec::new();
    let mut totals: Vec<i64> = Vec::new();
    for revision in 1..=3 {
        before.push(credit_of(&db, user, revision).await);
        totals.push(credit_ms(&db, user, revision).await);
    }

    sqlx::raw_sql(include_str!("../../../migrations/0011_credit_chunks.sql"))
        .execute(&db)
        .await
        .unwrap();

    // Same rows and same totals per revision: nothing that counts credit notices the change.
    let mut after: Vec<Vec<String>> = Vec::new();
    let mut after_totals: Vec<i64> = Vec::new();
    for revision in 1..=3 {
        after.push(credit_of(&db, user, revision).await);
        after_totals.push(credit_ms(&db, user, revision).await);
    }
    assert_eq!(after, before);
    assert_eq!(after_totals, totals);
    assert_eq!(
        totals,
        vec![210_000, 270_000, 240_000],
        "the seeded figures"
    );
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM credit_spans WHERE user_id = $1",
            user
        )
        .await,
        13,
        "every span each revision used to copy is still readable"
    );

    // One chunk version per stretch of revisions where a day held the same credit, including the days that ended.
    let chunks: Vec<(i64, i64, Option<i64>)> = sqlx::query_as(
        "SELECT day, from_revision, to_revision FROM credit_chunks WHERE user_id = $1 AND policy_id = 'strict-v1'
         ORDER BY day, from_revision",
    )
    .bind(user)
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(
        chunks,
        vec![
            (d0, 1, None),
            (d1, 1, Some(2)),
            (d1, 2, None),
            (d2, 1, Some(3)),
        ],
        "the unchanged days carried over instead of being rewritten"
    );
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM credit_chunk_spans WHERE user_id = $1",
            user
        )
        .await,
        6,
        "six spans stored where thirteen rows used to sit"
    );
    // The day that ended is still there for the revisions that held it, and gone for the one that dropped it.
    assert_eq!(credit_of(&db, user, 2).await.len(), 5);
    assert_eq!(credit_of(&db, user, 3).await.len(), 4);
}
