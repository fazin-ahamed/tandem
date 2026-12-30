// SPDX-License-Identifier: AGPL-3.0-only
//! The leaderboard and automatic repository links against a real PostgreSQL database. Needs DATABASE_URL for a server
//! where sqlx may create test databases, as the other API tests do.

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Request, StatusCode, header};
use chrono::{DateTime, SecondsFormat, TimeZone, Utc};
use serde_json::{Value, json};
use sqlx::PgPool;
use tandem_engine::{DAY_MS, Policy};
use tandem_server::leaderboard::{self, Board, Period};
use tandem_server::{AppState, Config, MIGRATOR, accounts, app, auth, reconcile, tracker_board};
use tower::ServiceExt;
use uuid::Uuid;

const ORIGIN: &str = "https://tandem.test";
const HOUR: i64 = 3_600_000;

fn at(y: i32, month: u32, day: u32, hour: u32, minute: u32) -> i64 {
    Utc.with_ymd_and_hms(y, month, day, hour, minute, 0)
        .unwrap()
        .timestamp_millis()
}

fn when(ms: i64) -> DateTime<Utc> {
    Utc.timestamp_millis_opt(ms).unwrap()
}

struct Harness {
    state: AppState,
    app: Router,
}

#[derive(Clone, Default)]
struct Auth {
    cookie: Option<String>,
    bearer: Option<String>,
    /// Sent as the Origin header, as a browser would on changes.
    origin: Option<&'static str>,
}

fn bearer(token: &str) -> Auth {
    Auth {
        bearer: Some(token.to_owned()),
        ..Default::default()
    }
}

struct Reply {
    status: StatusCode,
    body: Value,
    headers: HeaderMap,
}

impl Harness {
    fn new(db: PgPool) -> Self {
        let state = AppState::new(db, Config::new(ORIGIN, Policy::strict()).unwrap());
        Harness {
            app: app(state.clone()),
            state,
        }
    }

    async fn send(&self, method: &str, path: &str, auth: &Auth, body: Option<Value>) -> Reply {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, "tandem.test");
        if let Some(cookie) = &auth.cookie {
            request = request.header(header::COOKIE, cookie);
        }
        if let Some(token) = &auth.bearer {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        if let Some(origin) = auth.origin {
            request = request.header(header::ORIGIN, origin);
        }
        let text = match body {
            Some(value) => {
                request = request.header(header::CONTENT_TYPE, "application/json");
                value.to_string()
            }
            None => String::new(),
        };
        let response = self
            .app
            .clone()
            .oneshot(request.body(Body::from(text)).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = to_bytes(response.into_body(), 4 << 20).await.unwrap();
        let body = serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
        Reply {
            status,
            body,
            headers,
        }
    }

    async fn get(&self, path: &str, auth: &Auth) -> Reply {
        self.send("GET", path, auth, None).await
    }

    async fn post(&self, path: &str, auth: &Auth, body: Value) -> Reply {
        self.send("POST", path, auth, Some(body)).await
    }

    async fn put(&self, path: &str, auth: &Auth, body: Value) -> Reply {
        self.send("PUT", path, auth, Some(body)).await
    }

    async fn patch(&self, path: &str, auth: &Auth, body: Value) -> Reply {
        self.send("PATCH", path, auth, Some(body)).await
    }

    async fn sign_in(&self, handle: &str) -> Auth {
        let code = accounts::invite(&self.state.db, handle).await.unwrap();
        let reply = self
            .post(
                "/api/v1/auth/login",
                &Auth {
                    origin: Some(ORIGIN),
                    ..Default::default()
                },
                json!({"code": code}),
            )
            .await;
        assert_eq!(reply.status, 204, "{}", reply.body);
        let cookie = reply.headers[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        Auth {
            cookie: Some(cookie),
            origin: Some(ORIGIN),
            ..Default::default()
        }
    }

    /// Pairs a device for the member and returns (device key, device ID).
    async fn pair(&self, member: &Auth) -> (Auth, Uuid) {
        let code = self
            .post(
                "/api/v1/devices/pairing-codes",
                member,
                json!({"label": "Laptop"}),
            )
            .await;
        assert_eq!(code.status, 201, "{}", code.body);
        let reply = self
            .post(
                "/api/v1/devices/register",
                &Auth::default(),
                json!({"code": code.body["code"], "platform": "linux"}),
            )
            .await;
        assert_eq!(reply.status, 201, "{}", reply.body);
        (
            bearer(reply.body["token"].as_str().unwrap()),
            reply.body["device_id"].as_str().unwrap().parse().unwrap(),
        )
    }

    /// Creates a project as the device does, with an optional repository link.
    async fn project(&self, device: &Auth, name: &str, repo: &str) -> Uuid {
        let reply = self
            .post(
                "/api/v1/projects",
                device,
                json!({"name": name, "repo_url": repo}),
            )
            .await;
        assert_eq!(reply.status, 201, "{}", reply.body);
        reply.body["id"].as_str().unwrap().parse().unwrap()
    }

    async fn drain(&self) {
        sqlx::query("UPDATE dirty_users SET due_at = now()")
            .execute(&self.state.db)
            .await
            .unwrap();
        while reconcile::run_one(&self.state).await.unwrap() {}
    }
}

/// Makes a member (or finds one) and gives them a published ledger under `policy` holding `spans`, which must not
/// overlap. Returns the member's ID.
async fn seed(db: &PgPool, handle: &str, policy: &str, spans: &[(i64, i64)]) -> Uuid {
    accounts::invite(db, handle).await.unwrap();
    let user: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE handle = $1")
        .bind(handle)
        .fetch_one(db)
        .await
        .unwrap();
    let project = Uuid::new_v4();
    sqlx::query("INSERT INTO projects (id, user_id, name) VALUES ($1, $2, 'Seeded')")
        .bind(project)
        .bind(user)
        .execute(db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO ledgers (user_id, policy_id, revision, policy_digest, engine_version, content_digest, ledger_digest, cutoff_ms, detail)
         VALUES ($1, $2, 1, 'test', 'test', $3, 'test', 0, '{}')",
    )
    .bind(user)
    .bind(policy)
    .bind(vec![0u8])
    .execute(db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO current_ledgers (user_id, policy_id, revision) VALUES ($1, $2, 1)")
        .bind(user)
        .bind(policy)
        .execute(db)
        .await
        .unwrap();
    // Credit lives in per-day chunks (migration 0011), and `credit_spans` is a view of them, so seeded history
    // opens one chunk per day its spans start on.
    let mut days: std::collections::BTreeMap<i64, Vec<(i64, i64)>> = Default::default();
    for (start, end) in spans {
        days.entry(start.div_euclid(DAY_MS) * DAY_MS)
            .or_default()
            .push((*start, *end));
    }
    for (day, mut rows) in days {
        rows.sort_unstable();
        let digest = rows
            .iter()
            .map(|(start, end)| format!("{project}|{start}|{end}|direct|test"))
            .collect::<Vec<_>>()
            .join("\n");
        let digest = <sha2::Sha256 as sha2::Digest>::digest(digest).to_vec();
        sqlx::query(
            "INSERT INTO credit_chunks (user_id, policy_id, day, from_revision, to_revision, digest)
             VALUES ($1, $2, $3, 1, NULL, $4)",
        )
        .bind(user)
        .bind(policy)
        .bind(day)
        .bind(&digest)
        .execute(db)
        .await
        .unwrap();
        for (start, end) in rows {
            sqlx::query(
                "INSERT INTO credit_chunk_spans (user_id, policy_id, day, from_revision, project_id, span, kind, reason)
                 VALUES ($1, $2, $3, 1, $4, int8range($5, $6), 'direct', 'test')",
            )
            .bind(user)
            .bind(policy)
            .bind(day)
            .bind(project)
            .bind(start)
            .bind(end)
            .execute(db)
            .await
            .unwrap();
        }
    }
    user
}

async fn join_all(db: &PgPool, handles_like: &str) {
    sqlx::query("UPDATE users SET leaderboard = true WHERE handle LIKE $1")
        .bind(handles_like)
        .execute(db)
        .await
        .unwrap();
}

/// (handle, rank, seconds) for each listed member, in order.
fn listed(board: &Board) -> Vec<(String, i64, i64)> {
    board
        .entries
        .iter()
        .map(|e| (e.handle.clone(), e.rank, e.seconds))
        .collect()
}

fn row(handle: &str, rank: i64, seconds: i64) -> (String, i64, i64) {
    (handle.to_owned(), rank, seconds)
}

/// Gives an OAuth app a live access token for `member`, straight in the database.
async fn app_token(db: &PgPool, member: Uuid) -> Auth {
    let (app_id, grant) = (Uuid::new_v4(), Uuid::new_v4());
    sqlx::query("INSERT INTO oauth_apps (id, owner_id, name, redirect_uris) VALUES ($1, $2, 'Orchard', ARRAY['https://orchard.test/callback'])")
        .bind(app_id)
        .bind(member)
        .execute(db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO grants (id, app_id, user_id, scopes) VALUES ($1, $2, $3, ARRAY['projects:read', 'time:read'])")
        .bind(grant)
        .bind(app_id)
        .bind(member)
        .execute(db)
        .await
        .unwrap();
    let token = format!("app-access-{}", Uuid::new_v4());
    sqlx::query("INSERT INTO tokens (digest, grant_id, kind, expires_at) VALUES ($1, $2, 'access', now() + interval '1 hour')")
        .bind(auth::digest(&token))
        .bind(grant)
        .execute(db)
        .await
        .unwrap();
    bearer(&token)
}

#[test]
fn the_window_stops_at_today_midnight_utc() {
    // Monday: this week has no complete day yet, so it is empty.
    let monday = leaderboard::window(Period::Week, when(at(2026, 11, 30, 10, 0)));
    assert!(monday.is_empty());
    // Wednesday: Monday 00:00 up to Wednesday 00:00.
    let wednesday = leaderboard::window(Period::Week, when(at(2026, 12, 2, 13, 0)));
    assert_eq!(
        (wednesday.start, wednesday.end),
        (at(2026, 11, 30, 0, 0), at(2026, 12, 2, 0, 0))
    );
    // Sunday late evening: Sunday itself is still not counted.
    let sunday = leaderboard::window(Period::Week, when(at(2026, 12, 6, 23, 59)));
    assert_eq!(
        (sunday.start, sunday.end),
        (at(2026, 11, 30, 0, 0), at(2026, 12, 6, 0, 0))
    );
    // Month: the 30 complete days before today.
    let month = leaderboard::window(Period::Month, when(at(2026, 12, 2, 13, 0)));
    assert_eq!(
        (month.start, month.end),
        (at(2026, 11, 2, 0, 0), at(2026, 12, 2, 0, 0))
    );
    assert_eq!(month.len(), 30 * DAY_MS);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn ranking_clips_at_monday_and_today_midnight(db: PgPool) {
    let h = Harness::new(db);
    let strict = Policy::strict().id;
    // Each member has one span, so nothing can overlap.
    seed(
        &h.state.db,
        "wk-start",
        &strict,
        &[(at(2026, 11, 29, 22, 0), at(2026, 11, 30, 1, 0))],
    )
    .await;
    seed(
        &h.state.db,
        "wk-end",
        &strict,
        &[(at(2026, 12, 1, 23, 0), at(2026, 12, 2, 2, 0))],
    )
    .await;
    seed(
        &h.state.db,
        "after-today",
        &strict,
        &[(at(2026, 12, 2, 3, 0), at(2026, 12, 2, 4, 0))],
    )
    .await;
    seed(
        &h.state.db,
        "sunday-only",
        &strict,
        &[(at(2026, 12, 6, 10, 0), at(2026, 12, 6, 11, 0))],
    )
    .await;
    seed(
        &h.state.db,
        "month-start",
        &strict,
        &[(at(2026, 11, 1, 23, 0), at(2026, 11, 2, 1, 0))],
    )
    .await;
    seed(
        &h.state.db,
        "before-month",
        &strict,
        &[(at(2026, 10, 31, 12, 0), at(2026, 10, 31, 13, 0))],
    )
    .await;
    join_all(&h.state.db, "%-%").await;
    let viewer = seed(&h.state.db, "viewer-one", &strict, &[]).await;
    let run = |period, now| leaderboard::ranked(&h.state, viewer, period, when(now));

    // Wednesday 13:00. Week: only the parts before Wednesday midnight count.
    let week = run(Period::Week, at(2026, 12, 2, 13, 0)).await.unwrap();
    assert_eq!(
        listed(&week),
        vec![row("wk-end", 1, 3600), row("wk-start", 1, 3600)]
    );
    // Month: all three hours of wk-start, and the 30-day edge is exact.
    let month = run(Period::Month, at(2026, 12, 2, 13, 0)).await.unwrap();
    assert_eq!(
        listed(&month),
        vec![
            row("wk-start", 1, 10800),
            row("month-start", 2, 3600),
            row("wk-end", 2, 3600),
        ]
    );
    // Monday: the week is empty. The month ends at this Monday's midnight.
    let monday_week = run(Period::Week, at(2026, 11, 30, 10, 0)).await.unwrap();
    assert!(monday_week.entries.is_empty());
    let monday_month = run(Period::Month, at(2026, 11, 30, 10, 0)).await.unwrap();
    assert_eq!(
        listed(&monday_month),
        vec![
            row("month-start", 1, 7200),
            row("wk-start", 1, 7200),
            row("before-month", 3, 3600),
        ]
    );
    // Sunday 23:59: Monday's and Tuesday's time counts, and Sunday's own does not.
    let sunday = run(Period::Week, at(2026, 12, 6, 23, 59)).await.unwrap();
    assert_eq!(
        listed(&sunday),
        vec![
            row("wk-end", 1, 10800),
            row("after-today", 2, 3600),
            row("wk-start", 2, 3600),
        ]
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_tracker_board_gets_totals_and_nobodys_name(db: PgPool) {
    let h = Harness::new(db);
    let (strict, shadow) = (Policy::strict().id, Policy::diminishing().id);
    let none = h.get(tracker_board::PATH, &Auth::default()).await;
    assert_eq!(none.status, StatusCode::OK);
    assert_eq!(none.body["hours_total"], 0.0);

    // One long before, one across the start of the week, and one still going on today.
    let spans = [
        (at(2026, 9, 1, 10, 0), at(2026, 9, 1, 12, 0)),
        (at(2026, 11, 24, 23, 0), at(2026, 11, 25, 1, 0)),
        (at(2026, 12, 1, 23, 30), at(2026, 12, 2, 5, 0)),
    ];
    seed(&h.state.db, "first-one", &strict, &spans).await;
    seed(&h.state.db, "second-one", &strict, &spans[..1]).await;
    // Neither other policies nor today alone make someone count.
    seed(&h.state.db, "shadow-only", &shadow, &spans).await;
    seed(
        &h.state.db,
        "today-only",
        &strict,
        &[(at(2026, 12, 2, 1, 0), at(2026, 12, 2, 2, 0))],
    )
    .await;
    let now = when(at(2026, 12, 2, 13, 0));
    let totals = tracker_board::totals(&h.state, now).await.unwrap();
    assert_eq!(
        (totals.hours_total, totals.hours_week, totals.users),
        (6.5, 1.5, 2)
    );
    assert_eq!(totals.updated_at, "2026-12-02T13:00:00Z");

    // The answer from a moment ago is still the one shown, without asking the database again.
    let shown = h.get(tracker_board::PATH, &Auth::default()).await;
    assert_eq!(shown.body, none.body);
    assert_eq!(shown.headers[header::CONTENT_TYPE], "application/json");
    let mut keys: Vec<&String> = shown.body.as_object().unwrap().keys().collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "hours_total",
            "hours_week",
            "trackertracker",
            "updated_at",
            "users"
        ]
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn only_the_published_policy_is_ranked(db: PgPool) {
    let h = Harness::new(db);
    let (strict, shadow) = (Policy::strict().id, Policy::diminishing().id);
    seed(
        &h.state.db,
        "shadow-mix",
        &strict,
        &[(at(2026, 12, 1, 10, 0), at(2026, 12, 1, 11, 0))],
    )
    .await;
    seed(
        &h.state.db,
        "shadow-mix",
        &shadow,
        &[(at(2026, 12, 1, 12, 0), at(2026, 12, 1, 17, 0))],
    )
    .await;
    seed(
        &h.state.db,
        "shadow-only",
        &shadow,
        &[(at(2026, 12, 1, 10, 0), at(2026, 12, 1, 15, 0))],
    )
    .await;
    join_all(&h.state.db, "shadow-%").await;
    let viewer = seed(&h.state.db, "viewer-one", &shadow, &[]).await;
    let board = leaderboard::ranked(
        &h.state,
        viewer,
        Period::Month,
        when(at(2026, 12, 2, 13, 0)),
    )
    .await
    .unwrap();
    // The five shadow hours never appear, and a member with only shadow time isn't ranked.
    assert_eq!(listed(&board), vec![row("shadow-mix", 1, 3600)]);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn ties_share_a_rank_and_more_than_a_hundred_members_are_cut(db: PgPool) {
    let h = Harness::new(db);
    let strict = Policy::strict().id;
    let start = at(2026, 11, 20, 0, 0);
    // Two members tie at the top, the next one is third.
    seed(
        &h.state.db,
        "zulu-tie",
        &strict,
        &[(start, start + 3 * HOUR)],
    )
    .await;
    seed(
        &h.state.db,
        "alpha-tie",
        &strict,
        &[(start, start + 3 * HOUR)],
    )
    .await;
    seed(
        &h.state.db,
        "bravo-two",
        &strict,
        &[(start, start + 2 * HOUR)],
    )
    .await;
    join_all(&h.state.db, "%-%").await;
    let viewer = seed(&h.state.db, "viewer-one", &strict, &[]).await;
    let ranks = leaderboard::ranked(
        &h.state,
        viewer,
        Period::Month,
        when(at(2026, 12, 2, 13, 0)),
    )
    .await
    .unwrap();
    assert_eq!(
        listed(&ranks),
        vec![
            row("alpha-tie", 1, 10800),
            row("zulu-tie", 1, 10800),
            row("bravo-two", 3, 7200),
        ]
    );
    // 105 members, each with a different total. The lowest is outside the top 100.
    let mut viewer = Uuid::nil();
    for i in 0..105_i64 {
        let seconds = (300 - i) * 60;
        let id = seed(
            &h.state.db,
            &format!("member-{i:03}"),
            &strict,
            &[(start, start + seconds * 1000)],
        )
        .await;
        if i == 104 {
            viewer = id;
        }
    }
    join_all(&h.state.db, "member-%").await;
    let board = leaderboard::ranked(
        &h.state,
        viewer,
        Period::Month,
        when(at(2026, 12, 2, 13, 0)),
    )
    .await
    .unwrap();
    assert_eq!(board.entries.len(), 100);
    assert_eq!(board.entries[0].handle, "member-000");
    assert_eq!(board.entries[99].rank, 100);
    assert_eq!(board.entries[99].handle, "member-099");
    let me = board.me.expect("the viewer joined");
    assert_eq!((me.rank, me.seconds), (Some(105), 196 * 60));
    assert!(board.entries.iter().all(|e| e.handle != "member-104"));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn joining_and_leaving_is_the_members_choice(db: PgPool) {
    let h = Harness::new(db);
    let ana = h.sign_in("ana-one").await;
    let ben = h.sign_in("ben-one").await;
    let now = Utc::now().timestamp_millis();
    seed(
        &h.state.db,
        "ben-one",
        &Policy::strict().id,
        &[(now - 5 * DAY_MS, now - 5 * DAY_MS + HOUR)],
    )
    .await;

    // Off by default: nobody is listed and Ana has no standing.
    assert_eq!(
        h.get("/api/v1/me", &ana).await.body["leaderboard"],
        json!(false)
    );
    let board = h.get("/api/v1/leaderboard?period=month", &ana).await;
    assert_eq!(board.status, StatusCode::OK, "{}", board.body);
    assert_eq!(board.body["me"], Value::Null);
    assert_eq!(board.body["entries"], json!([]));

    // Ben joins: he's listed at once.
    assert_eq!(
        h.put("/api/v1/me/leaderboard", &ben, json!({"joined": true}))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        h.get("/api/v1/me", &ben).await.body["leaderboard"],
        json!(true)
    );
    let board = h.get("/api/v1/leaderboard?period=month", &ana).await;
    assert_eq!(board.body["entries"][0]["handle"], "ben-one");
    assert_eq!(board.body["entries"][0]["seconds"], 3600);

    // Ben leaves: he's gone from the board at once.
    assert_eq!(
        h.put("/api/v1/me/leaderboard", &ben, json!({"joined": false}))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    let board = h.get("/api/v1/leaderboard?period=month", &ana).await;
    assert_eq!(board.body["entries"], json!([]));
    assert_eq!(
        h.get("/api/v1/leaderboard?period=month", &ben).await.body["me"],
        Value::Null
    );

    // Ana joins with no time: she has a standing but no rank. The export says so too.
    h.put("/api/v1/me/leaderboard", &ana, json!({"joined": true}))
        .await;
    let board = h.get("/api/v1/leaderboard?period=month", &ana).await;
    assert_eq!(board.body["me"], json!({"rank": null, "seconds": 0}));
    let export = h.get("/api/v1/export", &ana).await;
    assert_eq!(export.body["account"][0]["leaderboard"], json!(true));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_response_holds_only_the_fields_it_says(db: PgPool) {
    let h = Harness::new(db);
    let now = Utc::now().timestamp_millis();
    let alice = h.sign_in("alice-one").await;
    let bob = h.sign_in("bob-one").await;
    let strict = Policy::strict().id;
    let alice_id = seed(
        &h.state.db,
        "alice-one",
        &strict,
        &[(now - 4 * DAY_MS, now - 4 * DAY_MS + HOUR)],
    )
    .await;
    let bob_id = seed(
        &h.state.db,
        "bob-one",
        &strict,
        &[(now - 3 * DAY_MS, now - 3 * DAY_MS + 2 * HOUR)],
    )
    .await;
    join_all(&h.state.db, "%-one").await;
    // Bob keeps his public profile private, so his handle isn't a link.
    let saved = h
        .patch(
            "/api/v1/me",
            &bob,
            json!({"public": false, "share_total": false}),
        )
        .await;
    assert_eq!(saved.status, StatusCode::NO_CONTENT, "{}", saved.body);

    let board = h.get("/api/v1/leaderboard?period=month", &alice).await;
    assert_eq!(board.status, StatusCode::OK, "{}", board.body);
    let keys = |v: &Value| {
        let mut names: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
        names.sort();
        names
    };
    assert_eq!(keys(&board.body), ["entries", "me", "period"]);
    assert_eq!(keys(&board.body["me"]), ["rank", "seconds"]);
    assert_eq!(board.body["entries"][0]["handle"], "bob-one");
    assert_eq!(board.body["entries"][0]["public"], json!(false));
    assert_eq!(board.body["entries"][1]["public"], json!(true));
    for entry in board.body["entries"].as_array().unwrap() {
        assert_eq!(
            keys(entry),
            ["display_name", "handle", "public", "rank", "seconds"]
        );
    }
    let text = board.body.to_string();
    for id in [alice_id, bob_id] {
        assert!(!text.contains(&id.to_string()), "a user ID leaked");
    }
    assert!(!text.contains("Seeded"), "a project name leaked");
    assert!(!text.contains("verification"), "identity fields leaked");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_paired_computer_only_reads_and_apps_and_strangers_are_refused(db: PgPool) {
    let h = Harness::new(db);
    let owner = h.sign_in("owner-one").await;
    let (device, _) = h.pair(&owner).await;
    let owner_id: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE handle = 'owner-one'")
        .fetch_one(&h.state.db)
        .await
        .unwrap();
    let app = app_token(&h.state.db, owner_id).await;

    assert_eq!(
        h.get("/api/v1/leaderboard?period=week", &Auth::default())
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        h.get("/api/v1/leaderboard?period=week", &device)
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        h.get("/api/v1/leaderboard?period=week", &app).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        h.put(
            "/api/v1/me/leaderboard",
            &Auth::default(),
            json!({"joined": true})
        )
        .await
        .status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        h.put("/api/v1/me/leaderboard", &device, json!({"joined": true}))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        h.put("/api/v1/me/leaderboard", &app, json!({"joined": true}))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    // None of those joined the owner.
    assert_eq!(
        h.get("/api/v1/me", &owner).await.body["leaderboard"],
        json!(false)
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn deleting_the_account_removes_the_member_from_the_board(db: PgPool) {
    let h = Harness::new(db);
    let now = Utc::now().timestamp_millis();
    let ana = h.sign_in("ana-one").await;
    let ben = h.sign_in("ben-one").await;
    let ben_id = seed(
        &h.state.db,
        "ben-one",
        &Policy::strict().id,
        &[(now - 2 * DAY_MS, now - 2 * DAY_MS + HOUR)],
    )
    .await;
    h.put("/api/v1/me/leaderboard", &ben, json!({"joined": true}))
        .await;
    assert_eq!(
        h.get("/api/v1/leaderboard?period=month", &ana).await.body["entries"][0]["handle"],
        "ben-one"
    );

    let deleted = h
        .send(
            "DELETE",
            "/api/v1/account",
            &ben,
            Some(json!({"confirm": "ben-one"})),
        )
        .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{}", deleted.body);
    assert_eq!(
        h.get("/api/v1/leaderboard?period=month", &ana).await.body["entries"],
        json!([])
    );
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM credit_spans WHERE user_id = $1")
        .bind(ben_id)
        .fetch_one(&h.state.db)
        .await
        .unwrap();
    assert_eq!(left, 0, "the deleted member's time is gone too");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_board_matches_the_official_figure(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("hours-one").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "Engine", "").await;
    let now = Utc::now().timestamp_millis();
    let day = now.div_euclid(DAY_MS) * DAY_MS;
    let mut events = Vec::new();
    for (sequence, ago_days) in [(1_u64, 3_i64), (2, 2)] {
        events.push(json!({
            "schema_version": 1, "event_id": Uuid::new_v4(), "device_id": device_id, "boot_id": Uuid::from_u128(7),
            "source_id": "vscode", "source_version": "1.0.0", "sequence": sequence, "event_type": "human.activity.span",
            "actor": "human", "actor_basis": "observed_interaction", "project_id": project, "project_basis": "workspace",
            "occurred_at_ms": day - ago_days * DAY_MS + 10 * HOUR, "payload": {"surface": "editor", "activity": "edit"},
            "duration_ms": 600_000 + 1_234 * sequence as i64,
        }));
    }
    let sent = h
        .post("/api/v1/events/batch", &device, json!({"events": events}))
        .await;
    assert_eq!(sent.status, StatusCode::ACCEPTED, "{}", sent.body);
    h.drain().await;

    let from = (day - 30 * DAY_MS).max(0);
    let window = |ms: i64| when(ms).to_rfc3339_opts(SecondsFormat::Secs, true);
    let official = h
        .get(
            &format!(
                "/api/v1/projects/{project}/time?from={}&to={}",
                window(from),
                window(day)
            ),
            &member,
        )
        .await;
    assert_eq!(official.status, StatusCode::OK, "{}", official.body);
    let total = official.body["total_seconds"].as_i64().unwrap();
    assert!(total > 0, "the events were counted");

    h.put("/api/v1/me/leaderboard", &member, json!({"joined": true}))
        .await;
    let board = leaderboard::ranked(
        &h.state,
        member_id(&h, "hours-one").await,
        Period::Month,
        when(now),
    )
    .await
    .unwrap();
    assert_eq!(listed(&board), vec![row("hours-one", 1, total)]);
}

async fn member_id(h: &Harness, handle: &str) -> Uuid {
    sqlx::query_scalar("SELECT id FROM users WHERE handle = $1")
        .bind(handle)
        .fetch_one(&h.state.db)
        .await
        .unwrap()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_recorder_links_a_repository_once(db: PgPool) {
    let h = Harness::new(db);
    let owner = h.sign_in("owner-one").await;
    let (device, _) = h.pair(&owner).await;
    let link = "https://github.com/fazin/tandem";
    let project = h.project(&device, "Plain", "").await;
    let path = format!("/api/v1/projects/{project}/repo");

    // An unlinked project takes the recorder's link.
    let first = h.put(&path, &device, json!({"repo_url": link})).await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.body);
    assert_eq!(first.body["repo_url"], link);
    // The same link again changes nothing.
    assert_eq!(
        h.put(&path, &device, json!({"repo_url": link}))
            .await
            .status,
        StatusCode::OK
    );
    // A different link never replaces it.
    let other = h
        .put(
            &path,
            &device,
            json!({"repo_url": "https://github.com/fazin/other"}),
        )
        .await;
    assert_eq!(other.status, StatusCode::CONFLICT);
    assert_eq!(other.body["code"], "repo_differs");

    // The device key lists the project with its link, which is how the recorder finds it again.
    let listed_projects = h.get("/api/v1/projects", &device).await;
    assert_eq!(
        listed_projects.status,
        StatusCode::OK,
        "{}",
        listed_projects.body
    );
    let found = listed_projects
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == json!(project));
    assert_eq!(found.unwrap()["repo_url"], link);

    // The web session may link too.
    let session_project = h.project(&device, "Session", "").await;
    let by_owner = h
        .put(
            &format!("/api/v1/projects/{session_project}/repo"),
            &owner,
            json!({"repo_url": link}),
        )
        .await;
    assert_eq!(by_owner.status, StatusCode::OK, "{}", by_owner.body);

    // A rename that doesn't send the link leaves it automatic.
    let renamed = h.project(&device, "Renamed", "").await;
    assert_eq!(
        h.patch(
            &format!("/api/v1/projects/{renamed}"),
            &owner,
            json!({"name": "Renamed again"})
        )
        .await
        .status,
        StatusCode::OK
    );
    assert_eq!(
        h.put(
            &format!("/api/v1/projects/{renamed}/repo"),
            &device,
            json!({"repo_url": link})
        )
        .await
        .status,
        StatusCode::OK
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_owner_and_public_projects_keep_their_links(db: PgPool) {
    let h = Harness::new(db);
    let owner = h.sign_in("owner-one").await;
    let (device, _) = h.pair(&owner).await;
    let other = h.sign_in("other-one").await;
    let (other_device, _) = h.pair(&other).await;
    let link = "https://github.com/fazin/tandem";
    let set_by_hand = "https://github.com/fazin/by-hand";

    // Cleared by hand, then the recorder's link is refused.
    let cleared = h.project(&device, "Cleared", link).await;
    let cleared_patch = h
        .patch(
            &format!("/api/v1/projects/{cleared}"),
            &owner,
            json!({"repo_url": ""}),
        )
        .await;
    assert_eq!(
        cleared_patch.status,
        StatusCode::OK,
        "{}",
        cleared_patch.body
    );
    assert_eq!(cleared_patch.body["repo_url"], "");
    let refused = h
        .put(
            &format!("/api/v1/projects/{cleared}/repo"),
            &device,
            json!({"repo_url": link}),
        )
        .await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.body["code"], "repo_by_owner");

    // Set by hand: another link is refused, and the same link is accepted without change.
    let by_hand = h.project(&device, "By hand", "").await;
    h.patch(
        &format!("/api/v1/projects/{by_hand}"),
        &owner,
        json!({"repo_url": set_by_hand}),
    )
    .await;
    let other_link = h
        .put(
            &format!("/api/v1/projects/{by_hand}/repo"),
            &device,
            json!({"repo_url": link}),
        )
        .await;
    assert_eq!(
        (other_link.status, other_link.body["code"].clone()),
        (StatusCode::CONFLICT, json!("repo_by_owner"))
    );
    let same = h
        .put(
            &format!("/api/v1/projects/{by_hand}/repo"),
            &device,
            json!({"repo_url": set_by_hand}),
        )
        .await;
    assert_eq!(same.status, StatusCode::OK);

    // A public project never takes an automatic link.
    let public = h.project(&device, "Public", "").await;
    h.patch(
        &format!("/api/v1/projects/{public}"),
        &owner,
        json!({"public": true}),
    )
    .await;
    let public_refusal = h
        .put(
            &format!("/api/v1/projects/{public}/repo"),
            &device,
            json!({"repo_url": link}),
        )
        .await;
    assert_eq!(public_refusal.status, StatusCode::CONFLICT);
    assert_eq!(public_refusal.body["code"], "repo_public");

    // Another member's project looks like it doesn't exist, to them and to apps.
    let private = h.project(&device, "Private", "").await;
    let stranger = h
        .put(
            &format!("/api/v1/projects/{private}/repo"),
            &other_device,
            json!({"repo_url": link}),
        )
        .await;
    assert_eq!(stranger.status, StatusCode::NOT_FOUND);
    let owner_id = member_id(&h, "owner-one").await;
    let app = app_token(&h.state.db, owner_id).await;
    assert_eq!(
        h.put(
            &format!("/api/v1/projects/{private}/repo"),
            &app,
            json!({"repo_url": link})
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );
    // Nothing changed.
    let unchanged = h.get("/api/v1/projects", &device).await;
    let private_row = unchanged
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == json!(private));
    assert_eq!(private_row.unwrap()["repo_url"], "");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn bad_repository_links_are_refused(db: PgPool) {
    let h = Harness::new(db);
    let owner = h.sign_in("owner-one").await;
    let (device, _) = h.pair(&owner).await;
    let project = h.project(&device, "Plain", "").await;
    let path = format!("/api/v1/projects/{project}/repo");
    let long = format!("https://github.com/{}", "a".repeat(200));
    for bad in [
        "",
        "http://github.com/fazin/tandem",
        "https://user:pw@github.com/fazin/tandem",
        "not a link",
        long.as_str(),
    ] {
        let reply = h.put(&path, &device, json!({"repo_url": bad})).await;
        assert_eq!(
            reply.status,
            StatusCode::BAD_REQUEST,
            "{bad:?}: {}",
            reply.body
        );
    }
    // None of them linked the project, so a valid one still does.
    let fine = h
        .put(
            &path,
            &device,
            json!({"repo_url": "https://github.com/fazin/tandem"}),
        )
        .await;
    assert_eq!(fine.status, StatusCode::OK, "{}", fine.body);
}
