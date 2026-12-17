// SPDX-License-Identifier: AGPL-3.0-only

mod common;

use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use tandem_server::MIGRATOR;
use uuid::Uuid;

const M: i64 = 60_000;

fn window() -> String {
    let now = chrono::Utc::now();
    let iso =
        |t: chrono::DateTime<chrono::Utc>| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    format!(
        "from={}&to={}",
        iso(now - chrono::Duration::days(7)),
        iso(now + chrono::Duration::hours(1))
    )
}

async fn seconds(h: &Harness, member: &Auth, project: Option<Uuid>) -> i64 {
    let path = match project {
        Some(p) => format!("/api/v1/projects/{p}/time?{}", window()),
        None => format!("/api/v1/time?{}", window()),
    };
    let reply = h.get(&path, member).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    reply.body["total_milliseconds"].as_i64().unwrap()
}

struct World {
    h: Harness,
    member: Auth,
    device: Auth,
    a: Uuid,
    b: Uuid,
}

/// Three hours of work on `a`, in six separate half hour stretches, and one on `b`.
async fn world(db: PgPool, name: &str) -> World {
    let h = Harness::new(db);
    let member = h.sign_in(name).await;
    let (device, device_id) = h.pair(&member).await;
    let a = h.project(&device, "alpha").await;
    let b = h.project(&device, "beta").await;
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    let mut batch = Vec::new();
    for i in 0..6 {
        batch.push(events.typing(recent(400 - i * 60), 30 * M, a));
    }
    batch.push(events.typing(recent(20), 10 * M, b));
    let reply = h
        .post("/api/v1/events/batch", &device, json!({"events": batch}))
        .await;
    assert_eq!(reply.status, 202, "{}", reply.body);
    h.drain().await;
    World {
        h,
        member,
        device,
        a,
        b,
    }
}

fn body(w: &World, from_min: i64, to_min: i64) -> Value {
    json!({"from_project": w.a, "to_project": w.b, "from": iso(recent(from_min)), "to": iso(recent(to_min)), "reason": "wrong folder"})
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_move_hands_time_over_and_conserves_the_total(db: PgPool) {
    let w = world(db, "mover").await;
    let (total, a, b) = (
        seconds(&w.h, &w.member, None).await,
        seconds(&w.h, &w.member, Some(w.a)).await,
        seconds(&w.h, &w.member, Some(w.b)).await,
    );
    assert_eq!(a, 180 * M, "{a}");
    assert_eq!(b, 10 * M);
    assert_eq!(total, a + b);

    // Somewhere that cuts one stretch in two.
    let preview = w
        .h
        .post(
            "/api/v1/attribution-moves",
            &w.member,
            json!({"from_project": w.a, "to_project": w.b, "from": iso(recent(310)), "to": iso(recent(215)),
                   "dry_run": true}),
        )
        .await;
    assert_eq!(preview.status, 200, "{}", preview.body);
    assert_eq!(preview.body["dry_run"], true);
    assert_eq!(
        seconds(&w.h, &w.member, Some(w.a)).await,
        a,
        "a preview stores nothing"
    );
    let listed = w.h.get("/api/v1/attribution-moves", &w.member).await;
    assert_eq!(listed.body["moves"], json!([]));

    let made = w
        .h
        .post(
            "/api/v1/attribution-moves",
            &w.member,
            json!({"from_project": w.a, "to_project": w.b, "from": iso(recent(310)), "to": iso(recent(215)),
                   "reason": "wrong folder"}),
        )
        .await;
    assert_eq!(made.status, 201, "{}", made.body);
    let moved = made.body["moved_seconds"].as_i64().unwrap() * 1000;
    assert!(moved > 0 && moved <= 95 * M, "{moved}");
    assert_eq!(
        moved / 1000,
        preview.body["moved_seconds"],
        "the preview told the truth"
    );

    let (total2, a2, b2) = (
        seconds(&w.h, &w.member, None).await,
        seconds(&w.h, &w.member, Some(w.a)).await,
        seconds(&w.h, &w.member, Some(w.b)).await,
    );
    assert_eq!(total2, total, "total time is conserved");
    assert_eq!(a2, a - moved);
    assert_eq!(b2, b + moved);

    // The same figure however it is asked for, and never counted for two projects at once.
    let overlaps: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM credit_spans x JOIN credit_spans y
           ON x.user_id = y.user_id AND x.policy_id = y.policy_id AND x.revision = y.revision
          AND x.span && y.span AND (x.project_id, x.span) <> (y.project_id, y.span)",
    )
    .fetch_one(&w.h.state.db)
    .await
    .unwrap();
    assert_eq!(overlaps, 0);

    // Undo restores every millisecond, and the history keeps both facts.
    let id = made.body["id"].as_str().unwrap();
    let undone =
        w.h.post(
            &format!("/api/v1/attribution-moves/{id}/undo"),
            &w.member,
            json!({}),
        )
        .await;
    assert_eq!(undone.status, 200, "{}", undone.body);
    assert!(undone.body["undone_at"].is_string());
    assert_eq!(seconds(&w.h, &w.member, Some(w.a)).await, a);
    assert_eq!(seconds(&w.h, &w.member, Some(w.b)).await, b);
    let listed = w.h.get("/api/v1/attribution-moves", &w.member).await;
    assert_eq!(listed.body["moves"].as_array().unwrap().len(), 1);
    assert_eq!(listed.body["moves"][0]["reason"], "wrong folder");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_move_survives_new_events_and_a_second_move_cannot_duplicate_it(db: PgPool) {
    let w = world(db, "again").await;
    let total = seconds(&w.h, &w.member, None).await;
    let first =
        w.h.post("/api/v1/attribution-moves", &w.member, body(&w, 400, 340))
            .await;
    assert_eq!(first.status, 201, "{}", first.body);
    // A second range that reaches into the first, for the same two projects.
    let clash =
        w.h.post("/api/v1/attribution-moves", &w.member, body(&w, 360, 300))
            .await;
    assert_eq!(clash.status, 409);
    assert_eq!(clash.body["code"], "overlap", "{}", clash.body);
    // The same range in the other direction is the same clash.
    let mut back = body(&w, 400, 340);
    back["from_project"] = json!(w.b);
    back["to_project"] = json!(w.a);
    assert_eq!(
        w.h.post("/api/v1/attribution-moves", &w.member, back)
            .await
            .status,
        409
    );
    // More work arrives and the recount keeps the correction.
    let mut events = Events {
        device: sqlx::query_scalar("SELECT id FROM devices LIMIT 1")
            .fetch_one(&w.h.state.db)
            .await
            .unwrap(),
        sequence: 100,
    };
    let more = events.typing(recent(50), 5 * M, w.a);
    assert_eq!(
        w.h.post("/api/v1/events/batch", &w.device, json!({"events": [more]}))
            .await
            .status,
        202
    );
    w.h.drain().await;
    assert_eq!(seconds(&w.h, &w.member, None).await, total + 5 * M);
    let moved = first.body["moved_seconds"].as_i64().unwrap() * 1000;
    assert_eq!(
        seconds(&w.h, &w.member, Some(w.b)).await,
        10 * M + moved,
        "the correction held through the recount"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_pinned_figure_blocks_a_move_and_an_undo(db: PgPool) {
    let w = world(db, "pinner").await;
    let made =
        w.h.post("/api/v1/attribution-moves", &w.member, body(&w, 400, 340))
            .await;
    assert_eq!(made.status, 201, "{}", made.body);
    let pinned =
        w.h.post(
            "/api/v1/measurements",
            &w.member,
            json!({"project_id": w.b, "from": iso(recent(480)), "to": iso(recent(-1))}),
        )
        .await;
    assert_eq!(pinned.status, 201, "{}", pinned.body);
    let held = seconds(&w.h, &w.member, Some(w.b)).await;
    let refused =
        w.h.post("/api/v1/attribution-moves", &w.member, body(&w, 280, 220))
            .await;
    assert_eq!(refused.status, 409);
    assert_eq!(refused.body["code"], "pinned", "{}", refused.body);
    let id = made.body["id"].as_str().unwrap();
    let undo =
        w.h.post(
            &format!("/api/v1/attribution-moves/{id}/undo"),
            &w.member,
            json!({}),
        )
        .await;
    assert_eq!(undo.status, 409);
    assert_eq!(undo.body["code"], "pinned");
    assert_eq!(seconds(&w.h, &w.member, Some(w.b)).await, held);
    // The pinned record itself still reads what it read.
    let id = pinned.body["id"].as_str().unwrap();
    let again =
        w.h.get(&format!("/api/v1/measurements/{id}"), &w.member)
            .await;
    assert_eq!(again.status, 200, "{}", again.body);
    assert_eq!(again.body["total_seconds"], pinned.body["total_seconds"]);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn only_the_owner_signed_in_on_the_web_can_move_their_own_projects(db: PgPool) {
    let w = world(db, "guarded").await;
    let stranger = w.h.sign_in("stranger").await;
    let (theirs, _) = w.h.pair(&stranger).await;
    let foreign = w.h.project(&theirs, "not yours").await;
    let mut to_foreign = body(&w, 400, 340);
    to_foreign["to_project"] = json!(foreign);
    let denied =
        w.h.post("/api/v1/attribution-moves", &w.member, to_foreign)
            .await;
    assert_eq!(
        denied.status, 404,
        "a project of someone else looks like no project"
    );
    assert_eq!(
        w.h.post("/api/v1/attribution-moves", &w.device, body(&w, 400, 340))
            .await
            .status,
        403,
        "a device key can only send events"
    );
    assert_eq!(
        w.h.post(
            "/api/v1/attribution-moves",
            &Auth::default(),
            body(&w, 400, 340)
        )
        .await
        .status,
        401
    );
    let made =
        w.h.post("/api/v1/attribution-moves", &w.member, body(&w, 400, 340))
            .await;
    assert_eq!(made.status, 201);
    let id = made.body["id"].as_str().unwrap();
    assert_eq!(
        w.h.post(
            &format!("/api/v1/attribution-moves/{id}/undo"),
            &stranger,
            json!({})
        )
        .await
        .status,
        404
    );
    let list = w.h.get("/api/v1/attribution-moves", &stranger).await;
    assert_eq!(list.body["moves"], json!([]));
    for bad in [
        json!({"from_project": w.a, "to_project": w.a, "from": iso(recent(400)), "to": iso(recent(300))}),
        json!({"from_project": w.a, "to_project": w.b, "from": iso(recent(300)), "to": iso(recent(400))}),
        json!({"from_project": w.a, "to_project": w.b, "from": iso(recent(400)), "to": iso(recent(300)), "reason": "x".repeat(201)}),
    ] {
        assert_eq!(
            w.h.post("/api/v1/attribution-moves", &w.member, bad)
                .await
                .status,
            400
        );
    }
}

#[test]
fn applying_moves_never_changes_the_total_whatever_the_ranges() {
    use tandem_server::attribution::{Move, apply};
    use tandem_server::retention::Row;
    let (a, b, c) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
    let row = |project, start, end, weight_ppm| Row {
        project,
        start,
        end,
        kind: "human".into(),
        reason: "HUMAN_EDIT".into(),
        weight_ppm,
    };
    let full = 1_000_000;
    let mut seed = 12345_u64;
    let mut next = move |n: u64| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) % n
    };
    for _ in 0..500 {
        let mut spans = Vec::new();
        let mut at = 0;
        for _ in 0..(1 + next(8)) {
            at += next(5000) as i64;
            let len = 1 + next(20_000) as i64;
            spans.push(row([a, b, c][next(3) as usize], at, at + len, full));
            at += len;
        }
        let total = |spans: &[Row]| spans.iter().map(|s| s.end - s.start).sum::<i64>();
        let before = total(&spans);
        let mut moves = Vec::new();
        for _ in 0..next(4) {
            let from = next(60_000) as i64;
            moves.push(Move {
                from_project: [a, b, c][next(3) as usize],
                to_project: [a, b, c][next(3) as usize],
                from_ms: from,
                to_ms: from + 1 + next(30_000) as i64,
            });
        }
        moves.retain(|m| m.from_project != m.to_project);
        apply(&mut spans, &moves);
        assert_eq!(total(&spans), before, "{moves:?}");
        spans.sort_by_key(|s| s.start);
        for pair in spans.windows(2) {
            assert!(pair[0].end <= pair[1].start, "no moment is counted twice");
        }
        assert!(spans.iter().all(|s| s.end > s.start));
    }
}
