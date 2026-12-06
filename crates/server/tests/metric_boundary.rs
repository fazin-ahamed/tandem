// SPDX-License-Identifier: AGPL-3.0-only
//! The metric-definition boundary (PRD v4 14.1; acceptance M46), the reserved delegation name (7.1, M69) and
//! the isolation of shadow figures from every route but its owner's (7.1 to 7.3, acceptance M47).
//!
//! A published figure is only addable while every instant in the range means the same thing. `policy_epochs` is
//! what makes that a fact rather than a hope: it is empty on a fresh database, so nothing refuses today, and a
//! row here is the approved act that changes the unit of time from one moment to the next.

mod common;

use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::collections::BTreeSet;
use tandem_server::{MIGRATOR, shadow};
use uuid::Uuid;

const PUBLISHED: &str = "strict-v1";
const PUBLISHED_METRIC: &str = "human_productive_time_estimate";
const RESERVED: &str = "human_directed_development_time_estimate";
const HOUR: i64 = 3_600_000;

/// Hours before now, in whole seconds. A negative `hours` is in the future. Seconds, because a request names
/// its window in RFC 3339 without milliseconds: an epoch boundary in the middle of a second would then fall
/// inside the window that was meant to start after it, which is a real rule, not a fixture's business.
fn ago(hours: i64) -> i64 {
    (chrono::Utc::now().timestamp_millis() - hours * HOUR) / 1000 * 1000
}

/// Approves one definition over [from, to). A null `to` leaves it open-ended.
async fn epoch(
    db: &PgPool,
    policy: &str,
    from: i64,
    to: Option<i64>,
    metric: &str,
    aggregable: bool,
) {
    sqlx::query(
        "INSERT INTO policy_epochs (id, policy_id, valid_from_ms, valid_to_ms, metric_definition,
             policy_digest, aggregable, approved_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, now())",
    )
    .bind(Uuid::new_v4())
    .bind(policy)
    .bind(from)
    .bind(to)
    .bind(metric)
    .bind(format!("digest-{metric}"))
    .bind(aggregable)
    .execute(db)
    .await
    .unwrap();
}

/// A member with twenty minutes of measured editing before `boundary` and twenty-five after it, plus an app
/// holding every scope and the member's own device key.
async fn built(db: &PgPool, handle: &str, boundary: i64) -> (Harness, Auth, Uuid, Auth, String) {
    // The wide budget costs nothing here and keeps the route sweep below from turning into a 429 test.
    let h = Harness::sweeping(db.clone());
    let member = h.sign_in(handle).await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "Orchard").await;
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    let batch = vec![
        events.typing(boundary - 100 * 60_000, 20 * M, project),
        events.typing(boundary + 20 * 60_000, 25 * M, project),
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
    (h, member, project, device, token)
}

fn window(from: i64, to: i64) -> String {
    format!("from={}&to={}", iso(from), iso(to))
}

/// Six hours on either side of `boundary`, which is where these tests put their epoch.
fn straddle(boundary: i64) -> String {
    window(boundary - 6 * HOUR, boundary + 6 * HOUR)
}

/// The published reads that answer with a figure over a range, and so are the ones a boundary can refuse.
fn range_reads(project: Uuid, boundary: i64) -> Vec<String> {
    let query = straddle(boundary);
    vec![
        format!("/api/v1/time?{query}"),
        format!("/api/v1/days?{query}"),
        format!("/api/v1/breakdown?{query}"),
        format!("/api/v1/projects/{project}/time?{query}"),
        format!("/api/v1/projects/{project}/days?{query}"),
        format!("/api/v1/projects/{project}/evidence?{query}"),
    ]
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_empty_epochs_table_refuses_nothing(db: PgPool) {
    let boundary = ago(6);
    let (h, member, project, _, _) = built(&db, "ada", boundary).await;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM policy_epochs")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(count, 0, "a fresh database has no boundaries");

    for path in range_reads(project, boundary) {
        let reply = h.get(&path, &member).await;
        assert_eq!(reply.status, 200, "{path}: {}", reply.body);
    }
    let time = h
        .get(&format!("/api/v1/time?{}", straddle(boundary)), &member)
        .await;
    assert_eq!(time.body["total_milliseconds"], 45 * M);
    assert_eq!(time.body["total_seconds"], 45 * M / 1000);
    assert_eq!(time.body["policy_id"], PUBLISHED);
    assert_eq!(time.body["metric_definition"], PUBLISHED_METRIC);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_range_that_straddles_a_definition_change_refuses(db: PgPool) {
    let boundary = ago(6);
    let (h, member, project, _, token) = built(&db, "ada", boundary).await;
    epoch(&db, PUBLISHED, 0, Some(boundary), PUBLISHED_METRIC, false).await;
    epoch(&db, PUBLISHED, boundary, None, RESERVED, false).await;

    for path in range_reads(project, boundary) {
        let reply = h.get(&path, &member).await;
        assert_eq!(
            (reply.status.as_u16(), reply.body["code"].clone()),
            (409, json!("metric_boundary")),
            "{path}: {:?}",
            reply.body
        );
        let detail = reply.body["detail"].as_str().unwrap_or_default();
        assert!(
            detail.contains(PUBLISHED_METRIC) && detail.contains(RESERVED),
            "the refusal has to name both units: {detail}"
        );
        // RFC 9457, so a client can branch on `code` and still render the document as a problem.
        assert_eq!(reply.body["status"], 409, "{detail}");
        assert_eq!(reply.body["type"], "about:blank");
        assert!(reply.body["title"].as_str().is_some_and(|t| !t.is_empty()));
    }

    // A program read refuses the same way, and so does pinning a figure across the boundary: a pin is a sum a
    // program will pay out of.
    let app = h
        .get(
            &format!("/api/v1/time?{}", straddle(boundary)),
            &bearer(&token),
        )
        .await;
    assert_eq!(app.body["code"], "metric_boundary", "{}", app.body);
    let pinned = h
        .post(
            "/api/v1/measurements",
            &bearer(&token),
            json!({"project_id": project, "from": iso(boundary - 6 * HOUR), "to": iso(boundary + 6 * HOUR)}),
        )
        .await;
    assert_eq!(
        (pinned.status.as_u16(), pinned.body["code"].clone()),
        (409, json!("metric_boundary")),
        "{}",
        pinned.body
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn each_side_of_a_boundary_still_answers(db: PgPool) {
    let boundary = ago(6);
    let (h, member, _, _, _) = built(&db, "ada", boundary).await;
    let whole = h
        .get(&format!("/api/v1/time?{}", straddle(boundary)), &member)
        .await;
    assert_eq!(whole.status, 200, "{}", whole.body);
    let total = whole.body["total_milliseconds"].as_i64().unwrap();

    epoch(&db, PUBLISHED, 0, Some(boundary), PUBLISHED_METRIC, false).await;
    epoch(&db, PUBLISHED, boundary, None, RESERVED, false).await;

    let first = h
        .get(
            &format!("/api/v1/time?{}", window(boundary - 6 * HOUR, boundary)),
            &member,
        )
        .await;
    let second = h
        .get(
            &format!("/api/v1/time?{}", window(boundary, boundary + 6 * HOUR)),
            &member,
        )
        .await;
    assert_eq!(first.status, 200, "{}", first.body);
    assert_eq!(second.status, 200, "{}", second.body);
    // Both halves are answerable on their own, and their milliseconds add to the whole. That is exactly the sum
    // the straddling range refuses to hand over as one number, so the refusal costs a client nothing but a call.
    assert_eq!(
        first.body["total_milliseconds"].as_i64().unwrap()
            + second.body["total_milliseconds"].as_i64().unwrap(),
        total
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_epoch_outside_the_range_changes_nothing(db: PgPool) {
    let boundary = ago(6);
    let (h, member, _, _, _) = built(&db, "ada", boundary).await;
    // A definition the organizer approved for a date this range never reaches, in the future and in the past.
    epoch(&db, PUBLISHED, ago(-240), None, RESERVED, false).await;
    let future = h
        .get(&format!("/api/v1/time?{}", straddle(boundary)), &member)
        .await;
    assert_eq!(future.status, 200, "{}", future.body);

    epoch(
        &db,
        PUBLISHED,
        boundary - 20 * HOUR,
        Some(boundary - 10 * HOUR),
        RESERVED,
        false,
    )
    .await;
    let past = h
        .get(&format!("/api/v1/time?{}", straddle(boundary)), &member)
        .await;
    assert_eq!(past.status, 200, "{}", past.body);
    assert_eq!(past.body["total_milliseconds"], 45 * M);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn only_an_explicit_negotiation_lets_a_sum_cross(db: PgPool) {
    let boundary = ago(6);
    let (h, member, _, _, _) = built(&db, "ada", boundary).await;
    epoch(&db, PUBLISHED, 0, Some(boundary), PUBLISHED_METRIC, false).await;
    epoch(&db, PUBLISHED, boundary, None, RESERVED, false).await;
    let path = format!("/api/v1/time?{}", straddle(boundary));
    assert_eq!(h.get(&path, &member).await.body["code"], "metric_boundary");

    // One negotiable epoch is not enough: the range touches both definitions, so both must agree to be added.
    sqlx::query("UPDATE policy_epochs SET aggregable = true WHERE valid_to_ms IS NOT NULL")
        .execute(&db)
        .await
        .unwrap();
    let half = h.get(&path, &member).await;
    assert_eq!(
        half.body["code"], "metric_boundary",
        "one negotiable epoch cannot authorize a cross-unit sum: {}",
        half.body
    );

    sqlx::query("UPDATE policy_epochs SET aggregable = true")
        .execute(&db)
        .await
        .unwrap();
    let both = h.get(&path, &member).await;
    assert_eq!(both.status, 200, "{}", both.body);
    assert_eq!(both.body["total_milliseconds"], 45 * M);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_epoch_records_a_decision_without_renaming_history(db: PgPool) {
    let boundary = ago(6);
    let (h, member, _, _, _) = built(&db, "ada", boundary).await;
    epoch(&db, PUBLISHED, 0, Some(boundary), PUBLISHED_METRIC, false).await;
    epoch(&db, PUBLISHED, boundary, None, RESERVED, false).await;

    // The half after the boundary sits wholly inside the reserved definition. It answers, and it answers with
    // the name of the ledger the figure was actually computed under: an epoch records that a definition changed
    // without quietly relabeling what the strict engine already decided.
    let later = h
        .get(
            &format!("/api/v1/time?{}", window(boundary, boundary + 6 * HOUR)),
            &member,
        )
        .await;
    assert_eq!(later.status, 200, "{}", later.body);
    assert_eq!(later.body["metric_definition"], PUBLISHED_METRIC);
    let text = later.body.to_string();
    assert!(
        !text.contains(RESERVED),
        "a read never speaks the reserved name: {text}"
    );

    // The reserved name exists only as an approved record, and the vocabulary stays closed: a definition nobody
    // approved is not storable at all.
    let names: Vec<String> =
        sqlx::query_scalar("SELECT metric_definition FROM policy_epochs ORDER BY valid_from_ms")
            .fetch_all(&db)
            .await
            .unwrap();
    assert_eq!(
        names,
        vec![PUBLISHED_METRIC.to_owned(), RESERVED.to_owned()]
    );
    let invented = sqlx::query(
        "INSERT INTO policy_epochs (id, policy_id, valid_from_ms, valid_to_ms, metric_definition,
             policy_digest, aggregable, approved_at)
         VALUES ($1, 'strict-v1', 0, NULL, 'whatever_we_decided_this_week', 'd', false, now())",
    )
    .bind(Uuid::new_v4())
    .execute(&db)
    .await;
    assert!(invented.is_err(), "an unapproved name must not be storable");
}

/// M69: a shadow figure carries the experimental name, and the reserved delegation name reaches nothing but an
/// approved epoch row.
#[sqlx::test(migrator = "MIGRATOR")]
async fn a_shadow_figure_names_itself_experimental(db: PgPool) {
    let boundary = ago(6);
    let (h, member, _, _, _) = built(&db, "ada", boundary).await;
    let experimental = h
        .get(
            &format!("/api/v1/experimental/time?{}", straddle(boundary)),
            &member,
        )
        .await;
    assert_eq!(experimental.status, 200, "{}", experimental.body);
    assert_eq!(
        experimental.body["learned"]["metric_definition"],
        shadow::METRIC_DEFINITION
    );
    assert_eq!(experimental.body["learned"]["policy_id"], shadow::POLICY_ID);
    assert_eq!(
        experimental.body["strict"]["metric_definition"], PUBLISHED_METRIC,
        "the strict side keeps the published name"
    );

    // Nothing the owner can read labels a shadow figure with the reserved name, and no stored shadow row does.
    let text = experimental.body.to_string();
    assert!(!text.contains(RESERVED), "{text}");
    let lanes: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT status FROM shadow_ledger_releases WHERE policy_id = $1",
    )
    .bind(shadow::POLICY_ID)
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(lanes.len(), 1, "one vocabulary of statuses: {lanes:?}");
    assert!(
        ["supported", "limited", "conflicting", "unavailable"].contains(&lanes[0].as_str()),
        "{lanes:?}"
    );
}

/// M47, statically: the tables that hold an experimental figure, and the tables that hold the research program's
/// own rows, are SQL in the modules that own them and nowhere else. A new route that joined one of them quietly
/// is what this catches; adding a module to these lists has to be a decision.
#[test]
fn private_tables_are_named_only_by_their_owning_modules() {
    let groups: &[(&str, &[&str], BTreeSet<&str>)] = &[
        (
            "the shadow ledger",
            &[
                "shadow_ledger_releases",
                "shadow_ledger_current",
                "weighted_credit_spans",
                "daily_weighted_totals",
                "objective_graphs",
                "objective_edges",
            ],
            BTreeSet::from(["shadow.rs", "accounts.rs"]),
        ),
        (
            "the research registry",
            &[
                "candidate_versions",
                "counterexamples",
                "evaluation_runs",
                "research_cycles",
                "research_scheduler",
                "release_pointers",
                "release_history",
                "source_capabilities",
            ],
            BTreeSet::from(["ops.rs"]),
        ),
    ];
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut scanned = Vec::new();
    for entry in std::fs::read_dir(src).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        let text = std::fs::read_to_string(&path).unwrap();
        // Prose that mentions a table proves nothing. Only the SQL between quotes runs against the database.
        let sql: String = text
            .split('"')
            .skip(1)
            .step_by(2)
            .filter(|chunk| {
                let head = chunk.trim_start().to_uppercase();
                head.starts_with("SELECT")
                    || head.starts_with("INSERT")
                    || head.starts_with("UPDATE")
                    || head.starts_with("DELETE")
                    || head.starts_with("WITH")
            })
            .collect::<Vec<&str>>()
            .join("\n");
        scanned.push((name, sql));
    }
    for (what, tables, allowed) in groups {
        let mut found = BTreeSet::new();
        let mut offenders = Vec::new();
        for (name, sql) in &scanned {
            if tables.iter().any(|t| sql.contains(t)) {
                found.insert(name.clone());
                if !allowed.contains(name.as_str()) {
                    offenders.push(name.clone());
                }
            }
        }
        assert!(
            offenders.is_empty(),
            "{what} is read in SQL by modules that do not own it: {offenders:?}"
        );
        assert_eq!(
            found,
            allowed
                .iter()
                .copied()
                .map(str::to_owned)
                .collect::<BTreeSet<_>>(),
            "{what} should still be named by its owners, and only by them: {found:?}"
        );
    }
}

/// M47, dynamically: every route the API advertises, read with each credential a program can hold. None of them
/// carries a shadow figure, and only the experimental route carries it at all, to its owner's session.
#[sqlx::test(migrator = "MIGRATOR")]
async fn no_other_route_carries_a_shadow_figure(db: PgPool) {
    let boundary = ago(6);
    let (h, member, project, device, token) = built(&db, "ada", boundary).await;
    let query = straddle(boundary);

    let doc = h
        .get("/api/v1/openapi.json", &Auth::default())
        .await
        .body
        .clone();
    let paths: Vec<String> = doc["paths"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, item)| item.get("get").is_some())
        .map(|(path, _)| path.clone())
        .collect();
    assert!(
        paths.len() > 25,
        "the document should list every route: {paths:?}"
    );

    // A long-lived stream, an OAuth redirect out of a request sweep, and the one route whose whole job is to
    // answer with a shadow figure, which is checked on its own below.
    let skip = [
        "/api/v1/stream",
        "/api/v1/oauth/authorize",
        "/api/v1/auth/hackclub/start",
        "/api/v1/auth/hackclub/callback",
        "/api/v1/experimental/time",
    ];
    let forbidden = [
        shadow::POLICY_ID,
        shadow::METRIC_DEFINITION,
        "weighted_credit_spans",
        "shadow_ledger",
        "daily_weighted_totals",
        "objective_graphs",
        "learned",
        "experimental",
        RESERVED,
        // The research program's own rows: what it found, what it queued, and whether an operator held it. These
        // belong to the operator page and to no member's or program's answer.
        "candidate_versions",
        "counterexamples",
        "evaluation_runs",
        "research_cycles",
        "research_scheduler",
        "release_pointers",
        "source_capabilities",
        "operator_hold",
    ];
    let is_shadow_trace = |body: &Value| {
        let text = body.to_string();
        forbidden
            .iter()
            .find(|needle| text.contains(**needle))
            .map(|found| (*found).to_owned())
    };

    // A pin, so the measurement routes have something to return.
    let pinned = h
        .post(
            "/api/v1/measurements",
            &bearer(&token),
            json!({"project_id": project, "from": iso(boundary - HOUR), "to": iso(boundary + HOUR)}),
        )
        .await;
    assert_eq!(pinned.status, 201, "{}", pinned.body);
    let measurement = pinned.body["id"].as_str().unwrap().to_owned();

    let mut answered = BTreeSet::new();
    let mut refused: std::collections::BTreeMap<String, String> = Default::default();
    for path in &paths {
        if skip.contains(&path.as_str()) {
            continue;
        }
        let operation = &doc["paths"][path]["get"];
        // The window these routes ask for, taken from their own declared parameters: a route that wants RFC
        // 3339 `from`/`to` gets one, a route that wants raw millisecond `edges` gets those, and a route that
        // wants neither is asked plainly. An unknown parameter is a 400, which would hide the route.
        let wants = |name: &str| {
            operation["parameters"]
                .as_array()
                .is_some_and(|ps| ps.iter().any(|p| p["name"] == name))
        };
        let extra = if wants("from") {
            query.clone()
        } else if wants("edges") {
            format!("edges={},{}", boundary - 6 * HOUR, boundary + 6 * HOUR)
        } else if wants("period") {
            // The board's week window is empty on a Monday, and an empty answer would prove nothing.
            "period=month".to_owned()
        } else {
            String::new()
        };
        let url = path
            .replace(
                "/measurements/{id}",
                &format!("/measurements/{measurement}"),
            )
            .replace("{id}", &project.to_string())
            .replace("{handle}", "ada")
            .replace("{key}", "unused");
        let url = if extra.is_empty() {
            url
        } else if url.contains('?') {
            format!("{url}&{extra}")
        } else {
            format!("{url}?{extra}")
        };
        // Every credential a caller can hold: an app with all the scopes, a device key, and the owner's session.
        // The owner's data export is the one response allowed to name the shadow tables, because it is their data.
        for (who, caller) in [
            ("app", bearer(&token)),
            ("device", device.clone()),
            ("member", member.clone()),
        ] {
            let reply = h.get(&url, &caller).await;
            if reply.status != 200 {
                refused.insert(
                    url.clone(),
                    format!("{} {}", reply.status.as_u16(), reply.body),
                );
                continue;
            }
            answered.insert(path.clone());
            if path.as_str() == "/api/v1/export" {
                continue;
            }
            if let Some(needle) = is_shadow_trace(&reply.body) {
                panic!("{path} answered {who} with {needle}: {}", reply.body);
            }
        }
    }

    // The routes that actually return time or credit, which the sweep must have reached to prove anything.
    for needed in [
        "/api/v1/time",
        "/api/v1/days",
        "/api/v1/breakdown",
        "/api/v1/projects/{id}/time",
        "/api/v1/projects/{id}/days",
        "/api/v1/projects/{id}/evidence",
        "/api/v1/projects/{id}/analytics",
        "/api/v1/overview",
        "/api/v1/timeline",
        "/api/v1/measurements",
        "/api/v1/measurements/{id}",
        "/api/v1/measurements/{id}/evidence",
        "/api/v1/leaderboard",
        "/api/v1/public/{handle}",
        "/api/v1/projects",
        "/api/v1/access-log",
    ] {
        assert!(
            answered.contains(needed),
            "{needed} answered to nobody, so the sweep proved nothing about it: {refused:?}"
        );
    }

    // The owner's export is the only place shadow rows travel, and the experimental route is the only path in
    // the document that reads them: it is session-only by declaration, not by accident.
    let experimental = &doc["paths"]["/api/v1/experimental/time"]["get"];
    assert_eq!(
        experimental["security"].as_array().map(|s| s
            .iter()
            .filter_map(|o| o.as_object().map(|m| m.keys().next().cloned()))
            .flatten()
            .collect::<Vec<_>>()),
        Some(vec!["session".to_owned()]),
        "{experimental}"
    );
    let export = h.get("/api/v1/export", &member).await;
    assert_eq!(export.status, 200, "{}", export.body);
    assert!(
        export.body["shadow_revisions"]
            .as_array()
            .is_some_and(|a| !a.is_empty()),
        "the owner's export carries the shadow ledger: {:?}",
        export
            .body
            .as_object()
            .map(|m| m.keys().cloned().collect::<Vec<_>>())
    );
    for (who, caller) in [("app", bearer(&token)), ("device", device.clone())] {
        let refused = h
            .get(&format!("/api/v1/experimental/time?{query}"), &caller)
            .await;
        assert_eq!(
            (refused.status.as_u16(), refused.body["code"].clone()),
            (403, json!("forbidden")),
            "the experimental route answered a {who}: {:?}",
            refused.body
        );
    }

    // The operator routes are the documented exception to the rule above, so they need their own check: their job
    // is to say which estimator versions are running, which means they name the shadow policy. What protects a
    // member is not the vocabulary there but the handle list, and an empty list - the default - refuses every
    // credential, including the owner's own session.
    for path in [
        "/api/v1/ops/health",
        "/api/v1/ops/coverage",
        "/api/v1/ops/research",
    ] {
        assert!(
            paths.iter().any(|listed| listed == path),
            "the document should list {path}: {paths:?}"
        );
        let operation = &doc["paths"][path]["get"];
        assert_eq!(
            operation["security"].as_array().map(|s| s
                .iter()
                .filter_map(|o| o.as_object().map(|m| m.keys().next().cloned()))
                .flatten()
                .collect::<Vec<_>>()),
            Some(vec!["session".to_owned()]),
            "{path}"
        );
        for (who, caller) in [
            ("app", bearer(&token)),
            ("device", device.clone()),
            ("member", member.clone()),
        ] {
            let refused = h.get(path, &caller).await;
            assert_eq!(
                (refused.status.as_u16(), refused.body["code"].clone()),
                (403, json!("forbidden")),
                "{path} answered a {who} on a deployment with no operators: {}",
                refused.body
            );
        }
    }

    // A second member's shadow revision exists and stays out of the first member's every answer, including the
    // leaderboard and a public profile, which is where someone else's figure would surface.
    let other = h.sign_in("bart").await;
    let (their_device, their_id) = h.pair(&other).await;
    let theirs = h.project(&their_device, "Harbor").await;
    let mut events = Events {
        device: their_id,
        sequence: 0,
    };
    let sent = h
        .post(
            "/api/v1/events/batch",
            &their_device,
            json!({"events": vec![events.typing(boundary + 600_000, 30 * M, theirs)]}),
        )
        .await;
    assert!(sent.status.is_success(), "{}", sent.body);
    h.drain().await;
    let joined = h
        .send(
            "PUT",
            "/api/v1/me/leaderboard",
            &other,
            json!({"joined": true}).to_string(),
        )
        .await;
    assert!(joined.status.is_success(), "{}", joined.body);
    let foreign: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM shadow_ledger_releases r JOIN users u ON u.id = r.user_id
         WHERE u.handle = 'bart'",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert!(
        foreign > 0,
        "the second member should have a shadow revision"
    );
    for path in [
        "/api/v1/leaderboard",
        "/api/v1/public/ada",
        "/api/v1/public/bart",
        "/api/v1/overview",
        "/api/v1/timeline",
    ] {
        for caller in [&member, &other, &bearer(&token)] {
            let reply = h.get(path, caller).await;
            if let Some(needle) = is_shadow_trace(&reply.body) {
                panic!(
                    "{path} leaked {needle} to a signed-in member: {}",
                    reply.body
                );
            }
        }
    }
}
