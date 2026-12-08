// SPDX-License-Identifier: AGPL-3.0-only
//! The owner-only experimental comparison (PRD v4 7.1, 13.2; acceptance M22, M42, M47).
//!
//! One route, reachable only from the member's own session, that puts the counted figure and the shadow
//! estimate next to each other without letting the second one borrow the first one's authority.

mod common;

use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use tandem_server::{AppState, Config, MIGRATOR, app, shadow};
use uuid::Uuid;

const HOUR: i64 = 3_600_000;

/// A member, their device, one project and forty-five minutes of measured editing across two UTC days.
struct Scene {
    h: Harness,
    member: Auth,
    now: i64,
    project: Uuid,
    device: Auth,
    device_id: Uuid,
    token: String,
}

async fn built(db: &PgPool, handle: &str) -> Scene {
    let h = Harness::new(db.clone());
    let member = h.sign_in(handle).await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "Orchard").await;
    let now = chrono::Utc::now().timestamp_millis();
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    let batch = vec![
        events.typing(now - 30 * HOUR, 20 * M, project),
        events.typing(now - 2 * HOUR, 25 * M, project),
    ];
    let sent = h
        .post("/api/v1/events/batch", &device, json!({"events": batch}))
        .await;
    assert!(sent.status.is_success(), "{}", sent.body);
    h.drain().await;
    let token = authorize(
        &h,
        &member,
        "profile:read projects:read time:read measurements:create analytics:read evidence:read",
        None,
    )
    .await;
    Scene {
        h,
        member,
        now,
        project,
        device,
        device_id,
        token,
    }
}

fn window(from: i64, to: i64) -> String {
    format!("from={}&to={}", iso(from), iso(to))
}

fn query(now: i64) -> String {
    window(now - 48 * HOUR, now + HOUR)
}

async fn experimental(h: &Harness, caller: &Auth, now: i64, project: Option<Uuid>) -> Reply {
    let scope = match project {
        Some(p) => format!("&project={p}"),
        None => String::new(),
    };
    h.get(
        &format!("/api/v1/experimental/time?{}{scope}", query(now)),
        caller,
    )
    .await
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn both_figures_answer_side_by_side(db: PgPool) {
    let s = built(&db, "ada").await;
    let (h, member, now, project) = (&s.h, &s.member, s.now, s.project);
    let reply = experimental(h, member, now, None).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    let body = &reply.body;

    // The label travels with the numbers, so a figure cannot be shown without it.
    assert_eq!(body["label"], "experimental");
    assert_eq!(body["official"], false);
    assert_eq!(body["usable_for_programs"], false);
    let notice = body["notice"].as_str().unwrap_or_default();
    for phrase in [
        "not Tandem's official metric",
        "no program may be paid from it",
    ] {
        assert!(notice.contains(phrase), "{phrase} missing from: {notice}");
    }

    // The counted side is the published response, byte for byte: the comparison cannot drift from `/time`.
    let published = h
        .get(&format!("/api/v1/time?{}", query(now)), &member)
        .await;
    assert_eq!(published.status, 200, "{}", published.body);
    assert_eq!(body["strict"], published.body, "same figure, same fields");
    assert_eq!(body["from"], published.body["from"]);
    assert_eq!(body["to"], published.body["to"]);
    assert_eq!(body["strict"]["policy_id"], "strict-v1");
    assert_eq!(
        body["strict"]["metric_definition"],
        "human_productive_time_estimate"
    );

    // The estimate says it is uncalibrated, starts from the counted time and adds its parts up.
    let estimate = &body["estimate"];
    let ms = |key: &str| {
        estimate[key]
            .as_i64()
            .unwrap_or_else(|| panic!("{key}: {estimate}"))
    };
    assert_eq!(estimate["method"], "prior-v1");
    assert_eq!(estimate["calibrated"], false);
    assert_eq!(ms("counted_milliseconds"), 45 * M);
    assert_eq!(
        ms("human_milliseconds"),
        ms("counted_milliseconds") + ms("quiet_milliseconds")
    );
    assert_eq!(
        ms("total_milliseconds"),
        ms("human_milliseconds") + ms("delegated_milliseconds")
    );

    let learned = &body["learned"];
    assert_eq!(learned["policy_id"], shadow::POLICY_ID);
    assert_eq!(learned["metric_definition"], shadow::METRIC_DEFINITION);
    assert_eq!(learned["total_milliseconds"], 45 * M);
    assert_eq!(learned["human_milliseconds"], 45 * M);
    assert_eq!(learned["delegated_milliseconds"], 0);
    // The two lanes partition the credit, and the credit cannot exceed the mass it was taken from.
    assert_eq!(
        learned["human_milliseconds"].as_i64().unwrap()
            + learned["delegated_milliseconds"].as_i64().unwrap(),
        learned["total_milliseconds"].as_i64().unwrap()
    );
    assert!(
        learned["total_milliseconds"].as_i64().unwrap()
            <= learned["owned_milliseconds"].as_i64().unwrap()
    );
    assert!((0..=1_000_000).contains(&learned["credited_ppm"].as_i64().unwrap()));
    assert!(
        ["supported", "limited", "conflicting", "unavailable"]
            .contains(&learned["status"].as_str().unwrap()),
        "{}",
        learned["status"]
    );
    assert!(learned["revision"].as_str().unwrap().starts_with("rev_"));
    assert!(learned["as_of"].as_str().is_some());
    assert!(
        (0..=1000).contains(&learned["graph_confidence_pm"].as_i64().unwrap_or(0)),
        "the graph confidence stays bounded: {}",
        learned["graph_confidence_pm"]
    );

    // M42, stated plainly: the only release that exists is the fallback, and the answer says so.
    assert_eq!(
        learned["release"]["release_digest"],
        shadow::BASELINE_RELEASE
    );
    assert_eq!(learned["release"]["learned_model"], false);
    assert_eq!(learned["release"]["fallback_reason"], "no_release");
    for part in [
        "engine_digest",
        "feature_digest",
        "model_digest",
        "calibration_digest",
        "policy_digest",
    ] {
        assert_eq!(
            learned["release"][part].as_str().map(str::len),
            Some(64),
            "{part} is a full digest"
        );
    }

    // The same window on the evidence read carries the same exact figure, so a client comparing the two sides is
    // comparing milliseconds and not two roundings of the same number.
    let evidence = h
        .get(
            &format!("/api/v1/projects/{project}/evidence?{}", query(now)),
            &member,
        )
        .await;
    assert_eq!(evidence.status, 200, "{}", evidence.body);
    assert_eq!(
        evidence.body["total_milliseconds"], body["strict"]["total_milliseconds"],
        "the evidence read and the hours read agree to the millisecond"
    );
    let credited: i64 = evidence.body["credit"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["milliseconds"].as_i64().unwrap())
        .sum();
    assert_eq!(credited, 45 * M, "the reasons add back up without flooring");

    // By construction, not by measurement: the baseline applies the strict table, so the shadow figure equals the
    // counted one until a trained and approved release decides differently.
    assert_eq!(
        learned["total_milliseconds"],
        body["strict"]["total_milliseconds"]
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_project_narrows_both_sides(db: PgPool) {
    let s = built(&db, "ada").await;
    let (h, member, now, project) = (&s.h, &s.member, s.now, s.project);
    // A second project with its own time, so the filter has something to leave out.
    let other = h.project(&s.device, "Harbor").await;
    let mut events = Events {
        device: s.device_id,
        sequence: 10,
    };
    let sent = h
        .post(
            "/api/v1/events/batch",
            &s.device,
            json!({"events": vec![events.typing(now - 3 * HOUR, 12 * M, other)]}),
        )
        .await;
    assert!(sent.status.is_success(), "{}", sent.body);
    h.drain().await;

    let filtered = experimental(h, member, now, Some(project)).await;
    assert_eq!(filtered.status, 200, "{}", filtered.body);
    assert_eq!(filtered.body["project_id"], json!(project));
    assert_eq!(filtered.body["strict"]["project_id"], json!(project));
    assert_eq!(
        filtered.body["strict"]["total_milliseconds"],
        45 * M,
        "the project filter keeps the counted figure"
    );
    assert_eq!(filtered.body["learned"]["total_milliseconds"], 45 * M);
    // The unfiltered read of one project's worth of activity cannot be smaller.
    let all = experimental(h, member, now, None).await;
    assert_eq!(all.body["project_id"], Value::Null);
    assert_eq!(
        all.body["learned"]["total_milliseconds"].as_i64().unwrap(),
        filtered.body["learned"]["total_milliseconds"]
            .as_i64()
            .unwrap()
            + 12 * M,
        "the shadow figure is the one that moved, and it moved by exactly the other project's time"
    );
    assert_eq!(
        all.body["strict"]["total_milliseconds"].as_i64().unwrap(),
        filtered.body["strict"]["total_milliseconds"]
            .as_i64()
            .unwrap()
            + 12 * M
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn someone_elses_project_has_no_experimental_answer(db: PgPool) {
    let s = built(&db, "ada").await;
    let (h, now, project) = (&s.h, s.now, s.project);
    let other = h.sign_in("bart").await;
    let reply = experimental(h, &other, now, Some(project)).await;
    assert_eq!(
        (reply.status.as_u16(), reply.body["code"].clone()),
        (404, json!("not_found")),
        "{}",
        reply.body
    );
    // An app asking for the route at all is refused before any project is looked up.
    let as_app = h
        .get(
            &format!("/api/v1/experimental/time?{}", query(now)),
            &bearer(&s.token),
        )
        .await;
    assert_eq!(
        (as_app.status.as_u16(), as_app.body["code"].clone()),
        (403, json!("forbidden")),
        "{}",
        as_app.body
    );
    let anonymous = h
        .get(
            &format!("/api/v1/experimental/time?{}", query(now)),
            &Auth::default(),
        )
        .await;
    assert_eq!(anonymous.status, 401, "{}", anonymous.body);
}

/// The card on the project page hides when there is nothing to show, which is what a member with no shadow
/// revision gets back: a counted figure and a null learned one, never a zero pretending to be an estimate.
#[sqlx::test(migrator = "MIGRATOR")]
async fn a_member_without_a_shadow_revision_has_no_learned_figure(db: PgPool) {
    let s = built(&db, "ada").await;
    let (h, member, now, project) = (&s.h, &s.member, s.now, s.project);
    let user: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE handle = $1")
        .bind("ada")
        .fetch_one(&db)
        .await
        .unwrap();
    // The tables are the member's own, so removing them is what a member with no pass yet looks like.
    sqlx::query("DELETE FROM shadow_ledger_releases WHERE user_id = $1")
        .bind(user)
        .execute(&db)
        .await
        .unwrap();
    let rows: i64 =
        sqlx::query_scalar("SELECT count(*) FROM weighted_credit_spans WHERE user_id = $1")
            .bind(user)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(rows, 0, "the spans cascade with the revision");

    let reply = experimental(h, member, now, Some(project)).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(reply.body["learned"], Value::Null, "{}", reply.body);
    assert_eq!(reply.body["strict"]["total_milliseconds"], 45 * M);
    assert_eq!(reply.body["label"], "experimental");
}

/// The stored experiment costs far more than the count, so it waits until its owner looks.
#[sqlx::test(migrator = "MIGRATOR")]
async fn the_stored_experiment_is_computed_once_its_owner_looks(db: PgPool) {
    let mut config = Config::new(ORIGIN, tandem_engine::Policy::strict()).unwrap();
    config.experiments_idle_after = Some(std::time::Duration::from_secs(86_400));
    let state = AppState::new(db.clone(), config);
    let h = Harness {
        app: app(state.clone()),
        state,
    };
    let member = h.sign_in("ada").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "Orchard").await;
    let now = chrono::Utc::now().timestamp_millis();
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    let sent = h
        .post(
            "/api/v1/events/batch",
            &device,
            json!({"events": [events.typing(now - HOUR, 20 * M, project)]}),
        )
        .await;
    assert!(sent.status.is_success(), "{}", sent.body);
    h.drain().await;
    let stored = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM shadow_ledger_releases")
            .fetch_one(&db)
            .await
            .unwrap()
    };
    assert_eq!(stored().await, 0, "nobody has looked");

    let first = experimental(&h, &member, now, None).await;
    assert_eq!(first.body["learned"], Value::Null, "{}", first.body);
    h.drain().await;
    assert_eq!(stored().await, 1);
    let second = experimental(&h, &member, now, None).await;
    assert_ne!(second.body["learned"], Value::Null, "{}", second.body);
}

/// A range that straddles an approved definition change refuses on this route too, because its counted side is
/// the published read and a mixed number is not answerable here either.
#[sqlx::test(migrator = "MIGRATOR")]
async fn the_experimental_route_refuses_a_straddling_range(db: PgPool) {
    let s = built(&db, "ada").await;
    let (h, member, now, project) = (&s.h, &s.member, s.now, s.project);
    // Whole seconds, because a request names its window without milliseconds: a boundary inside a second would
    // then fall in the middle of the window that was meant to start after it.
    let boundary = (now - 20 * HOUR) / 1000 * 1000;
    sqlx::query(
        "INSERT INTO policy_epochs (id, policy_id, valid_from_ms, valid_to_ms, metric_definition,
             policy_digest, aggregable, approved_at)
         VALUES ($1, 'strict-v1', 0, $2, 'human_productive_time_estimate', 'd', false, now()),
                ($3, 'strict-v1', $2, NULL, 'human_directed_development_time_estimate', 'd', false, now())",
    )
    .bind(Uuid::new_v4())
    .bind(boundary)
    .bind(Uuid::new_v4())
    .execute(&db)
    .await
    .unwrap();

    let reply = experimental(h, member, now, Some(project)).await;
    assert_eq!(
        (reply.status.as_u16(), reply.body["code"].clone()),
        (409, json!("metric_boundary")),
        "{}",
        reply.body
    );
    // A range wholly inside one definition still answers, and answers with both figures.
    let side = h
        .get(
            &format!("/api/v1/experimental/time?{}", window(boundary, now + HOUR)),
            member,
        )
        .await;
    assert_eq!(side.status, 200, "{}", side.body);
    assert_eq!(side.body["learned"]["total_milliseconds"], 25 * M);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_window_too_wide_or_backwards_is_refused(db: PgPool) {
    let s = built(&db, "ada").await;
    let (h, member, now) = (&s.h, &s.member, s.now);
    for (from, to, code) in [
        (now, now - HOUR, "invalid_request"),
        (now - 500 * 24 * HOUR, now, "invalid_request"),
    ] {
        let reply = h
            .get(
                &format!("/api/v1/experimental/time?{}", window(from, to)),
                member,
            )
            .await;
        assert_eq!(reply.body["code"], code, "{}", reply.body);
    }
    // An unknown parameter is refused rather than ignored, so a typo cannot quietly widen a read, and a
    // project that is not a uuid is a bad request rather than a 500.
    for (suffix, expected) in [
        ("&projekt=x", "projekt"),
        ("&project=not-a-uuid", "project"),
    ] {
        let typo = h
            .get(
                &format!("/api/v1/experimental/time?{}{suffix}", query(now)),
                member,
            )
            .await;
        assert_eq!(typo.status, 400, "{suffix}: {}", typo.body);
        assert!(
            typo.body.to_string().contains(expected),
            "{suffix} was refused for the wrong reason: {}",
            typo.body
        );
    }
}
