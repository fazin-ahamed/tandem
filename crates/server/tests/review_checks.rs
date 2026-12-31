// SPDX-License-Identifier: AGPL-3.0-only
//! What a reviewer checks a sent project against, end to end: a stand-in for Hack Club's list of approved projects and
//! one for GitHub, both on this computer, and activity that goes in through the real upload.

mod common;

use axum::Router;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tandem_engine::Policy;
use tandem_server::checks::{self, github, ships};
use tandem_server::{AppState, Config, MIGRATOR, app, auth};
use uuid::Uuid;

const DAY: i64 = 86_400_000;
const KELP: &str = "https://github.com/juno/kelp-radio";

/// Both outside services. Pages are set by path, without the query unless one was set with it.
#[derive(Clone, Default)]
struct Outside {
    ships: Arc<Mutex<Vec<Value>>>,
    pages: Arc<Mutex<HashMap<String, Value>>>,
    asked: Arc<Mutex<Vec<String>>>,
    limited: Arc<Mutex<bool>>,
    base: String,
}

async fn answer(State(outside): State<Outside>, request: Request) -> Response {
    let uri = request.uri().clone();
    let path = uri.path().to_owned();
    outside.asked.lock().unwrap().push(uri.to_string());
    if path == "/ships" {
        let list = outside.ships.lock().unwrap().clone();
        let tag = format!("W/\"{}\"", list.len());
        if request
            .headers()
            .get(header::IF_NONE_MATCH)
            .is_some_and(|v| v == tag.as_str())
        {
            return StatusCode::NOT_MODIFIED.into_response();
        }
        return ([(header::ETAG, tag)], json!(list).to_string()).into_response();
    }
    if *outside.limited.lock().unwrap() {
        let mut headers = HeaderMap::new();
        headers.insert("x-ratelimit-remaining", "0".parse().unwrap());
        let reset = (recent(0) / 1000 + 600).to_string();
        headers.insert("x-ratelimit-reset", reset.parse().unwrap());
        return (StatusCode::FORBIDDEN, headers).into_response();
    }
    // The question about what came before the time that was sent.
    if path.ends_with("/commits") && uri.query().is_some_and(|q| q.ends_with("per_page=1")) {
        return "[]".into_response();
    }
    let pages = outside.pages.lock().unwrap();
    let page = pages.get(&uri.to_string()).or_else(|| pages.get(&path));
    match page {
        Some(Value::String(to)) => (
            StatusCode::MOVED_PERMANENTLY,
            [(header::LOCATION, format!("{}{to}", outside.base))],
        )
            .into_response(),
        Some(page) => page.to_string().into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

impl Outside {
    async fn start() -> Outside {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let outside = Outside {
            base: format!("http://{}", listener.local_addr().unwrap()),
            ..Default::default()
        };
        let app = Router::new().fallback(answer).with_state(outside.clone());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        outside
    }

    fn ship(&self, id: &str, program: &str, at: i64, code: &str, more: Value) {
        let mut row = json!({"id": id, "ysws": program, "approved_at": at / 1000, "code_url": code,
            "demo_url": "null", "github_username": "null", "slack_id": "null", "hours": 6, "display_name": "A Real Name"});
        row.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        self.ships.lock().unwrap().push(row);
    }

    fn page(&self, path: &str, page: Value) {
        self.pages.lock().unwrap().insert(path.to_owned(), page);
    }

    /// A repository with these commits (oldest first, as sha, dated, arrived, author) and source files.
    fn repository(&self, name: &str, commits: &[(&str, i64, i64, &str)], files: &[u64]) {
        let owner = name.split('/').next().unwrap();
        self.page(
            &format!("/repos/{name}"),
            json!({"full_name": name, "created_at": iso(recent(0) - 20 * DAY), "default_branch": "main", "fork": false,
                "owner": {"login": owner, "type": "User"}}),
        );
        let mut parent: Option<&str> = None;
        let mut listed: Vec<Value> = Vec::new();
        let mut pushes: Vec<Value> = Vec::new();
        for (sha, dated, arrived, author) in commits {
            let who =
                json!({"name": "A Real Name", "email": "someone@example.com", "date": iso(*dated)});
            listed.push(json!({"sha": sha, "commit": {"author": who, "committer": who, "message": "secret words"},
                "author": {"login": author, "type": "User"}, "parents": parent.map(|p| json!({"sha": p})).into_iter().collect::<Vec<_>>()}));
            pushes.push(json!({"after": sha, "timestamp": iso(*arrived), "activity_type": "push"}));
            parent = Some(sha);
        }
        listed.reverse();
        pushes.reverse();
        self.page(&format!("/repos/{name}/commits"), json!(listed));
        self.page(&format!("/repos/{name}/activity"), json!(pushes));
        let tree: Vec<Value> = files
            .iter()
            .map(|n| json!({"path": format!("src/part_{n}.rs"), "sha": format!("{n:016x}{:024}", 0), "size": 9000}))
            .collect();
        self.page(
            &format!("/repos/{name}/git/trees/main"),
            json!({"tree": tree}),
        );
        self.page(
            &format!("/repos/{name}/git/trees/HEAD"),
            json!({"tree": tree}),
        );
    }
}

struct Desk {
    h: Harness,
    outside: Outside,
    ari: Auth,
    db: PgPool,
}

async fn desk(db: PgPool) -> Desk {
    let outside = Outside::start().await;
    let mut config = Config::new(ORIGIN, Policy::strict()).unwrap();
    config.operators = vec!["boss".into()];
    config.ships_url = Some(format!("{}/ships", outside.base));
    config.github = Some(github::Settings {
        api: outside.base.clone(),
        token: None,
    });
    let state = AppState::new(db.clone(), config);
    let h = Harness {
        app: app(state.clone()),
        state,
    };
    let boss = h.sign_in("boss").await;
    let ari = h.sign_in("ari").await;
    h.sign_in("bee").await;
    let body = json!({"name": "Tide", "slug": "tide", "starts_on": &iso(recent(0) - 25 * DAY)[..10], "lead": "ari"});
    assert_eq!(h.post("/api/v1/programs", &boss, body).await.status, 204);
    let body = json!({"handle": "bee", "role": "reviewer"}).to_string();
    let team = h
        .send("PUT", "/api/v1/programs/tide/team", &boss, body)
        .await;
    assert_eq!(team.status, 204);
    Desk {
        h,
        outside,
        ari,
        db,
    }
}

impl Desk {
    /// Reads the list again now, as the worker would when it is due.
    async fn read_ships(&self) {
        sqlx::query("UPDATE ships_list SET due_at = now()")
            .execute(&self.db)
            .await
            .unwrap();
        assert!(ships::refresh(&self.h.state).await.unwrap());
    }

    async fn check(&self) {
        while checks::run(&self.h.state).await.unwrap() {}
    }

    async fn evidence(&self, id: &str) -> Value {
        let reply = self
            .h
            .get(&format!("/api/v1/review/{id}/evidence"), &self.ari)
            .await;
        assert_eq!(reply.status, 200, "{}", reply.body);
        reply.body
    }

    async fn approve(&self, id: &str) -> Reply {
        let case = self.h.get(&format!("/api/v1/review/{id}"), &self.ari).await;
        let body = json!({"version": case.body["version"], "action": "approve", "message": "Lovely.", "works": [true]});
        self.h
            .post(&format!("/api/v1/review/{id}/answer"), &self.ari, body)
            .await
    }
}

struct Maker {
    auth: Auth,
    device: Auth,
    events: Events,
    project: Uuid,
    id: Uuid,
}

impl Maker {
    async fn new(d: &Desk, handle: &str) -> Maker {
        let auth = d.h.sign_in(handle).await;
        let (device, id) = d.h.pair(&auth).await;
        let project = d.h.project(&device, "Kelp Radio").await;
        let user = sqlx::query_scalar("SELECT id FROM users WHERE handle = $1")
            .bind(handle)
            .fetch_one(&d.db)
            .await
            .unwrap();
        Maker {
            auth,
            device,
            events: Events {
                device: id,
                sequence: 0,
            },
            project,
            id: user,
        }
    }

    /// Hack Club knows this maker by a Slack ID.
    async fn slack(&self, d: &Desk, slack: &str) {
        sqlx::query("INSERT INTO identities (issuer, subject, user_id, slack_digest) VALUES ('test', $1, $2, $3)")
            .bind(slack)
            .bind(self.id)
            .bind(auth::digest(slack))
            .execute(&d.db)
            .await
            .unwrap();
    }

    async fn type_at(&mut self, d: &Desk, times: &[i64]) {
        for part in times.chunks(200) {
            let events: Vec<Value> = part
                .iter()
                .map(|at| self.events.typing(*at, 1000, self.project))
                .collect();
            let sent =
                d.h.post(
                    "/api/v1/events/batch",
                    &self.device,
                    json!({"events": events}),
                )
                .await;
            assert!(
                statuses(&sent).iter().all(|s| s == "accepted"),
                "{}",
                sent.body
            );
        }
        d.h.drain().await;
    }

    async fn send(&self, d: &Desk, code: &str) -> Reply {
        let body = json!({"program": "tide", "project_id": self.project, "details": {"code_url": code,
            "demo_url": "https://kelp.example.com", "about": "Radio from the sea floor.", "features": ["Pick a station"],
            "whats_new": "A second station for harbour news.", "own_work": true}});
        d.h.post("/api/v1/submissions", &self.auth, body).await
    }
}

fn id_of(reply: &Reply) -> String {
    assert_eq!(reply.status, 201, "{}", reply.body);
    reply.body["id"].as_str().unwrap().to_owned()
}

/// A sitting of typing with pauses nobody else has, from a small fixed generator.
fn sitting(start: i64, count: i64, seed: i64) -> Vec<i64> {
    let (mut at, mut x) = (start, seed.wrapping_mul(7919) + 13);
    (0..count)
        .map(|_| {
            x = x
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407)
                & i64::MAX;
            // Mostly short, sometimes long, as people pause.
            let part = (x >> 20) % 1000;
            at += 11_000 + (x >> 32) % 9_973 + part * part * part / 2_500;
            at
        })
        .collect()
}

fn found<'a>(evidence: &'a Value, id: &str) -> Option<&'a Value> {
    evidence["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == id)
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_project_that_shipped_elsewhere_starts_after_that_approval(db: PgPool) {
    let d = desk(db).await;
    let mut juno = Maker::new(&d, "juno").await;
    juno.type_at(&d, &sitting(recent(0) - 6 * DAY, 120, 1))
        .await;
    juno.type_at(&d, &sitting(recent(0) - 2 * DAY, 120, 2))
        .await;
    let line = (recent(0) - 4 * DAY) / 1000 * 1000;
    // However the address was typed there, and whether or not the list says whose it was.
    d.outside.ship(
        "one",
        "Haven",
        line,
        "https://www.github.com/Juno/Kelp-Radio.git",
        json!({}),
    );
    d.outside.ship(
        "two",
        "Boba",
        line - 3 * DAY,
        KELP,
        json!({"hours": "null"}),
    );
    d.read_ships().await;
    let path = format!(
        "/api/v1/programs/tide/preview?project_id={}&code_url={KELP}",
        juno.project
    );
    let preview = d.h.get(&path, &juno.auth).await;
    assert_eq!(preview.status, 200, "{}", preview.body);
    assert_eq!(preview.body["from_ms"], line);
    assert_eq!(preview.body["earlier"]["program"], "Haven");
    assert_eq!(preview.body["earlier"]["elsewhere"], true);
    assert_eq!(preview.body["earlier"]["counted_ms"], 6 * 3_600_000);

    let id = id_of(&juno.send(&d, KELP).await);
    d.check().await;
    let evidence = d.evidence(&id).await;
    assert_eq!(found(&evidence, "ship_update").unwrap()["weight"], "clear");
    let case = d.h.get(&format!("/api/v1/review/{id}"), &d.ari).await;
    assert_eq!(case.body["earlier"]["program"], "Haven");
    let queue = d.h.get("/api/v1/review", &d.ari).await;
    assert_eq!(queue.body["waiting"][0]["kind"], "update");
    assert_eq!(d.approve(&id).await.status, 204);

    // Our own approval turning up in the list later is not somebody else's.
    d.outside.ship("three", "Tide", recent(0), KELP, json!({}));
    d.read_ships().await;
    let line = ships::line(&d.db, juno.id, &["github.com/juno/kelp-radio".into()])
        .await
        .unwrap();
    assert_eq!(line.unwrap().program, "Haven");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_approval_waits_for_a_list_that_is_current(db: PgPool) {
    let d = desk(db).await;
    let mut juno = Maker::new(&d, "juno").await;
    juno.type_at(&d, &sitting(recent(0) - 2 * DAY, 120, 1))
        .await;
    let id = id_of(&juno.send(&d, KELP).await);
    let early = d.approve(&id).await;
    assert_eq!(
        (early.status.as_u16(), &early.body["code"]),
        (409, &json!("ships_unchecked"))
    );

    d.outside.ship(
        "other",
        "Haven",
        recent(0) - 40 * DAY,
        "https://github.com/wren/moss",
        json!({}),
    );
    d.read_ships().await;
    assert!(found(&d.evidence(&id).await, "ships_none").is_some());
    // Approved somewhere else while it waited here.
    d.outside
        .ship("late", "Haven", recent(0) - DAY, KELP, json!({}));
    d.read_ships().await;
    let conflict = d.evidence(&id).await;
    assert_eq!(
        found(&conflict, "ship_counted_twice").unwrap()["weight"],
        "conflict"
    );
    let twice = d.approve(&id).await;
    assert_eq!(
        (twice.status.as_u16(), &twice.body["code"]),
        (409, &json!("already_shipped"))
    );

    // An unchanged list costs one short question, and a broken one never empties the copy.
    d.read_ships().await;
    d.outside.ships.lock().unwrap().clear();
    sqlx::query("UPDATE ships_list SET due_at = now()")
        .execute(&d.db)
        .await
        .unwrap();
    assert!(ships::refresh(&d.h.state).await.is_err());
    let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM ships")
        .fetch_one(&d.db)
        .await
        .unwrap();
    assert_eq!(kept, 2);
    assert!(
        !ships::refresh(&d.h.state).await.unwrap(),
        "a failed read waits before the next"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn someone_elses_ship_is_a_question_and_a_shared_repository_is_nothing(db: PgPool) {
    let d = desk(db).await;
    let mut juno = Maker::new(&d, "juno").await;
    juno.slack(&d, "U0000000001").await;
    juno.type_at(&d, &sitting(recent(0) - 5 * DAY, 120, 1))
        .await;
    let at = recent(0) - 2 * DAY;
    d.outside
        .ship("a", "Haven", at, KELP, json!({"slack_id": "U0000000002"}));
    d.outside.ship(
        "b",
        "Boba",
        at,
        "https://github.com/juno/old-thing",
        json!({"slack_id": "U0000000001"}),
    );
    d.outside.ship(
        "c",
        "Pixl",
        at,
        "https://github.com/juno/kelp-two",
        json!({"demo_url": "https://www.kelp.example.com/"}),
    );
    d.read_ships().await;
    let id = id_of(&juno.send(&d, KELP).await);
    let evidence = d.evidence(&id).await;
    assert_eq!(
        found(&evidence, "ship_other_maker").unwrap()["weight"],
        "ask"
    );
    assert_eq!(found(&evidence, "ship_same_demo").unwrap()["weight"], "ask");
    assert!(found(&evidence, "ship_counted_twice").is_none());
    // The maker's own other project is listed, and only the three that have to do with this one.
    let ships = evidence["ships"].as_array().unwrap();
    assert_eq!(ships.len(), 3);
    assert!(
        ships
            .iter()
            .any(|s| s["whose"] == "maker" && s["code"] == "github.com/juno/old-thing")
    );
    assert_eq!(d.approve(&id).await.status, 204);

    let mut wren = Maker::new(&d, "wren").await;
    wren.type_at(&d, &sitting(recent(0) - 5 * DAY, 120, 9))
        .await;
    d.outside.ship(
        "d",
        "Bakebuild",
        at,
        "https://github.com/hackclub/bakebuild",
        json!({}),
    );
    d.read_ships().await;
    let id = id_of(&wren.send(&d, "https://github.com/hackclub/bakebuild").await);
    let evidence = d.evidence(&id).await;
    assert_eq!(
        found(&evidence, "ship_shared").unwrap()["weight"],
        "unknown"
    );

    // Names in the public list never get here.
    let kept: String = sqlx::query_scalar("SELECT string_agg(s::text, ' ') FROM ships s")
        .fetch_one(&d.db)
        .await
        .unwrap();
    assert!(!kept.contains("Real Name") && !kept.contains("U000000"));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_repository_is_read_without_its_people_or_words(db: PgPool) {
    let d = desk(db).await;
    d.read_ships().await;
    let mut juno = Maker::new(&d, "juno").await;
    let mut commits = Vec::new();
    let shas: Vec<String> = (0..6).map(|i| format!("{:040x}", 0xabc0 + i)).collect();
    for day in 0..6 {
        let at = recent(0) - (8 - day) * DAY;
        juno.type_at(&d, &sitting(at, 60, day + 1)).await;
        let author = if day < 4 { "juno" } else { "wren" };
        commits.push((
            shas[day as usize].as_str(),
            at + 3_600_123 + day * day * 611_000,
            at + 9 * 3_600_000,
            author,
        ));
    }
    d.outside
        .repository("juno/kelp-radio", &commits, &[1, 2, 3, 4, 5, 6, 7, 8]);
    let id = id_of(&juno.send(&d, KELP).await);
    let before = d.evidence(&id).await;
    assert_eq!(before["checks"][0]["state"], "waiting");
    d.check().await;
    let evidence = d.evidence(&id).await;
    assert!(
        evidence["checks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["state"] == "done"),
        "{evidence}"
    );
    assert_eq!(evidence["code"]["commits"], 6);
    assert_eq!(evidence["code"]["by_others"], 2);
    assert_eq!(found(&evidence, "pushed_along").unwrap()["weight"], "clear");
    assert_eq!(found(&evidence, "code_others").unwrap()["weight"], "ask");
    assert!(
        evidence["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["weight"] != "conflict"),
        "{evidence}"
    );
    let kept: String =
        sqlx::query_scalar("SELECT string_agg(c::text, ' ') FROM submission_checks c")
            .fetch_one(&d.db)
            .await
            .unwrap();
    for never in [
        "Real Name",
        "someone@example.com",
        "secret words",
        "part_1.rs",
    ] {
        assert!(!kept.contains(never), "{never}");
    }

    // The maker reads what was found only once there is an answer, and taking it back removes it.
    let own = d.h.get("/api/v1/account/export", &juno.auth).await;
    assert!(
        own.body["sent_projects"][0]["checks"].is_null(),
        "{}",
        own.body
    );
    let gone =
        d.h.remove(&format!("/api/v1/submissions/{id}"), &juno.auth)
            .await;
    assert_eq!(gone.status, 204);
    let left: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM submission_checks) + (SELECT count(*) FROM submission_prints)",
    )
    .fetch_one(&d.db)
    .await
    .unwrap();
    assert_eq!(left, 0);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn made_up_commit_dates_and_reused_code_stand_out(db: PgPool) {
    let d = desk(db).await;
    let mut juno = Maker::new(&d, "juno").await;
    juno.type_at(&d, &sitting(recent(0) - 5 * DAY, 120, 1))
        .await;
    d.outside.ship(
        "old",
        "Haven",
        recent(0) - 60 * DAY,
        "https://github.com/juno/old-radio",
        json!({"github_username": "Juno"}),
    );
    d.read_ships().await;
    let shas: Vec<String> = (0..9).map(|i| format!("{:040x}", 0xdef0 + i)).collect();
    let start = (recent(0) - 6 * DAY) / 3_600_000 * 3_600_000;
    let pushed = recent(0) - 3 * DAY;
    // An hour apart to the second, on the minute, and two of them later than their own push.
    let commits: Vec<(&str, i64, i64, &str)> = (0..9)
        .map(|i| {
            (
                shas[i as usize].as_str(),
                start + i * 10 * 3_600_000,
                pushed,
                "juno",
            )
        })
        .collect();
    d.outside
        .repository("juno/kelp-radio", &commits, &[1, 2, 3, 4, 5, 6]);
    d.outside
        .repository("juno/old-radio", &commits[..1], &[1, 2, 3, 4, 5, 40, 41]);
    // Renamed since: the old address answers with the new one.
    d.outside
        .page("/repos/juno/first-name", json!("/repos/juno/kelp-radio"));
    let id = id_of(&juno.send(&d, "https://github.com/juno/first-name").await);
    d.check().await;
    let evidence = d.evidence(&id).await;
    for id in [
        "commit_round_dates",
        "commit_even_gaps",
        "commit_from_the_future",
        "reused_code",
    ] {
        assert_eq!(
            found(&evidence, id).unwrap_or_else(|| panic!("{id}: {evidence}"))["weight"],
            "conflict"
        );
    }
    assert!(found(&evidence, "code_renamed").is_some());
    assert_eq!(
        evidence["findings"][0]["weight"], "conflict",
        "the most serious come first"
    );
    // The new name counts too, when it shipped under that one.
    d.outside
        .ship("new", "Boba", recent(0) - DAY, KELP, json!({}));
    d.read_ships().await;
    let twice = d.approve(&id).await;
    assert_eq!(twice.body["code"], "already_shipped", "{}", twice.body);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_check_waits_for_github_and_never_blames_the_maker_for_it(db: PgPool) {
    let d = desk(db).await;
    d.read_ships().await;
    let mut juno = Maker::new(&d, "juno").await;
    juno.type_at(&d, &sitting(recent(0) - 2 * DAY, 80, 1)).await;
    let id = id_of(&juno.send(&d, KELP).await);
    *d.outside.limited.lock().unwrap() = true;
    d.check().await;
    let evidence = d.evidence(&id).await;
    let code = evidence["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["kind"] == "code")
        .unwrap()
        .clone();
    assert_eq!(code["state"], "waiting");
    let (tries, later): (i32, bool) = sqlx::query_as("SELECT tries, due_at > now() + interval '5 minutes' FROM submission_checks WHERE kind = 'code'")
        .fetch_one(&d.db)
        .await
        .unwrap();
    assert_eq!((tries, later), (0, true));
    *d.outside.limited.lock().unwrap() = false;
    sqlx::query("UPDATE submission_checks SET due_at = now() WHERE state = 'waiting'")
        .execute(&d.db)
        .await
        .unwrap();
    d.check().await;
    let evidence = d.evidence(&id).await;
    assert_eq!(found(&evidence, "code_gone").unwrap()["weight"], "ask");
    // Somewhere other than GitHub is simply not checked.
    assert_eq!(
        d.h.remove(&format!("/api/v1/submissions/{id}"), &juno.auth)
            .await
            .status,
        204
    );
    d.outside.asked.lock().unwrap().clear();
    let id = id_of(&juno.send(&d, "https://gitlab.com/juno/kelp-radio").await);
    d.check().await;
    assert_eq!(
        found(&d.evidence(&id).await, "code_elsewhere").unwrap()["weight"],
        "unknown"
    );
    assert!(d.outside.asked.lock().unwrap().is_empty());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_day_played_back_is_found_in_one_account_and_across_two(db: PgPool) {
    let d = desk(db).await;
    d.read_ships().await;
    let mut juno = Maker::new(&d, "juno").await;
    // Replay is grouped by UTC date. Keep the full sitting and each shifted
    // copy inside a single day regardless of the time the test runs.
    let start = (recent(0).div_euclid(DAY) - 6) * DAY + DAY / 3;
    let real = sitting(start, 120, 1);
    juno.type_at(&d, &real).await;
    let again: Vec<i64> = real
        .iter()
        .enumerate()
        .map(|(i, at)| at + 2 * DAY + 4_000_000 + (i as i64 * 37) % 300)
        .collect();
    juno.type_at(&d, &again).await;
    let id = id_of(&juno.send(&d, KELP).await);
    d.check().await;
    let evidence = d.evidence(&id).await;
    let copy = found(&evidence, "copied_typing").unwrap_or_else(|| panic!("{evidence}"));
    assert_eq!(copy["weight"], "conflict");
    assert!(
        copy["days"]
            .as_array()
            .unwrap()
            .iter()
            .any(|day| iso(again[0])[..10] == *day.as_str().unwrap())
    );
    assert!(copy["affected_ms"].is_null());
    assert_eq!(copy["off"], false);
    assert!(copy["context_day_ms"].as_i64().unwrap() > 0);
    assert!(copy["context_day_ms"].as_i64().unwrap() < juno_total(&d, &id).await);

    // The same first day, moved, in someone else's account.
    let mut wren = Maker::new(&d, "wren").await;
    let taken: Vec<i64> = real.iter().map(|at| at + 3 * DAY + 5_555_555).collect();
    wren.type_at(&d, &taken).await;
    let theirs = id_of(&wren.send(&d, "https://github.com/wren/moss").await);
    let mut lio = Maker::new(&d, "lio").await;
    lio.type_at(&d, &sitting(start + 3 * DAY, 200, 77)).await;
    let honest = id_of(&lio.send(&d, "https://github.com/lio/orchard").await);
    d.check().await;
    assert_eq!(
        found(&d.evidence(&theirs).await, "same_rhythm").unwrap()["weight"],
        "ask"
    );
    let clean = d.evidence(&honest).await;
    assert!(
        clean["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["weight"] != "conflict"),
        "{clean}"
    );

    // Nobody but the program's people gets to read any of it.
    let reply =
        d.h.get(&format!("/api/v1/review/{id}/evidence"), &juno.auth)
            .await;
    assert_eq!(reply.status, 404);
}

/// Timing output produced before scoping was introduced cannot survive an upgrade as adjudicated evidence.
#[sqlx::test(migrator = "MIGRATOR")]
async fn stale_activity_checks_are_unknown_and_cannot_offer_an_amount(db: PgPool) {
    let d = desk(db).await;
    d.read_ships().await;
    let mut maker = Maker::new(&d, "scope-user").await;
    maker
        .type_at(&d, &sitting(recent(0) - 2 * DAY, 120, 15))
        .await;
    let id = id_of(&maker.send(&d, KELP).await);
    d.check().await;
    let total = juno_total(&d, &id).await;
    sqlx::query(
        "UPDATE submission_checks SET facts = NULL WHERE submission_id = $1 AND kind = 'activity'",
    )
    .bind(uuid::Uuid::parse_str(&id).unwrap())
    .execute(&d.db)
    .await
    .unwrap();
    let evidence = d.evidence(&id).await;
    let old = found(&evidence, "activity_scope_legacy").unwrap();
    assert_eq!(old["weight"], "unknown");
    assert!(old["affected_ms"].is_null());
    assert!(old["context_day_ms"].is_null());
    assert_eq!(old["off"], false);
    assert_eq!(juno_total(&d, &id).await, total);
}

async fn juno_total(d: &Desk, id: &str) -> i64 {
    let case = d.h.get(&format!("/api/v1/review/{id}"), &d.ari).await;
    case.body["total_ms"].as_i64().unwrap()
}

/// Reads real public repositories, to see that GitHub still answers in the shape expected here. `REPOSITORIES` holds
/// lines of `owner/name,from_ms`. Eight of them use up most of an hour's limit without a token.
#[tokio::test]
#[ignore = "asks GitHub"]
async fn real_repositories() {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let settings = github::Settings {
        api: "https://api.github.com".into(),
        token: std::env::var("TANDEM_GITHUB_TOKEN").ok(),
    };
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("project-review")
        .build()
        .unwrap();
    let hub = github::GitHub {
        http: &http,
        settings: &settings,
    };
    for line in std::env::var("REPOSITORIES").unwrap().lines() {
        let (name, from) = line.split_once(',').unwrap();
        let asked = github::Asked {
            name,
            from: from.parse().unwrap(),
            to: recent(0),
            counted: &[],
            update: false,
            earlier: &[],
            known_as: None,
        };
        let found = github::look(&hub, &asked).await.unwrap();
        println!(
            "{name}: {:?}, {} prints",
            found.facts.map(|f| (
                f.commits,
                f.more,
                f.before,
                f.by_others,
                f.lines,
                f.days.len(),
                f.days.iter().map(|d| d.arrived).sum::<i64>()
            )),
            found.prints.len()
        );
        for f in found.findings {
            println!("   {:?} {}: {}", f.weight, f.id, f.seen);
        }
    }
}
