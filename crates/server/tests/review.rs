// SPDX-License-Identifier: AGPL-3.0-only
//! Tandem Review end to end: a program, the people in it, a project sent and answered, and every way around the rules
//! that somebody could try. Time comes in as events and is counted by the real engine.

mod common;

use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use tandem_server::MIGRATOR;
use uuid::Uuid;

const DAY: i64 = 86_400_000;
const CODE: &str = "https://github.com/juno/kelp-radio";

/// A maker with one hour typed on each project, from two hours ago. An agent ran for the middle twenty minutes.
struct Maker {
    auth: Auth,
    device: Auth,
    events: Events,
    project: Uuid,
}

impl Maker {
    async fn new(h: &Harness, handle: &str) -> Maker {
        let auth = h.sign_in(handle).await;
        let (device, id) = h.pair(&auth).await;
        let project = h.project(&device, "Kelp Radio").await;
        let mut maker = Maker {
            auth,
            device,
            events: Events {
                device: id,
                sequence: 0,
            },
            project,
        };
        let start = maker.work(h, project, 120, 60).await;
        let run = maker.events.run(
            start + 20 * M,
            start + 40 * M,
            project,
            "run-1",
            "claude-code",
            None,
        );
        maker.upload(h, run).await;
        maker
    }

    /// `minutes` of typing on a project, starting `ago` minutes back.
    async fn work(&mut self, h: &Harness, project: Uuid, ago: i64, minutes: i64) -> i64 {
        let start = recent(ago);
        let typed = (0..minutes)
            .map(|i| self.events.typing(start + i * M, M, project))
            .collect();
        self.upload(h, typed).await;
        start
    }

    async fn upload(&self, h: &Harness, events: Vec<Value>) {
        let sent = h
            .post(
                "/api/v1/events/batch",
                &self.device,
                json!({"events": events}),
            )
            .await;
        assert!(sent.status.is_success(), "{}", sent.body);
        assert!(
            statuses(&sent).iter().all(|s| s == "accepted"),
            "{}",
            sent.body
        );
        h.drain().await;
    }

    async fn send(&self, h: &Harness, program: &str, project: Uuid, code: &str) -> Reply {
        let body = json!({"program": program, "project_id": project, "details": details(code)});
        h.post("/api/v1/submissions", &self.auth, body).await
    }

    async fn sent(&self, h: &Harness, id: &str) -> Value {
        let reply = h
            .get(&format!("/api/v1/submissions/{id}"), &self.auth)
            .await;
        assert_eq!(reply.status, 200, "{}", reply.body);
        reply.body
    }
}

fn details(code: &str) -> Value {
    json!({"code_url": code, "demo_url": "https://kelp.example.com", "about": "Radio from the sea floor.",
        "features": ["Pick a station", "Record the tide"], "own_work": true})
}

fn id_of(reply: &Reply) -> String {
    assert_eq!(reply.status, 201, "{}", reply.body);
    reply.body["id"].as_str().unwrap().to_owned()
}

fn refused(reply: &Reply, status: u16, code: &str) {
    assert_eq!(reply.status, status, "{}", reply.body);
    if !code.is_empty() {
        assert_eq!(reply.body["code"], code, "{}", reply.body);
    }
}

/// A program that began a month ago, with a lead called ari and a second reviewer called bee.
async fn program(h: &Harness, boss: &Auth, slug: &str, starts_ms: i64) {
    let reply = h
        .post(
            "/api/v1/programs",
            boss,
            json!({"name": slug.to_uppercase(), "slug": slug, "starts_on": &iso(starts_ms)[..10], "lead": "ari"}),
        )
        .await;
    assert_eq!(reply.status, 204, "{}", reply.body);
    let reply = h
        .send(
            "PUT",
            &format!("/api/v1/programs/{slug}/team"),
            boss,
            json!({"handle": "bee", "role": "reviewer"}).to_string(),
        )
        .await;
    assert_eq!(reply.status, 204, "{}", reply.body);
}

struct Desk {
    h: Harness,
    boss: Auth,
    ari: Auth,
    bee: Auth,
}

async fn desk(db: PgPool) -> Desk {
    let h = Harness::operators(db, &["boss"]);
    let boss = h.sign_in("boss").await;
    let ari = h.sign_in("ari").await;
    let bee = h.sign_in("bee").await;
    program(&h, &boss, "tide", recent(0) - 30 * DAY).await;
    Desk { h, boss, ari, bee }
}

impl Desk {
    async fn case(&self, who: &Auth, id: &str) -> Value {
        let reply = self.h.get(&format!("/api/v1/review/{id}"), who).await;
        assert_eq!(reply.status, 200, "{}", reply.body);
        reply.body
    }

    /// Answers with the version that stands now.
    async fn answer(&self, who: &Auth, id: &str, mut answer: Value) -> Reply {
        let version: i32 =
            sqlx::query_scalar("SELECT version FROM submissions WHERE id = $1::uuid")
                .bind(id)
                .fetch_one(&self.h.state.db)
                .await
                .unwrap();
        answer["version"] = json!(version);
        self.h
            .post(&format!("/api/v1/review/{id}/answer"), who, answer)
            .await
    }

    async fn undo(&self, who: &Auth, id: &str) -> Reply {
        self.h
            .post(&format!("/api/v1/review/{id}/undo"), who, json!({}))
            .await
    }

    /// Six minutes go by.
    async fn settle(&self) {
        for sql in [
            "UPDATE submission_answers SET answered_at = answered_at - interval '6 minutes'",
            "UPDATE submissions SET decided_at = decided_at - interval '6 minutes'",
        ] {
            sqlx::query(sql).execute(&self.h.state.db).await.unwrap();
        }
    }

    async fn queue(&self, who: &Auth) -> [Vec<String>; 3] {
        let reply = self.h.get("/api/v1/review", who).await;
        assert_eq!(reply.status, 200, "{}", reply.body);
        ["waiting", "proposed", "answered"].map(|list| {
            reply.body[list]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| item["id"].as_str().unwrap().to_owned())
                .collect()
        })
    }

    async fn badge(&self, who: &Auth) -> Value {
        self.h.get("/api/v1/me", who).await.body["review"].clone()
    }
}

fn approve() -> Value {
    json!({"action": "approve", "works": [true, true], "message": "The tide recorder is lovely."})
}

fn decline() -> Value {
    json!({"action": "decline", "message": "The demo is somebody else's site."})
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_project_goes_from_sent_to_approved(db: PgPool) {
    let desk = desk(db).await;
    let h = &desk.h;
    let maker = Maker::new(h, "juno").await;

    let list = h.get("/api/v1/programs", &maker.auth).await;
    assert_eq!(list.body[0]["slug"], "tide");
    assert_eq!(list.body[0]["role"], Value::Null);

    let preview = h
        .get(
            &format!("/api/v1/programs/tide/preview?project_id={}", maker.project),
            &maker.auth,
        )
        .await;
    assert_eq!(preview.status, 200, "{}", preview.body);
    let total = preview.body["total_ms"].as_i64().unwrap();
    let days = preview.body["days"].as_array().unwrap();
    let sum = |key: &str| days.iter().map(|d| d[key].as_i64().unwrap()).sum::<i64>();
    assert_eq!(sum("you_ms") + sum("with_ms"), total);
    assert_eq!(sum("with_ms"), 20 * M, "{}", preview.body);

    // The same number the official count gives for the same time.
    let official = h
        .get(
            &format!(
                "/api/v1/projects/{}/time?from={}&to={}",
                maker.project,
                iso(recent(0) - 2 * DAY),
                iso(recent(0)),
            ),
            &maker.auth,
        )
        .await;
    assert_eq!(
        official.body["total_seconds"].as_i64().unwrap(),
        total / 1000,
        "{}",
        official.body
    );

    let id = id_of(&maker.send(h, "tide", maker.project, CODE).await);
    assert_eq!(desk.badge(&desk.ari).await["waiting"], 1);
    assert_eq!(desk.badge(&maker.auth).await["waiting"], Value::Null);
    assert_eq!(desk.queue(&desk.ari).await[0], [id.clone()]);

    let case = desk.case(&desk.ari, &id).await;
    assert_eq!(case["maker"], "juno");
    assert_eq!(case["total_ms"], total);
    assert_eq!(case["earlier"], Value::Null);
    assert_eq!(case["verified"], Value::Null);
    // The maker sees who looked.
    assert_eq!(maker.sent(h, &id).await["opened"][0]["handle"], "ari");

    // More work afterwards doesn't move what was sent.
    let mut maker = maker;
    let project = maker.project;
    maker.work(h, project, 30, 10).await;
    assert_eq!(desk.case(&desk.ari, &id).await["total_ms"], total);

    let mut answer = approve();
    answer["cuts"] = json!([{"minutes": 5, "why": "An open tab with nothing going on"}]);
    refused(&desk.answer(&desk.ari, &id, answer).await, 204, "");

    // Nobody tells the maker for five minutes.
    let waiting = maker.sent(h, &id).await;
    assert_eq!(waiting["state"], "waiting");
    assert_eq!(waiting["counted_ms"], Value::Null);
    assert_eq!(waiting["answers"], json!([]));
    assert_eq!(desk.badge(&maker.auth).await["answered"], 0);

    desk.settle().await;
    assert_eq!(desk.badge(&maker.auth).await["answered"], 1);
    let told = maker.sent(h, &id).await;
    assert_eq!(told["state"], "approved");
    assert_eq!(told["unread"], true);
    assert_eq!(told["counted_ms"], total - 5 * M);
    assert_eq!(told["answers"][0]["detail"]["cuts"][0]["minutes"], 5);
    assert_eq!(desk.badge(&maker.auth).await["answered"], 0);
    assert_eq!(desk.queue(&desk.ari).await[2], [id]);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn time_counts_once(db: PgPool) {
    let desk = desk(db).await;
    let h = &desk.h;
    let mut maker = Maker::new(h, "juno").await;
    program(h, &desk.boss, "moss", recent(0) - 30 * DAY).await;
    let other = h.project(&maker.device, "Kelp Radio copy").await;
    maker.work(h, other, 50, 10).await;

    let id = id_of(&maker.send(h, "tide", maker.project, CODE).await);
    // Not twice in one program, not in another, and not as another project with the same code.
    for (program, project, code) in [
        ("tide", maker.project, CODE),
        ("moss", maker.project, "https://github.com/juno/other"),
        ("moss", other, "https://www.github.com/Juno/Kelp-Radio.git"),
    ] {
        refused(
            &maker.send(h, program, project, code).await,
            409,
            "already_waiting",
        );
    }
    refused(&desk.answer(&desk.ari, &id, approve()).await, 204, "");
    // An approval nobody has announced still holds its place.
    refused(
        &maker.send(h, "moss", maker.project, CODE).await,
        409,
        "already_waiting",
    );
    desk.settle().await;
    for (program, project) in [("tide", maker.project), ("moss", other)] {
        let reply = maker.send(h, program, project, CODE).await;
        refused(&reply, 409, "nothing_new");
    }

    // Say it was approved an hour and ten minutes ago: only what came after it can go in.
    let ended = recent(70);
    sqlx::query("UPDATE submissions SET to_ms = $1")
        .bind(ended)
        .execute(&h.state.db)
        .await
        .unwrap();
    let mut body =
        json!({"program": "moss", "project_id": maker.project, "details": details(CODE)});
    refused(
        &h.post("/api/v1/submissions", &maker.auth, body.clone())
            .await,
        400,
        "",
    );
    body["details"]["whats_new"] = json!("You can now save a station.");
    let update = id_of(&h.post("/api/v1/submissions", &maker.auth, body).await);
    let case = desk.case(&desk.bee, &update).await;
    assert_eq!(case["from_ms"], ended);
    let total = case["total_ms"].as_i64().unwrap();
    assert!((9 * M..=11 * M).contains(&total), "{case}");
    assert_eq!(case["earlier"]["program"], "TIDE");
    assert_eq!(case["whats_new"], "You can now save a station.");

    // If the earlier one turns out to reach further, approving refuses.
    sqlx::query("UPDATE submissions SET to_ms = to_ms + 60000 WHERE id = $1::uuid")
        .bind(&id)
        .execute(&h.state.db)
        .await
        .unwrap();
    refused(
        &desk.answer(&desk.bee, &update, approve()).await,
        409,
        "already_shipped",
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn time_from_before_the_program_never_counts(db: PgPool) {
    let desk = desk(db).await;
    let h = &desk.h;
    let maker = Maker::new(h, "juno").await;
    program(h, &desk.boss, "later", recent(0) + 2 * DAY).await;
    refused(
        &maker.send(h, "later", maker.project, CODE).await,
        409,
        "nothing_new",
    );
    // Closed programs take nothing, and only their team still sees them.
    let closed = h
        .send(
            "PATCH",
            "/api/v1/programs/tide",
            &desk.ari,
            json!({"open": false}).to_string(),
        )
        .await;
    assert_eq!(closed.status, 204, "{}", closed.body);
    refused(
        &maker.send(h, "tide", maker.project, CODE).await,
        409,
        "closed",
    );
    let slugs = |reply: Reply| {
        reply
            .body
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["slug"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        slugs(h.get("/api/v1/programs", &maker.auth).await),
        ["later"]
    );
    assert_eq!(
        slugs(h.get("/api/v1/programs", &desk.bee).await),
        ["later", "tide"]
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn only_the_right_people_get_in(db: PgPool) {
    let desk = desk(db).await;
    let h = &desk.h;
    let maker = Maker::new(h, "juno").await;
    let nosy = h.sign_in("nosy").await;
    let id = id_of(&maker.send(h, "tide", maker.project, CODE).await);

    // Someone from another program is as much a stranger as anyone.
    program(h, &desk.boss, "moss", recent(0) - 30 * DAY).await;
    let put = |who: Auth, handle: &'static str, role: &'static str, program: &'static str| async move {
        h.send(
            "PUT",
            &format!("/api/v1/programs/{program}/team"),
            &who,
            json!({"handle": handle, "role": role}).to_string(),
        )
        .await
    };
    refused(
        &put(desk.ari.clone(), "nosy", "reviewer", "moss").await,
        204,
        "",
    );
    let path = format!("/api/v1/review/{id}");
    for who in [&nosy, &maker.auth, &desk.boss] {
        refused(&h.get(&path, who).await, 404, "");
        refused(&desk.answer(who, &id, approve()).await, 404, "");
        refused(&desk.undo(who, &id).await, 404, "");
        assert!(desk.queue(who).await.iter().all(Vec::is_empty));
    }
    for who in [&nosy, &desk.ari] {
        refused(
            &h.get(&format!("/api/v1/submissions/{id}"), who).await,
            404,
            "",
        );
        refused(
            &h.remove(&format!("/api/v1/submissions/{id}"), who).await,
            404,
            "",
        );
        // Somebody else's project can't be sent either.
        let body =
            json!({"program": "tide", "project_id": maker.project, "details": details(CODE)});
        refused(&h.post("/api/v1/submissions", who, body).await, 404, "");
    }
    // A device or an app is not a person.
    refused(&h.get("/api/v1/review", &maker.device).await, 403, "");
    refused(&h.get("/api/v1/programs", &maker.device).await, 403, "");
    refused(&h.get("/api/v1/review", &Auth::default()).await, 401, "");

    // A reviewer can't run the program, and a maker who joins the team can't answer their own.
    for who in [&desk.bee, &maker.auth] {
        refused(&h.get("/api/v1/programs/tide/team", who).await, 403, "");
        refused(&put(who.clone(), "nosy", "reviewer", "tide").await, 403, "");
        let new =
            json!({"name": "Mine", "slug": "mine", "starts_on": "2026-01-01", "lead": "juno"});
        refused(&h.post("/api/v1/programs", who, new).await, 403, "");
    }
    refused(
        &put(desk.ari.clone(), "juno", "lead", "tide").await,
        204,
        "",
    );
    refused(&h.get(&path, &maker.auth).await, 403, "");
    refused(&desk.answer(&maker.auth, &id, approve()).await, 403, "");
    assert!(desk.queue(&maker.auth).await[0].is_empty());
    assert_eq!(desk.badge(&maker.auth).await["waiting"], 0);

    // Off the team, out of the project.
    assert_eq!(desk.case(&desk.bee, &id).await["maker"], "juno");
    let gone = h.remove("/api/v1/programs/tide/team/bee", &desk.ari).await;
    assert_eq!(gone.status, 204, "{}", gone.body);
    refused(&h.get(&path, &desk.bee).await, 404, "");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_program_always_has_a_lead(db: PgPool) {
    let desk = desk(db).await;
    let h = &desk.h;
    refused(
        &h.remove("/api/v1/programs/tide/team/ari", &desk.ari).await,
        409,
        "last_lead",
    );
    let put = |handle: &str, role: &str| {
        h.send(
            "PUT",
            "/api/v1/programs/tide/team",
            &desk.ari,
            json!({"handle": handle, "role": role}).to_string(),
        )
    };
    refused(&put("ari", "reviewer").await, 409, "last_lead");
    refused(&put("nobody", "reviewer").await, 400, "");
    refused(&put("@Bee", "lead").await, 204, "");
    refused(&put("ari", "reviewer").await, 204, "");
    let team = h.get("/api/v1/programs/tide/team", &desk.boss).await;
    assert_eq!(
        team.body,
        json!([{"handle": "bee", "role": "lead"}, {"handle": "ari", "role": "reviewer"}])
    );
    for (slug, code) in [("tide", 409), ("Tide", 400), ("-a", 400), ("a", 400)] {
        let new = json!({"name": "X", "slug": slug, "starts_on": "2026-01-01", "lead": "ari"});
        refused(&h.post("/api/v1/programs", &desk.boss, new).await, code, "");
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_approval_needs_everything_tried(db: PgPool) {
    let desk = desk(db).await;
    let h = &desk.h;
    let maker = Maker::new(h, "juno").await;
    let id = id_of(&maker.send(h, "tide", maker.project, CODE).await);
    let mut bad = Vec::new();
    for (key, value) in [
        ("works", json!([])),
        ("works", json!([true])),
        ("works", json!([true, false])),
        ("message", json!("  ")),
        ("cuts", json!([{"minutes": 5, "why": ""}])),
        ("cuts", json!([{"minutes": -5, "why": "Giving some back"}])),
        (
            "cuts",
            json!([{"minutes": 600, "why": "All of it, please"}]),
        ),
    ] {
        let mut answer = approve();
        answer[key] = value;
        bad.push(answer);
    }
    bad.push(json!({"action": "fixes", "fixes": []}));
    bad.push(json!({"action": "decline", "message": "no"}));
    for answer in bad {
        let reply = desk.answer(&desk.ari, &id, answer.clone()).await;
        assert_eq!(reply.status, 400, "{answer} {}", reply.body);
    }
    // Agreeing with nobody, and answering what somebody else already answered.
    refused(
        &desk
            .answer(&desk.ari, &id, json!({"action": "agree"}))
            .await,
        409,
        "changed",
    );
    let stale = desk.case(&desk.bee, &id).await["version"].clone();
    refused(&desk.answer(&desk.ari, &id, approve()).await, 204, "");
    let mut late = approve();
    late["version"] = stale;
    let late = h
        .post(&format!("/api/v1/review/{id}/answer"), &desk.bee, late)
        .await;
    refused(&late, 409, "changed");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn fixes_go_back_and_forth(db: PgPool) {
    let desk = desk(db).await;
    let h = &desk.h;
    let mut maker = Maker::new(h, "juno").await;
    let id = id_of(&maker.send(h, "tide", maker.project, CODE).await);
    let before = desk.case(&desk.ari, &id).await["total_ms"]
        .as_i64()
        .unwrap();
    let resend = |who: Auth| {
        let mut details = details(CODE);
        details["features"] = json!(["Pick a station"]);
        let body = json!({"note": "The recorder starts now.", "details": details});
        let path = format!("/api/v1/submissions/{id}/resend");
        async move { h.post(&path, &who, body).await }
    };
    refused(&resend(maker.auth.clone()).await, 409, "not_asked");
    let ask = json!({"action": "fixes", "works": [true, false], "fixes": ["Recording does nothing"], "message": "So close!"});
    refused(&desk.answer(&desk.ari, &id, ask).await, 204, "");
    refused(&resend(maker.auth.clone()).await, 409, "not_asked");
    desk.settle().await;
    let told = maker.sent(h, &id).await;
    assert_eq!(told["state"], "fixes");
    assert_eq!(
        told["answers"][0]["detail"]["fixes"],
        json!(["Recording does nothing"])
    );
    let project = maker.project;
    maker.work(h, project, 20, 10).await;
    refused(&resend(desk.bee.clone()).await, 404, "");
    refused(&resend(maker.auth.clone()).await, 204, "");
    let case = desk.case(&desk.bee, &id).await;
    assert_eq!(case["round"], 2);
    assert_eq!(case["fix_note"], "The recorder starts now.");
    assert_eq!(case["features"], json!(["Pick a station"]));
    // The time spent fixing is in it.
    let after = case["total_ms"].as_i64().unwrap();
    assert!(after >= before + 9 * M, "{before} {after}");
    let queue = h.get("/api/v1/review", &desk.bee).await;
    assert_eq!(queue.body["waiting"][0]["kind"], "fixes");
    let mut yes = approve();
    yes["works"] = json!([true]);
    refused(&desk.answer(&desk.bee, &id, yes).await, 204, "");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn not_accepting_takes_two_people(db: PgPool) {
    let desk = desk(db).await;
    let h = &desk.h;
    let maker = Maker::new(h, "juno").await;
    let id = id_of(&maker.send(h, "tide", maker.project, CODE).await);
    refused(&desk.answer(&desk.ari, &id, decline()).await, 204, "");
    desk.settle().await;
    // The maker hears nothing, and the one who said it can't be the second.
    let waiting = maker.sent(h, &id).await;
    assert_eq!(waiting["state"], "waiting");
    assert_eq!(waiting["answers"], json!([]));
    // Nor from the copy of their data, which has the project itself.
    let export = h.get("/api/v1/export", &maker.auth).await;
    assert_eq!(export.status, 200, "{}", export.body);
    assert_eq!(export.body["sent_projects"][0]["state"], "waiting");
    assert_eq!(export.body["sent_projects"][0]["opened_by"], Value::Null);
    assert!(!export.body.to_string().contains("somebody else's site"));
    refused(
        &desk
            .answer(&desk.ari, &id, json!({"action": "agree"}))
            .await,
        409,
        "same_person",
    );
    assert_eq!(
        desk.queue(&desk.ari).await,
        [vec![], vec![id.clone()], vec![]]
    );
    assert_eq!(desk.queue(&desk.bee).await[0], [id.clone()]);
    assert_eq!(desk.badge(&desk.ari).await["waiting"], 0);

    // Bee sees it differently, so it is simply waiting again.
    let no = json!({"action": "disagree", "message": "It's their own domain."});
    refused(&desk.answer(&desk.bee, &id, no).await, 204, "");
    assert_eq!(desk.queue(&desk.ari).await[0], [id.clone()]);

    // The other way round, and ari agrees.
    refused(&desk.answer(&desk.bee, &id, decline()).await, 204, "");
    refused(&desk.undo(&desk.ari, &id).await, 409, "too_late");
    refused(
        &desk
            .answer(&desk.ari, &id, json!({"action": "agree"}))
            .await,
        204,
        "",
    );
    refused(&desk.undo(&desk.bee, &id).await, 409, "too_late");
    desk.settle().await;
    let told = maker.sent(h, &id).await;
    assert_eq!(told["state"], "declined");
    assert_eq!(told["answers"].as_array().unwrap().len(), 1);
    assert_eq!(
        told["answers"][0]["message"],
        "The demo is somebody else's site."
    );
    refused(
        &maker.send(h, "tide", maker.project, CODE).await,
        409,
        "declined",
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_answer_can_be_undone_until_the_maker_is_told(db: PgPool) {
    let desk = desk(db).await;
    let h = &desk.h;
    let maker = Maker::new(h, "juno").await;
    let id = id_of(&maker.send(h, "tide", maker.project, CODE).await);
    refused(&desk.undo(&desk.ari, &id).await, 409, "too_late");
    refused(&desk.answer(&desk.ari, &id, approve()).await, 204, "");
    assert_eq!(desk.case(&desk.ari, &id).await["can_undo"], true);
    assert_eq!(desk.case(&desk.bee, &id).await["can_undo"], false);
    refused(&desk.undo(&desk.bee, &id).await, 409, "too_late");
    refused(&desk.undo(&desk.ari, &id).await, 204, "");
    let case = desk.case(&desk.ari, &id).await;
    assert_eq!(case["state"], "waiting");
    assert_eq!(case["counted_ms"], Value::Null);
    assert_eq!(case["answers"], json!([]));

    refused(&desk.answer(&desk.ari, &id, approve()).await, 204, "");
    desk.settle().await;
    assert_eq!(desk.case(&desk.ari, &id).await["can_undo"], false);
    refused(&desk.undo(&desk.ari, &id).await, 409, "too_late");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn makers_can_take_it_back(db: PgPool) {
    let desk = desk(db).await;
    let h = &desk.h;
    let maker = Maker::new(h, "juno").await;
    let id = id_of(&maker.send(h, "tide", maker.project, CODE).await);
    let path = format!("/api/v1/submissions/{id}");
    refused(&h.remove(&path, &maker.auth).await, 204, "");
    refused(&h.get(&path, &maker.auth).await, 404, "");
    refused(
        &h.get(&format!("/api/v1/review/{id}"), &desk.ari).await,
        404,
        "taken_back",
    );
    refused(
        &desk.answer(&desk.ari, &id, approve()).await,
        404,
        "taken_back",
    );

    // It can be sent again. Once answered, only the day by day detail can go.
    let id = id_of(&maker.send(h, "tide", maker.project, CODE).await);
    let path = format!("/api/v1/submissions/{id}");
    refused(&desk.answer(&desk.ari, &id, approve()).await, 204, "");
    refused(&h.remove(&path, &maker.auth).await, 409, "being_answered");
    desk.settle().await;
    refused(&h.remove(&path, &maker.auth).await, 204, "");
    let kept = maker.sent(h, &id).await;
    assert_eq!(kept["state"], "approved");
    assert_eq!(kept["days"], Value::Null);
    assert_eq!(desk.case(&desk.ari, &id).await["days"], Value::Null);
    // And the time still can't be sent twice.
    refused(
        &maker.send(h, "tide", maker.project, CODE).await,
        409,
        "nothing_new",
    );

    // Leaving Tandem takes everything along, on both sides of the desk.
    for handle in ["ari", "juno"] {
        sqlx::query("DELETE FROM users WHERE handle = $1")
            .bind(handle)
            .execute(&h.state.db)
            .await
            .unwrap();
    }
    let left: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM submissions) + (SELECT count(*) FROM submission_answers)
           + (SELECT count(*) FROM submission_views)",
    )
    .fetch_one(&h.state.db)
    .await
    .unwrap();
    assert_eq!(left, 0);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_server_with_hack_club_sign_in_wants_a_linked_maker(db: PgPool) {
    let (h, _mock) = hackclub::harness(db).await;
    let maker = Maker::new(&h, "juno").await;
    sqlx::query(
        "INSERT INTO programs (id, slug, name, starts_at_ms) VALUES ($1, 'tide', 'Tide', 0)",
    )
    .bind(Uuid::new_v4())
    .execute(&h.state.db)
    .await
    .unwrap();
    refused(
        &maker.send(&h, "tide", maker.project, CODE).await,
        409,
        "hackclub_needed",
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_hold_needs_a_question_and_an_independent_resolution(db: PgPool) {
    let desk = desk(db).await;
    let h = &desk.h;
    let maker = Maker::new(h, "juno").await;
    let id = id_of(&maker.send(h, "tide", maker.project, CODE).await);
    let ask = json!({"action":"hold","message":"Can you explain which part of this shared project you built?"});
    let release =
        json!({"action":"release","message":"The radio controls are in the linked commits."});
    assert_eq!(
        desk.answer(&desk.ari, &id, json!({"action":"hold","message":"hmm"}))
            .await
            .status,
        400
    );
    assert_eq!(desk.answer(&desk.ari, &id, ask).await.status, 204);
    assert_eq!(desk.badge(&maker.auth).await["answered"], 1);
    let sent = maker.sent(h, &id).await;
    assert_eq!(sent["state"], "held");
    assert_eq!(sent["answers"][0]["action"], "hold");
    assert_eq!(desk.queue(&desk.bee).await[0].len(), 0);
    assert_eq!(
        h.get("/api/v1/review", &desk.bee).await.body["held"][0]["id"],
        id
    );
    refused(
        &maker.send(h, "tide", maker.project, CODE).await,
        409,
        "already_waiting",
    );
    refused(
        &desk.answer(&desk.bee, &id, approve()).await,
        409,
        "changed",
    );
    refused(&desk.undo(&desk.ari, &id).await, 409, "too_late");
    refused(
        &desk.answer(&desk.ari, &id, release.clone()).await,
        409,
        "same_person",
    );
    let path = format!("/api/v1/submissions/{id}/reply");
    let reply = json!({"version":sent["version"],"message":"I built the radio controls."});
    refused(
        &h.post(&path, &desk.ari, reply.clone()).await,
        409,
        "changed",
    );
    assert_eq!(h.post(&path, &maker.auth, reply.clone()).await.status, 204);
    let reviewer_copy = h.get("/api/v1/export", &desk.ari).await;
    assert_eq!(reviewer_copy.status, 200);
    assert!(
        !reviewer_copy
            .body
            .to_string()
            .contains("I built the radio controls")
    );
    let maker_copy = h.get("/api/v1/export", &maker.auth).await;
    assert_eq!(
        maker_copy.body["sent_projects"][0]["answers"][0]["detail"]["reply"],
        reply["message"]
    );
    assert_eq!(
        h.get("/api/v1/review", &desk.bee).await.body["held"][0]["kind"],
        "replied"
    );
    let mut duplicate = reply.clone();
    duplicate["version"] = maker.sent(h, &id).await["version"].clone();
    refused(&h.post(&path, &maker.auth, duplicate).await, 409, "changed");
    let case = desk.case(&desk.bee, &id).await;
    assert_eq!(case["answers"][0]["detail"]["reply"], reply["message"]);
    let mut stale = release.clone();
    stale["version"] = sent["version"].clone();
    refused(
        &h.post(&format!("/api/v1/review/{id}/answer"), &desk.bee, stale)
            .await,
        409,
        "changed",
    );
    assert_eq!(desk.answer(&desk.bee, &id, release).await.status, 204);
    refused(&desk.undo(&desk.bee, &id).await, 409, "too_late");
    let sent = maker.sent(h, &id).await;
    assert_eq!(sent["state"], "waiting");
    assert_eq!(sent["answers"][1]["action"], "release");
    assert_eq!(desk.answer(&desk.bee, &id, approve()).await.status, 204);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn evidence_is_scoped_to_the_submission_and_rechecks_the_original_window(db: PgPool) {
    let desk = desk(db).await;
    let h = &desk.h;
    let mut maker = Maker::new(h, "juno").await;
    let id = id_of(&maker.send(h, "tide", maker.project, CODE).await);
    let path = format!("/api/v1/review/{id}/evidence");
    let case = desk.case(&desk.ari, &id).await;
    let first = h.get(&path, &desk.ari).await;
    assert_eq!(first.status, 200, "{}", first.body);
    assert_eq!(
        first.body["recount"]["total_ms"], case["total_ms"],
        "{}",
        first.body
    );
    assert_eq!(first.body["recount"]["changed_days"], json!([]));
    assert_eq!(first.body["overlaps_approval"], false);
    assert_eq!(h.get(&path, &desk.boss).await.status, 404);
    assert_eq!(h.get(&path, &maker.auth).await.status, 404);
    let other = Maker::new(h, "wren").await;
    program(h, &desk.boss, "moss", recent(0) - 30 * DAY).await;
    let elsewhere = id_of(&other.send(h, "moss", other.project, CODE).await);
    assert_eq!(h.get(&path, &desk.ari).await.body["other_makers"], 0);
    assert_eq!(
        h.send(
            "DELETE",
            &format!("/api/v1/submissions/{elsewhere}"),
            &other.auth,
            String::new()
        )
        .await
        .status,
        204
    );
    id_of(
        &other
            .send(
                h,
                "tide",
                other.project,
                "https://github.com/JUNO/kelp-radio.git",
            )
            .await,
    );
    assert_eq!(h.get(&path, &desk.ari).await.body["other_makers"], 1);
    maker.work(h, maker.project, 40, 10).await;
    let updated = h.get(&path, &desk.ari).await.body;
    assert!(updated["recount"]["total_ms"].as_i64().unwrap() > case["total_ms"].as_i64().unwrap());
    assert_eq!(
        desk.case(&desk.ari, &id).await["total_ms"],
        case["total_ms"]
    );
    sqlx::query("UPDATE submissions SET policy_digest = 'changed' WHERE id=$1::uuid")
        .bind(&id)
        .execute(&h.state.db)
        .await
        .unwrap();
    assert!(h.get(&path, &desk.ari).await.body["recount"].is_null());
    assert_eq!(
        h.send(
            "DELETE",
            &format!("/api/v1/submissions/{id}"),
            &maker.auth,
            String::new()
        )
        .await
        .status,
        204
    );
    assert_eq!(h.get(&path, &desk.ari).await.status, 404);
}
