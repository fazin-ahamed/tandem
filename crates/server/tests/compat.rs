// SPDX-License-Identifier: AGPL-3.0-only
//! Reading through the WakaTime-compatible URLs. Every figure comes from the published ledger, so a plugin's own
//! dashboard, this read API and Tandem's native routes say the same thing about the same days.

mod common;

use base64::Engine;
use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use tandem_server::MIGRATOR;
use uuid::Uuid;

const DAY: i64 = 86_400_000;
const AGENT: &str = "wakatime/v1.90.0 (linux) go1.22 vscode/1.99.0 vscode-wakatime/25.0.0";

fn basic(api_key: &str) -> String {
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(api_key)
    )
}

/// Midnight of the UTC day `days_ago` back, plus an hour: always past, and inside one whole day.
fn midday(days_ago: i64) -> i64 {
    let today = chrono::Utc::now().timestamp_millis().div_euclid(DAY) * DAY;
    (today - days_ago * DAY + 3_600_000) / 1000
}

fn date(days_ago: i64) -> String {
    let at = chrono::Utc::now().timestamp_millis().div_euclid(DAY) * DAY - days_ago * DAY;
    chrono::DateTime::from_timestamp_millis(at)
        .unwrap()
        .format("%Y-%m-%d")
        .to_string()
}

async fn read(h: &Harness, auth: &str, path: &str) -> Reply {
    h.send_with(
        "GET",
        path,
        &Auth::default(),
        String::new(),
        &[("authorization", auth)],
    )
    .await
}

/// A member and their key's `Authorization` value, with heartbeats already sent: `(seconds, project)` pairs.
async fn keyed(h: &Harness, handle: &str, beats: &[(i64, &str)]) -> (Auth, String) {
    let member = h.sign_in(handle).await;
    let key = h
        .post(
            "/api/v1/devices/wakatime-keys",
            &member,
            json!({"label": "Editors"}),
        )
        .await;
    assert_eq!(key.status, 201, "{}", key.body);
    let auth = basic(key.body["api_key"].as_str().unwrap());
    let body: Vec<Value> = beats
        .iter()
        .map(|(at, project)| {
            json!({"time": at, "project": project, "entity": "/home/me/secret.rs", "type": "file",
                   "branch": "private-branch", "language": "Rust", "is_write": true})
        })
        .collect();
    let sent = h
        .send_with(
            "POST",
            "/api/compat/wakatime/v1/users/current/heartbeats.bulk",
            &Auth::default(),
            Value::Array(body).to_string(),
            &[("authorization", &auth), ("user-agent", AGENT)],
        )
        .await;
    assert!(sent.status.is_success(), "{}", sent.body);
    (member, auth)
}

fn seconds_of(day: &Value) -> i64 {
    day["projects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["total_seconds"].as_i64().unwrap())
        .sum()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_read_answers_with_the_published_ledger(db: PgPool) {
    let h = Harness::new(db);
    // Three beats a minute apart on one project, two on another: 120 s and 60 s of heartbeat gaps each day.
    let beats: Vec<(i64, &str)> = [3, 2, 1]
        .into_iter()
        .flat_map(|d| {
            [
                (midday(d), "orchard"),
                (midday(d) + 60, "orchard"),
                (midday(d) + 120, "orchard"),
                (midday(d) + 600, "ledger"),
                (midday(d) + 660, "ledger"),
            ]
        })
        .collect();
    let (member, auth) = keyed(&h, "reader-one", &beats).await;
    h.drain().await;
    let (from, to) = (date(3), date(1));

    let who = read(&h, &auth, "/api/compat/wakatime/v1/users/current").await;
    assert_eq!(who.status, 200, "{}", who.body);
    assert_eq!(who.body["data"]["username"], "reader-one");
    assert_eq!(who.body["data"]["displayName"], "reader-one");
    assert_eq!(who.body["data"]["email"], Value::Null);
    assert!(Uuid::parse_str(who.body["data"]["id"].as_str().unwrap()).is_ok());

    let summaries = read(
        &h,
        &auth,
        &format!("/api/compat/wakatime/v1/users/current/summaries?from={from}&to={to}"),
    )
    .await;
    assert_eq!(summaries.status, 200, "{}", summaries.body);
    let days = summaries.body["data"].as_array().unwrap();
    let dates: Vec<&str> = days.iter().map(|d| d["time"].as_str().unwrap()).collect();
    assert_eq!(
        dates,
        [
            format!("{from}T00:00:00Z"),
            format!("{}T00:00:00Z", date(2)),
            format!("{to}T00:00:00Z")
        ]
    );
    for day in days {
        let names: Vec<&str> = day["projects"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["ledger", "orchard"], "{day}");
        let share: f64 = day["projects"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["percent"].as_f64().unwrap())
            .sum();
        assert!(share > 99.9 && share < 100.1, "{day}");
        assert_eq!(seconds_of(day), 180, "{day}");
        // Tandem keeps no file paths, branches or dependency lists, and a compat read invents none. The editor and
        // language split lives on the native breakdown route, which needs a session.
        for absent in [
            "branches",
            "dependencies",
            "machines",
            "categories",
            "languages",
        ] {
            assert_eq!(day[absent], json!([]), "{day}");
        }
        assert_eq!(day["editors"], json!([]), "{day}");
    }

    let projects = read(
        &h,
        &auth,
        &format!("/api/compat/wakatime/v1/users/current/projects?start={from}&end={to}"),
    )
    .await;
    assert_eq!(projects.status, 200, "{}", projects.body);
    assert_eq!(projects.body["start"], from);
    assert_eq!(projects.body["end"], to);
    let rows = projects.body["data"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["name"], "orchard");
    assert_eq!(rows[0]["total_seconds"], 360);
    assert_eq!(rows[1]["name"], "ledger");
    assert_eq!(rows[1]["total_seconds"], 180);
    assert_eq!(rows[0]["percent"], 66.67);

    let stats = read(
        &h,
        &auth,
        &format!("/api/compat/wakatime/v1/users/current/stats/projects?start={from}&end={to}"),
    )
    .await;
    assert_eq!(stats.status, 200, "{}", stats.body);
    let data = &stats.body["data"];
    assert_eq!(data["range"], "3 days");
    assert_eq!(data["grand_total_seconds"], summaries.body["total_seconds"]);
    assert_eq!(data["grand_total_seconds"], 540);
    assert_eq!(data["total_seconds"], 540);
    assert_eq!(data["daily_average"], 180);
    assert_eq!(data["best_day"]["date"], to);
    assert_eq!(data["best_day"]["total_seconds"], 180);
    let listed = data["projects"].as_array().unwrap();
    assert_eq!(listed[0]["key"], listed[0]["name"]);
    assert_eq!(listed[0]["total_seconds"], 360);

    // The same days read the native way: one ledger, not two answers.
    let native = h
        .get(
            &format!(
                "/api/v1/time?from={from}T00:00:00Z&to={}T00:00:00Z",
                date(0)
            ),
            &member,
        )
        .await;
    assert_eq!(native.status, 200, "{}", native.body);
    let ledger = native.body["total_seconds"].as_i64().unwrap();
    let counted = summaries.body["total_seconds"].as_i64().unwrap();
    assert!(
        ledger >= counted && ledger - counted <= 3,
        "native {ledger} vs compat {counted}"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_window_without_time_reads_as_zero(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("reader-two").await;
    let key = h
        .post(
            "/api/v1/devices/wakatime-keys",
            &member,
            json!({"label": "Editors"}),
        )
        .await;
    let auth = basic(key.body["api_key"].as_str().unwrap());
    let summaries = read(&h, &auth, "/api/compat/wakatime/v1/users/current/summaries").await;
    assert_eq!(summaries.status, 200, "{}", summaries.body);
    assert_eq!(summaries.body["data"], json!([]));
    assert_eq!(summaries.body["total_seconds"], 0);
    let stats = read(
        &h,
        &auth,
        "/api/compat/wakatime/v1/users/current/stats/projects",
    )
    .await;
    assert_eq!(stats.body["data"]["best_day"], Value::Null);
    assert_eq!(stats.body["data"]["daily_average"], 0);
    assert_eq!(stats.body["data"]["grand_total_seconds"], 0);
    assert_eq!(stats.body["data"]["range"], "7 days");
    let projects = read(&h, &auth, "/api/compat/wakatime/v1/users/current/projects").await;
    assert_eq!(projects.body["data"], json!([]));
    assert_eq!(projects.body["start"], date(6));
    assert_eq!(projects.body["end"], date(0));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_key_reads_only_its_own_member_and_bad_ranges_are_refused(db: PgPool) {
    let h = Harness::new(db);
    let (_, mine) = keyed(
        &h,
        "reader-three",
        &[(midday(1), "orchard"), (midday(1) + 60, "orchard")],
    )
    .await;
    let (_, theirs) = keyed(
        &h,
        "reader-four",
        &[(midday(1), "harbor"), (midday(1) + 60, "harbor")],
    )
    .await;
    h.drain().await;

    let own = read(&h, &mine, "/api/compat/wakatime/v1/users/current/projects").await;
    assert_eq!(own.body["data"].as_array().unwrap().len(), 1);
    assert_eq!(own.body["data"][0]["name"], "orchard");
    assert!(!own.body.to_string().contains("harbor"), "{}", own.body);
    let empty = read(
        &h,
        &theirs,
        "/api/compat/wakatime/v1/users/current/summaries",
    )
    .await;
    assert_eq!(empty.body["data"].as_array().unwrap().len(), 1);
    assert_eq!(empty.body["data"][0]["projects"][0]["name"], "harbor");

    // A native device token is not a WakaTime key, even though both are UUID-shaped secrets.
    let member = h.sign_in("reader-five").await;
    let (device, _) = h.pair(&member).await;
    let wrong = h
        .send_with(
            "GET",
            "/api/compat/wakatime/v1/users/current/projects",
            &Auth::default(),
            String::new(),
            &[(
                "authorization",
                &format!("Bearer {}", device.bearer.unwrap()),
            )],
        )
        .await;
    assert_eq!(wrong.status, 401, "{}", wrong.body);
    let forged = basic(&Uuid::new_v4().to_string());
    let nobody = read(&h, &forged, "/api/compat/wakatime/v1/users/current").await;
    assert_eq!(nobody.status, 401, "{}", nobody.body);

    let reversed = read(
        &h,
        &mine,
        "/api/compat/wakatime/v1/users/current/summaries?from=2026-12-05&to=2026-12-01",
    )
    .await;
    assert_eq!(reversed.status, 400, "{}", reversed.body);
    let vague = read(
        &h,
        &mine,
        "/api/compat/wakatime/v1/users/current/summaries?from=last+tuesday",
    )
    .await;
    assert_eq!(vague.status, 400, "{}", vague.body);
    let long = read(
        &h,
        &mine,
        "/api/compat/wakatime/v1/users/current/summaries?from=1990-01-01&to=2020-01-01",
    )
    .await;
    assert_eq!(long.status, 400, "{}", long.body);
    assert!(
        long.body["detail"].as_str().unwrap().contains("400 days"),
        "{}",
        long.body
    );
    let other = read(
        &h,
        &mine,
        "/api/compat/wakatime/v1/users/current/stats/languages",
    )
    .await;
    assert_eq!(other.status, 400, "{}", other.body);
    assert!(
        other.body["detail"].as_str().unwrap().contains("projects"),
        "{}",
        other.body
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn one_project_can_be_read_alone(db: PgPool) {
    let h = Harness::new(db);
    let beats = [
        (midday(1), "orchard"),
        (midday(1) + 60, "orchard"),
        (midday(1) + 600, "ledger"),
        (midday(1) + 660, "ledger"),
    ];
    let (_, auth) = keyed(&h, "reader-six", &beats).await;
    h.drain().await;
    let one = read(
        &h,
        &auth,
        "/api/compat/wakatime/v1/users/current/summaries?project=Orchard",
    )
    .await;
    assert_eq!(one.status, 200, "{}", one.body);
    let first = &one.body["data"][0];
    assert_eq!(
        first["projects"].as_array().unwrap().len(),
        1,
        "{}",
        one.body
    );
    assert_eq!(first["projects"][0]["name"], "orchard");
    assert_eq!(first["projects"][0]["percent"], 100.0);
    let whole = read(&h, &auth, "/api/compat/wakatime/v1/users/current/summaries").await;
    assert_eq!(
        whole.body["data"][0]["projects"].as_array().unwrap().len(),
        2
    );
    assert!(whole.body["data"][0]["projects"][0]["id"].is_string());
    let none = read(
        &h,
        &auth,
        "/api/compat/wakatime/v1/users/current/projects?project=sails",
    )
    .await;
    assert_eq!(none.body["data"], json!([]));
    assert!(none.body["start"].is_string() && none.body["end"].is_string());
}
