// SPDX-License-Identifier: AGPL-3.0-only
//! The API against a real PostgreSQL database. Needs DATABASE_URL for a server where sqlx may create test
//! databases.

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use base64::Engine;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use tandem_engine::Policy;
use tandem_server::ingest::MAX_BATCH;
use tandem_server::journal::Journal;
use tandem_server::limits::{ClientAddress, Rate};
use tandem_server::{AppState, Config, MIGRATOR, accounts, app, reconcile, retention, webhooks};
use tower::ServiceExt;
use uuid::Uuid;

const ORIGIN: &str = "https://tandem.test";
const M: i64 = 60_000;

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
    headers: axum::http::HeaderMap,
}

impl Harness {
    fn new(db: PgPool) -> Self {
        let state = AppState::new(db, Config::new(ORIGIN, Policy::strict()).unwrap());
        Harness {
            app: app(state.clone()),
            state,
        }
    }

    async fn send(
        &self,
        method: &str,
        path: &str,
        auth: &Auth,
        content_type: &str,
        body: String,
        extra: &[(&str, &str)],
    ) -> Reply {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, "tandem.test");
        if !body.is_empty() {
            request = request.header(header::CONTENT_TYPE, content_type);
        }
        if let Some(cookie) = &auth.cookie {
            request = request.header(header::COOKIE, cookie);
        }
        if let Some(token) = &auth.bearer {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        if let Some(origin) = auth.origin {
            request = request.header(header::ORIGIN, origin);
        }
        for (name, value) in extra {
            request = request.header(*name, *value);
        }
        let response = self
            .app
            .clone()
            .oneshot(request.body(Body::from(body)).unwrap())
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
        self.send("GET", path, auth, "", String::new(), &[]).await
    }

    async fn post(&self, path: &str, auth: &Auth, body: Value) -> Reply {
        self.send(
            "POST",
            path,
            auth,
            "application/json",
            body.to_string(),
            &[],
        )
        .await
    }

    async fn form(&self, path: &str, fields: &[(&str, &str)]) -> Reply {
        let body = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(fields)
            .finish();
        self.send(
            "POST",
            path,
            &Auth::default(),
            "application/x-www-form-urlencoded",
            body,
            &[],
        )
        .await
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
        assert!(
            reply.headers[header::SET_COOKIE]
                .to_str()
                .unwrap()
                .contains("HttpOnly; SameSite=Lax")
        );
        assert_eq!(
            self.post(
                "/api/v1/auth/login",
                &Auth {
                    origin: Some(ORIGIN),
                    ..Default::default()
                },
                json!({"code": code})
            )
            .await
            .status,
            401,
            "a code works once"
        );
        Auth {
            cookie: Some(cookie),
            origin: Some(ORIGIN),
            ..Default::default()
        }
    }

    /// Pairs a device and returns (device auth, device id).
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

    async fn project(&self, device: &Auth, name: &str) -> Uuid {
        let reply = self
            .post("/api/v1/projects", device, json!({"name": name}))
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

struct Events {
    device: Uuid,
    sequence: u64,
}

impl Events {
    fn event(&mut self, at: i64, kind: &str, actor: &str, project: Uuid, payload: Value) -> Value {
        self.sequence += 1;
        json!({
            "schema_version": 1, "event_id": Uuid::new_v4(), "device_id": self.device, "boot_id": Uuid::from_u128(7),
            "source_id": "vscode", "source_version": "1.0.0", "sequence": self.sequence, "event_type": kind,
            "actor": actor, "actor_basis": "observed_interaction", "project_id": project, "project_basis": "workspace",
            "occurred_at_ms": at, "payload": payload,
        })
    }

    /// A measured stretch of editing.
    fn typing(&mut self, at: i64, ms: i64, project: Uuid) -> Value {
        let mut event = self.event(
            at,
            "human.activity.span",
            "human",
            project,
            json!({"surface": "editor", "activity": "edit"}),
        );
        event["duration_ms"] = json!(ms);
        event
    }
}

fn statuses(reply: &Reply) -> Vec<String> {
    reply.body["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["status"].as_str().unwrap().to_owned())
        .collect()
}

fn recent(minutes_ago: i64) -> i64 {
    chrono::Utc::now().timestamp_millis() - minutes_ago * M
}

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

#[sqlx::test(migrator = "MIGRATOR")]
async fn events_become_one_total_with_evidence(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("builder-one").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "CS2 web port").await;
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };

    let first = events.typing(recent(60), 10 * M, project);
    let heartbeat = events.event(
        recent(40),
        "editor.heartbeat",
        "unknown",
        project,
        json!({"write": true}),
    );
    let mut prompt = events.event(
        recent(39),
        "human.prompt.submit",
        "human",
        project,
        json!({"turn_id": "t"}),
    );
    prompt["payload"]["prompt"] = json!("my secret plan");
    let mut wrong_device = events.typing(recent(30), M, project);
    wrong_device["device_id"] = json!(Uuid::new_v4());
    let future = events.typing(recent(-10), M, project);
    let foreign = events.typing(recent(20), M, Uuid::new_v4());
    let mut conflicting = heartbeat.clone();
    conflicting["payload"]["write"] = json!(false);
    // A third version of one ID adds nothing, even when all three arrive in the same request.
    let mut third = conflicting.clone();
    third["occurred_at_ms"] = json!(third["occurred_at_ms"].as_i64().unwrap() - 1);
    let reply = h.post("/api/v1/events/batch", &device, json!({"events": [first, heartbeat, prompt, wrong_device, future, foreign, first, conflicting, third]})).await;
    assert_eq!(reply.status, 202, "{}", reply.body);
    assert_eq!(
        statuses(&reply),
        [
            "accepted",
            "accepted",
            "rejected",
            "rejected",
            "rejected",
            "rejected",
            "duplicate",
            "conflict",
            "rejected"
        ]
    );
    let stored: i64 =
        sqlx::query_scalar("SELECT count(*) FROM events WHERE envelope::text LIKE '%secret plan%'")
            .fetch_one(&h.state.db)
            .await
            .unwrap();
    assert_eq!(stored, 0, "a rejected prompt is never stored");
    h.drain().await;

    let time = h
        .get(
            &format!("/api/v1/projects/{project}/time?{}", window()),
            &member,
        )
        .await;
    assert_eq!(time.status, 200, "{}", time.body);
    // Ten measured minutes. The conflicted heartbeat counts for neither version.
    assert_eq!(time.body["total_seconds"], 600, "{}", time.body);
    assert_eq!(
        time.body["total_milliseconds"], 600_000,
        "the exact figure travels with the display one"
    );
    assert_eq!(time.body["policy_id"], "strict-v1");
    assert_eq!(
        time.body["metric_definition"],
        "human_productive_time_estimate"
    );
    assert_eq!(time.body["status"], "inconsistent");
    assert_eq!(time.body["provisional"], false);
    assert!(time.body["revision"].as_str().unwrap().starts_with("rev_"));

    let all = h.get(&format!("/api/v1/time?{}", window()), &member).await;
    assert_eq!(all.body["total_seconds"], 600);
    assert_eq!(all.body["total_milliseconds"], 600_000);
    let days = h
        .get(
            &format!("/api/v1/projects/{project}/days?{}", window()),
            &member,
        )
        .await;
    let summed: i64 = days.body["days"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["total_seconds"].as_i64().unwrap())
        .sum();
    assert!((599..=600).contains(&summed), "{}", days.body);
    // The floored days can fall a second short of the total; the millisecond rows cannot.
    let exact: i64 = days.body["days"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["total_milliseconds"].as_i64().unwrap())
        .sum();
    assert_eq!(exact, 600_000, "{}", days.body);
    assert_eq!(
        days.body["total_milliseconds"], exact,
        "the envelope's total is the sum of its days"
    );
    let evidence = h
        .get(
            &format!("/api/v1/projects/{project}/evidence?{}", window()),
            &member,
        )
        .await;
    assert_eq!(
        evidence.body["credit"][0]["code"], "HUMAN_EDIT",
        "{}",
        evidence.body
    );
    assert_eq!(
        evidence.body["credit"][0]["milliseconds"], 600_000,
        "{}",
        evidence.body
    );
    assert_eq!(evidence.body["total_milliseconds"], 600_000);
    assert_eq!(
        evidence.body["reasons"][0]["code"],
        "CONFLICTING_EVENT_PAYLOAD"
    );

    // An empty project has no records, which is not zero.
    let quiet = h.project(&device, "Quiet").await;
    let none = h
        .get(
            &format!("/api/v1/projects/{quiet}/time?{}", window()),
            &member,
        )
        .await;
    assert_eq!(
        (
            none.body["total_seconds"].clone(),
            none.body["status"].clone()
        ),
        (Value::Null, json!("unavailable"))
    );
    assert_eq!(
        none.body["total_milliseconds"].as_i64().unwrap(),
        0,
        "no records is a null figure, not a fabricated one"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn v4_delegation_is_private_and_survives_a_frozen_prefix(db: PgPool) {
    let state = AppState::new(
        db.clone(),
        Config::new(ORIGIN, Policy::strict_v4()).unwrap(),
    );
    let h = Harness {
        app: app(state.clone()),
        state,
    };
    let member = h.sign_in("directed").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "Directed").await;
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    let start = recent(60);
    let mut batch = vec![];
    for (at, kind, payload) in [
        (
            0,
            "human.prompt.submit",
            json!({"turn_id":"p","typed_ms":20000}),
        ),
        (0, "agent.run.start", json!({"harness":"claude-code"})),
        (
            1,
            "agent.tool.start",
            json!({"tool":"test","operation_id":"o1"}),
        ),
        (5, "agent.run.end", json!({"status":"completed"})),
    ] {
        let human = kind == "human.prompt.submit";
        let mut event = events.event(
            start + at * M,
            kind,
            if human { "human" } else { "agent" },
            project,
            payload,
        );
        if !human {
            event["run_id"] = json!("run");
        }
        event["root_task_id"] = json!("task");
        batch.push(event);
    }
    let response = h
        .post("/api/v1/events/batch", &device, json!({"events":batch}))
        .await;
    assert_eq!(response.status, 202, "{}", response.body);
    h.drain().await;
    let path = format!("/api/v1/projects/{project}/analytics?{}", window());
    let before = h.get(&path, &member).await.body;
    assert_eq!(before["proposal"]["policy_id"], "delegated-v5", "{before}");
    assert_eq!(before["proposal"]["delegated_seconds"], 0, "{before}");
    assert_eq!(before["proposal"]["total_seconds"], 20);
    assert_eq!(before["proposal"]["pending_runs"], 0);

    // Only a credited action naming this run unlocks the private estimate.
    let mut edit = events.typing(start + 5 * M + 1000, 10_000, project);
    edit["run_id"] = json!("run");
    edit["root_task_id"] = json!("task");
    assert_eq!(
        h.post("/api/v1/events/batch", &device, json!({"events":[edit]}))
            .await
            .status,
        202
    );
    h.drain().await;
    let before = h.get(&path, &member).await.body;
    let extra = before["proposal"]["delegated_seconds"].as_i64().unwrap();
    assert!((1..10).contains(&extra), "{before}");
    assert_eq!(before["proposal"]["total_seconds"], 30 + extra);
    let overview = format!(
        "/api/v1/overview?edges={},{},{}",
        start - M,
        start + M + 20000,
        start + 6 * M
    );
    let daily = h.get(&overview, &member).await;
    assert_eq!(daily.status, 200, "{}", daily.body);
    let lazy = h
        .get(&format!("{overview}&include_delegated=false"), &member)
        .await;
    assert_eq!(lazy.status, 200, "{}", lazy.body);
    assert_eq!(lazy.body["revision"], daily.body["revision"]);
    assert_eq!(lazy.body["activity"], daily.body["activity"]);
    let mut expected = daily.body["days"].clone();
    for day in expected.as_array_mut().unwrap() {
        day.as_object_mut().unwrap().remove("delegated_ms");
    }
    assert_eq!(lazy.body["days"], expected);
    let explicit = h
        .get(&format!("{overview}&include_delegated=true"), &member)
        .await;
    assert_eq!(explicit.body["days"], daily.body["days"]);
    let delegated: i64 = daily.body["days"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["delegated_ms"].as_i64().unwrap_or(0))
        .sum();
    assert_eq!(
        delegated / 1000,
        before["proposal"]["delegated_seconds"].as_i64().unwrap()
    );
    let published = h
        .get(
            &format!("/api/v1/projects/{project}/time?{}", window()),
            &member,
        )
        .await;
    assert_eq!(published.body["total_seconds"], 30);
    // Cover both an older freeze and one crossing the long operation.
    for boundary in [start - 2 * M, start + 2 * M] {
        sqlx::query("INSERT INTO retention (user_id,frozen_before_ms) SELECT id,$1 FROM users ON CONFLICT (user_id) DO UPDATE SET frozen_before_ms=$1")
        .bind(boundary)
        .execute(&db)
        .await
        .unwrap();
        let mut tx = db.begin().await.unwrap();
        let user: Uuid = sqlx::query_scalar("SELECT id FROM users")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        reconcile::recompute(&h.state, &mut tx, user).await.unwrap();
        tx.commit().await.unwrap();
        assert_eq!(h.get(&path, &member).await.body, before);
    }
    let token = authorize(&h, &member, "time:read analytics:read projects:read", None)
        .await
        .0;
    let seen = h.get(&path, &bearer(&token)).await;
    assert_eq!(seen.status, 200);
    assert!(seen.body.get("proposal").is_none());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_proposal_shows_only_to_its_owner(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("builder-two").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "Agent project").await;
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    let start = recent(200);
    let mut batch = vec![];
    // Work on the task for 30 minutes, direct the agent, let it run for 60, then review.
    let mut design = events.typing(start, 30 * M, project);
    design["root_task_id"] = json!("task");
    batch.push(design);
    let mut direct = events.event(
        start + 30 * M,
        "human.prompt.submit",
        "human",
        project,
        json!({"turn_id": "p"}),
    );
    direct["root_task_id"] = json!("task");
    batch.push(direct);
    for (at, kind, payload) in [
        (
            30,
            "agent.run.start",
            json!({"harness": "claude-code", "model": "claude-opus-5-5"}),
        ),
        (
            31,
            "agent.tool.start",
            json!({"tool": "edit", "operation_id": "o1"}),
        ),
        (
            45,
            "agent.tool.start",
            json!({"tool": "test", "operation_id": "o2"}),
        ),
        (
            59,
            "agent.tool.start",
            json!({"tool": "edit", "operation_id": "o3"}),
        ),
        (
            73,
            "agent.tool.start",
            json!({"tool": "test", "operation_id": "o4"}),
        ),
        (
            87,
            "agent.tool.start",
            json!({"tool": "edit", "operation_id": "o5"}),
        ),
        (90, "agent.run.end", json!({"status": "completed"})),
    ] {
        let mut event = events.event(start + at * M, kind, "agent", project, payload);
        event["run_id"] = json!("run");
        event["root_task_id"] = json!("task");
        batch.push(event);
    }
    let mut review = events.event(
        start + 100 * M,
        "human.intervention",
        "human",
        project,
        json!({"kind": "review"}),
    );
    review["root_task_id"] = json!("task");
    batch.push(review);
    let mut check = events.typing(start + 100 * M, 2 * M, project);
    check["root_task_id"] = json!("task");
    batch.push(check);
    assert_eq!(
        h.post("/api/v1/events/batch", &device, json!({"events": batch}))
            .await
            .status,
        202
    );
    h.drain().await;

    let published = h
        .get(
            &format!("/api/v1/projects/{project}/time?{}", window()),
            &member,
        )
        .await;
    let analytics = h
        .get(
            &format!("/api/v1/projects/{project}/analytics?{}", window()),
            &member,
        )
        .await;
    assert_eq!(analytics.status, 200, "{}", analytics.body);
    assert_eq!(analytics.body["agent_wall_seconds"], 3600);
    assert_eq!(analytics.body["harnesses"][0]["harness"], "claude-code");
    let proposal = &analytics.body["proposal"];
    assert_eq!(proposal["approval"], "shadow");
    // The agent's hour, minus the moments your own input already holds, is within the first hour at 100%.
    let delegated = proposal["delegated_seconds"].as_i64().unwrap();
    assert!((3500..=3600).contains(&delegated), "{proposal}");
    assert_eq!(
        proposal["total_seconds"].as_i64().unwrap(),
        published.body["total_seconds"].as_i64().unwrap() + delegated
    );
    // 30 and 2 minutes of typing, plus at most a short hold after the prompt and the review.
    let human = published.body["total_seconds"].as_i64().unwrap();
    assert!(
        (1920..=1980).contains(&human),
        "the published figure has no agent time: {human}"
    );

    // An app with every read scope never receives the shadow figure (A74).
    let token = authorize(&h, &member, "time:read analytics:read projects:read", None)
        .await
        .0;
    let seen = h
        .get(
            &format!("/api/v1/projects/{project}/analytics?{}", window()),
            &bearer(&token),
        )
        .await;
    assert_eq!(seen.status, 200, "{}", seen.body);
    assert!(seen.body.get("proposal").is_none(), "{}", seen.body);
}

/// Runs the authorization code flow and returns (access token, refresh token, client id, code, verifier).
async fn authorize(
    h: &Harness,
    member: &Auth,
    scope: &str,
    projects: Option<Vec<Uuid>>,
) -> (String, String, String, String, String) {
    let app = h
        .post(
            "/api/v1/apps",
            member,
            json!({"name": "Orchard", "redirect_uris": ["https://orchard.test/callback"]}),
        )
        .await;
    assert_eq!(app.status, 201, "{}", app.body);
    let client = app.body["client_id"].as_str().unwrap().to_owned();
    let verifier = "v".repeat(64);
    let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(Sha256::digest(verifier.as_bytes()));
    let query = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs([
            ("client_id", client.as_str()),
            ("redirect_uri", "https://orchard.test/callback"),
            ("scope", scope),
            ("state", "xyz"),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
        ])
        .finish();
    let consent = h
        .get(&format!("/api/v1/oauth/authorize?{query}"), member)
        .await;
    assert_eq!(consent.status, 200, "{}", consent.body);
    assert_eq!(consent.body["redirect_host"], "orchard.test");
    let mut decision = json!({"client_id": client, "redirect_uri": "https://orchard.test/callback", "scope": scope, "state": "xyz",
        "code_challenge": challenge, "code_challenge_method": "S256", "approve": true});
    if let Some(ids) = projects {
        decision["project_ids"] = json!(ids);
    }
    let decided = h.post("/api/v1/oauth/authorize", member, decision).await;
    assert_eq!(decided.status, 200, "{}", decided.body);
    let redirect = url::Url::parse(decided.body["redirect"].as_str().unwrap()).unwrap();
    let code = redirect
        .query_pairs()
        .find(|(k, _)| k == "code")
        .unwrap()
        .1
        .into_owned();
    assert!(
        redirect
            .query_pairs()
            .any(|(k, v)| k == "state" && v == "xyz")
    );
    let token = h
        .form(
            "/api/v1/oauth/token",
            &[
                ("grant_type", "authorization_code"),
                ("client_id", &client),
                ("code", &code),
                ("redirect_uri", "https://orchard.test/callback"),
                ("code_verifier", &verifier),
            ],
        )
        .await;
    assert_eq!(token.status, 200, "{}", token.body);
    (
        token.body["access_token"].as_str().unwrap().into(),
        token.body["refresh_token"].as_str().unwrap().into(),
        client,
        code,
        verifier,
    )
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn apps_read_only_what_their_grant_allows(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("builder-three").await;
    let (device, _) = h.pair(&member).await;
    let shared = h.project(&device, "Shared").await;
    let private = h.project(&device, "Private").await;

    let (access, refresh, client, code, verifier) =
        authorize(&h, &member, "time:read projects:read", Some(vec![shared])).await;
    let app = bearer(&access);
    let listed = h.get("/api/v1/projects", &app).await;
    assert_eq!(listed.body.as_array().unwrap().len(), 1, "{}", listed.body);
    assert_eq!(
        h.get(
            &format!("/api/v1/projects/{shared}/time?{}", window()),
            &app
        )
        .await
        .status,
        200
    );
    assert_eq!(
        h.get(
            &format!("/api/v1/projects/{private}/time?{}", window()),
            &app
        )
        .await
        .status,
        404
    );
    assert_eq!(
        h.get(
            &format!("/api/v1/projects/{shared}/evidence?{}", window()),
            &app
        )
        .await
        .status,
        403,
        "scope"
    );
    assert_eq!(h.get("/api/v1/devices", &app).await.status, 403);
    assert_eq!(
        h.post("/api/v1/events/batch", &app, json!({"events": []}))
            .await
            .status,
        403,
        "apps can't ingest"
    );
    assert_eq!(
        h.get(&format!("/api/v1/time?{}", window()), &device)
            .await
            .status,
        403,
        "device keys can't read hours"
    );

    // A wrong verifier gets nothing; replaying the used code revokes the whole grant.
    let bad = h
        .form(
            "/api/v1/oauth/token",
            &[
                ("grant_type", "authorization_code"),
                ("client_id", &client),
                ("code", &code),
                ("redirect_uri", "https://orchard.test/callback"),
                ("code_verifier", &"w".repeat(64)),
            ],
        )
        .await;
    assert_eq!(bad.status, 400);
    assert_eq!(bad.body["error"], "invalid_grant");
    assert_eq!(
        h.get("/api/v1/projects", &app).await.status,
        401,
        "code reuse revoked the grant"
    );
    let after = h
        .form(
            "/api/v1/oauth/token",
            &[
                ("grant_type", "refresh_token"),
                ("client_id", &client),
                ("refresh_token", &refresh),
            ],
        )
        .await;
    assert_eq!(after.body["error"], "invalid_grant");
    let _ = verifier;

    // Refresh tokens rotate, and using an old one again revokes the grant.
    let (_, refresh, client, _, _) = authorize(&h, &member, "projects:read", None).await;
    let rotated = h
        .form(
            "/api/v1/oauth/token",
            &[
                ("grant_type", "refresh_token"),
                ("client_id", &client),
                ("refresh_token", &refresh),
            ],
        )
        .await;
    assert_eq!(rotated.status, 200, "{}", rotated.body);
    let fresh = bearer(rotated.body["access_token"].as_str().unwrap());
    assert_eq!(h.get("/api/v1/projects", &fresh).await.status, 200);
    let reused = h
        .form(
            "/api/v1/oauth/token",
            &[
                ("grant_type", "refresh_token"),
                ("client_id", &client),
                ("refresh_token", &refresh),
            ],
        )
        .await;
    assert_eq!(reused.body["error"], "invalid_grant");
    assert_eq!(h.get("/api/v1/projects", &fresh).await.status, 401);

    // The member can revoke at once, and sees what each app last did.
    let (access, ..) = authorize(&h, &member, "projects:read", None).await;
    assert_eq!(
        h.get("/api/v1/projects", &bearer(&access)).await.status,
        200
    );
    let grants = h.get("/api/v1/grants", &member).await;
    let grant = grants.body.as_array().unwrap().last().unwrap().clone();
    assert!(grant["last_used_at"].is_string(), "{grant}");
    let revoked = h
        .send(
            "DELETE",
            &format!("/api/v1/grants/{}", grant["id"].as_str().unwrap()),
            &member,
            "",
            String::new(),
            &[],
        )
        .await;
    assert_eq!(revoked.status, 204);
    assert_eq!(
        h.get("/api/v1/projects", &bearer(&access)).await.status,
        401
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn redirects_and_origins_are_exact(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("builder-four").await;
    for uri in [
        "http://orchard.test/cb",
        "https://a.test/cb#x",
        "javascript:alert(1)",
        "http://localhost/cb",
    ] {
        let reply = h
            .post(
                "/api/v1/apps",
                &member,
                json!({"name": "x", "redirect_uris": [uri]}),
            )
            .await;
        assert_eq!(reply.status, 400, "{uri}");
    }
    assert_eq!(
        h.post(
            "/api/v1/apps",
            &member,
            json!({"name": "x", "redirect_uris": ["http://127.0.0.1:9000/cb"]})
        )
        .await
        .status,
        201
    );
    // A change with the cookie but from another site is refused (CSRF).
    let evil = Auth {
        origin: Some("https://evil.test"),
        ..member.clone()
    };
    assert_eq!(
        h.post(
            "/api/v1/devices/pairing-codes",
            &evil,
            json!({"label": "x"})
        )
        .await
        .status,
        403
    );
    let silent = Auth {
        origin: None,
        ..member.clone()
    };
    assert_eq!(
        h.post(
            "/api/v1/devices/pairing-codes",
            &silent,
            json!({"label": "x"})
        )
        .await
        .status,
        403
    );
    let wrong_host = h
        .app
        .clone()
        .oneshot(
            Request::get("/api/v1/me")
                .header(header::HOST, "other.test")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(wrong_host.status(), 400);
    let me = h.get("/api/v1/me", &member).await;
    assert_eq!(me.headers[header::CACHE_CONTROL], "no-store");
    assert!(me.headers.contains_key(header::STRICT_TRANSPORT_SECURITY));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn measurements_pin_a_figure_that_later_data_cannot_change(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("builder-five").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "Pinned").await;
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    let batch = json!({"events": [events.typing(recent(120), 5 * M, project)]});
    h.post("/api/v1/events/batch", &device, batch).await;
    h.drain().await;
    let window = window();
    let time = h
        .get(
            &format!("/api/v1/projects/{project}/time?{window}"),
            &member,
        )
        .await;
    let (from, to) = (time.body["from"].clone(), time.body["to"].clone());
    let request = json!({"project_id": project, "from": from, "to": to, "expected_revision": time.body["revision"]});
    let create = |key: &'static str, body: Value| {
        let h = &h;
        let member = member.clone();
        async move {
            h.send(
                "POST",
                "/api/v1/measurements",
                &member,
                "application/json",
                body.to_string(),
                &[("idempotency-key", key)],
            )
            .await
        }
    };
    let pinned = create("k1", request.clone()).await;
    assert_eq!(pinned.status, 201, "{}", pinned.body);
    assert_eq!(pinned.body["total_seconds"], 300);
    let again = create("k1", request.clone()).await;
    assert_eq!(again.body["id"], pinned.body["id"]);
    let mut other = request.clone();
    other["to"] = json!("2027-01-01T00:00:00Z");
    assert_eq!(create("k1", other).await.status, 409);
    let mut stale = request.clone();
    stale["expected_revision"] = json!("rev_999");
    assert_eq!(create("k2", stale).await.body["code"], "revision_changed");

    // More work arrives: the current figure grows, the pinned one stays.
    h.post(
        "/api/v1/events/batch",
        &device,
        json!({"events": [events.typing(recent(60), 7 * M, project)]}),
    )
    .await;
    h.drain().await;
    let now = h
        .get(
            &format!("/api/v1/projects/{project}/time?{window}"),
            &member,
        )
        .await;
    assert_eq!(now.body["total_seconds"], 720);
    let kept = h
        .get(
            &format!(
                "/api/v1/measurements/{}",
                pinned.body["id"].as_str().unwrap()
            ),
            &member,
        )
        .await;
    assert_eq!(
        (
            kept.body["total_seconds"].clone(),
            kept.body["superseded"].clone()
        ),
        (json!(300), json!(true))
    );
    let evidence = h
        .get(
            &format!(
                "/api/v1/measurements/{}/evidence",
                pinned.body["id"].as_str().unwrap()
            ),
            &member,
        )
        .await;
    assert_eq!(
        evidence.body["credit"][0]["seconds"], 300,
        "evidence comes from the pinned revision: {}",
        evidence.body
    );

    // Another app can't read the member's own measurement.
    let (access, ..) = authorize(&h, &member, "time:read", None).await;
    assert_eq!(
        h.get(
            &format!(
                "/api/v1/measurements/{}",
                pinned.body["id"].as_str().unwrap()
            ),
            &bearer(&access)
        )
        .await
        .status,
        404
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn members_never_see_each_other_and_deletion_removes_everything(db: PgPool) {
    let h = Harness::new(db);
    let one = h.sign_in("member-one").await;
    let two = h.sign_in("member-two").await;
    let (device_one, id_one) = h.pair(&one).await;
    let (device_two, _) = h.pair(&two).await;
    let project = h.project(&device_one, "Mine").await;
    let mut events = Events {
        device: id_one,
        sequence: 0,
    };
    h.post(
        "/api/v1/events/batch",
        &device_one,
        json!({"events": [events.typing(recent(90), 2 * M, project)]}),
    )
    .await;
    h.drain().await;
    for path in [
        format!("/api/v1/projects/{project}/time?{}", window()),
        format!("/api/v1/projects/{project}"),
        format!("/api/v1/projects/{project}/evidence?{}", window()),
    ] {
        assert_eq!(h.get(&path, &two).await.status, 404, "{path}");
    }
    // Another member's device can't write into this project, or claim this device's ID.
    let mut stolen = Events {
        device: id_one,
        sequence: 9,
    };
    let reply = h
        .post(
            "/api/v1/events/batch",
            &device_two,
            json!({"events": [stolen.typing(recent(5), M, project)]}),
        )
        .await;
    assert_eq!(statuses(&reply), ["rejected"]);

    // The public profile shows only what the member chose.
    let public = h.get("/api/v1/public/member-one", &Auth::default()).await;
    assert_eq!(
        public.body,
        json!({"handle": "member-one", "display_name": "member-one", "projects": []})
    );
    let updated = h
        .send(
            "PATCH",
            "/api/v1/me",
            &one,
            "application/json",
            json!({"public": false, "share_total": true}).to_string(),
            &[],
        )
        .await;
    assert_eq!(updated.status, 204, "{}", updated.body);
    assert_eq!(
        h.get("/api/v1/public/member-one", &Auth::default())
            .await
            .status,
        404
    );

    let export = h.get("/api/v1/export", &one).await;
    assert_eq!(
        export.body["events"].as_array().unwrap().len(),
        1,
        "{}",
        export.body
    );
    let delete = |confirm: &'static str| {
        let h = &h;
        let one = one.clone();
        async move {
            h.send(
                "DELETE",
                "/api/v1/account",
                &one,
                "application/json",
                json!({"confirm": confirm}).to_string(),
                &[],
            )
            .await
            .status
        }
    };
    assert_eq!(delete("member-two").await, 400);
    assert_eq!(delete("member-one").await, 204);
    assert_eq!(h.get("/api/v1/me", &one).await.status, 401);
    assert_eq!(h.get("/api/v1/projects", &device_one).await.status, 401);
    let left: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM events) + (SELECT count(*) FROM credit_spans)",
    )
    .fetch_one(&h.state.db)
    .await
    .unwrap();
    assert_eq!(left, 0);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_restored_backup_deletes_deleted_accounts_again(db: PgPool) {
    let folder = std::env::temp_dir().join(format!("tandem-journal-{}", Uuid::new_v4()));
    let (journal, applied) = Journal::open(&db, &folder).await.unwrap();
    assert_eq!(applied, 0);
    let mut state = AppState::new(db.clone(), Config::new(ORIGIN, Policy::strict()).unwrap());
    state.journal = Some(journal);
    let h = Harness {
        app: app(state.clone()),
        state,
    };
    let member = h.sign_in("leaving-member").await;
    let user: Uuid = sqlx::query_scalar("SELECT id FROM users")
        .fetch_one(&db)
        .await
        .unwrap();
    let deleted = h
        .send(
            "DELETE",
            "/api/v1/account",
            &member,
            "application/json",
            json!({"confirm": "leaving-member"}).to_string(),
            &[],
        )
        .await;
    assert_eq!(deleted.status, 204, "{}", deleted.body);
    // A backup taken before the deletion comes back with the account.
    sqlx::query("INSERT INTO users (id, handle) VALUES ($1, 'leaving-member')")
        .bind(user)
        .execute(&db)
        .await
        .unwrap();
    let (_, applied) = Journal::open(&db, &folder).await.unwrap();
    assert_eq!(applied, 1);
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM users")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(left, 0);
    // A different or emptied folder is refused rather than skipping deletions.
    let other = folder.with_extension("other");
    assert!(Journal::open(&db, &other).await.is_err());
    // A backup older than the journal doesn't know it, and is refused too.
    sqlx::query("DELETE FROM deletion_journal")
        .execute(&db)
        .await
        .unwrap();
    assert!(Journal::open(&db, &folder).await.is_err());
    std::fs::remove_dir_all(&folder).unwrap();
    let _ = std::fs::remove_dir_all(&other);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_database_refuses_overlapping_credit(db: PgPool) {
    let h = Harness::new(db);
    h.sign_in("overlap-check").await;
    let user: Uuid = sqlx::query_scalar("SELECT id FROM users")
        .fetch_one(&h.state.db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO ledgers VALUES ($1, 'strict-v1', 1, 'd', 'e', '\\x00', 'l', 0, '{}', now())",
    )
    .bind(user)
    .execute(&h.state.db)
    .await
    .unwrap();
    // Credit is stored per UTC day since migration 0011, and a chunk refuses two spans that take the same moment.
    sqlx::query("INSERT INTO credit_chunks (user_id, policy_id, day, from_revision, digest) VALUES ($1, 'strict-v1', 0, 1, $2)")
        .bind(user)
        .bind(vec![0u8; 32])
        .execute(&h.state.db)
        .await
        .unwrap();
    let insert = |a: i64, b: i64| {
        let db = h.state.db.clone();
        async move {
            sqlx::query("INSERT INTO credit_chunk_spans (user_id, policy_id, day, from_revision, project_id, span, kind, reason) VALUES ($1, 'strict-v1', 0, 1, $2, int8range($3, $4), 'direct', 'HUMAN_EDIT')")
                .bind(user)
                .bind(Uuid::new_v4())
                .bind(a)
                .bind(b)
                .execute(&db)
                .await
        }
    };
    assert!(insert(0, 10).await.is_ok());
    assert!(insert(10, 20).await.is_ok(), "touching is fine");
    assert!(
        insert(5, 15).await.is_err(),
        "another project can't take the same moment"
    );
    // The view is read-only, so credit can only arrive as chunks.
    assert!(
        sqlx::query("INSERT INTO credit_spans VALUES ($1, 'strict-v1', 1, $2, int8range(0, 5), 'direct', 'HUMAN_EDIT')")
            .bind(user)
            .bind(Uuid::new_v4())
            .execute(&h.state.db)
            .await
            .is_err()
    );
}

type Received = std::sync::Arc<std::sync::Mutex<Vec<(axum::http::HeaderMap, String)>>>;

/// A webhook receiver on this computer that answers 200 and remembers what it got.
async fn receiver() -> (String, Received) {
    let received: Received = Default::default();
    let log = received.clone();
    let app = axum::Router::new().route(
        "/hook",
        axum::routing::post(move |headers: axum::http::HeaderMap, body: String| {
            let log = log.clone();
            async move {
                log.lock().unwrap().push((headers, body));
                StatusCode::OK
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/hook", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, received)
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn apps_hear_signed_changes_only_for_what_they_were_granted(db: PgPool) {
    let mut config = Config::new(ORIGIN, Policy::strict()).unwrap();
    config.webhooks_allow_local = true;
    let state = AppState::new(db, config);
    let h = Harness {
        app: app(state.clone()),
        state,
    };
    let member = h.sign_in("builder-eight").await;
    let (device, device_id) = h.pair(&member).await;
    let shared = h.project(&device, "Shared").await;
    let private = h.project(&device, "Private").await;
    let (access, _, client, ..) = authorize(&h, &member, "time:read", Some(vec![shared])).await;
    let (url, received) = receiver().await;
    let created = h
        .post(
            &format!("/api/v1/apps/{client}/webhooks"),
            &member,
            json!({"url": url}),
        )
        .await;
    assert_eq!(created.status, 201, "{}", created.body);
    let secret = created.body["secret"].as_str().unwrap().to_owned();
    let hook = created.body["id"].as_str().unwrap().to_owned();
    let deliver = || async { while webhooks::run_one(&h.state).await.unwrap() {} };
    let take = || {
        let got: Vec<(axum::http::HeaderMap, String)> =
            received.lock().unwrap().drain(..).collect();
        got.into_iter()
            .map(|(headers, body)| {
                let timestamp: i64 = headers["tandem-timestamp"]
                    .to_str()
                    .unwrap()
                    .parse()
                    .unwrap();
                assert_eq!(
                    headers["tandem-signature"].to_str().unwrap(),
                    webhooks::signature(secret.as_bytes(), timestamp, &body)
                );
                let value: Value = serde_json::from_str(&body).unwrap();
                assert_eq!(headers["tandem-delivery"].to_str().unwrap(), value["id"]);
                value
            })
            .collect::<Vec<_>>()
    };
    deliver().await;
    assert_eq!(take()[0]["type"], "ping");

    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    h.post(
        "/api/v1/events/batch",
        &device,
        json!({"events": [events.typing(recent(60), M, private)]}),
    )
    .await;
    h.drain().await;
    deliver().await;
    assert!(
        take().is_empty(),
        "a project outside the grant says nothing"
    );
    h.post(
        "/api/v1/events/batch",
        &device,
        json!({"events": [events.typing(recent(30), M, shared)]}),
    )
    .await;
    h.drain().await;
    deliver().await;
    let updates = take();
    assert_eq!(updates.len(), 1, "{updates:?}");
    assert_eq!(updates[0]["type"], "project.time.updated");
    assert_eq!(updates[0]["data"]["project_ids"], json!([shared]));
    assert!(
        !updates[0].to_string().contains("seconds"),
        "no figures in the body"
    );

    // A pinned figure that later data changes is announced once.
    let time = h
        .get(
            &format!("/api/v1/projects/{shared}/time?{}", window()),
            &bearer(&access),
        )
        .await;
    assert_eq!(time.status, 200, "{}", time.body);
    let mine = h
        .post(
            "/api/v1/measurements",
            &member,
            json!({"project_id": shared, "from": time.body["from"], "to": time.body["to"]}),
        )
        .await;
    assert_eq!(mine.status, 201);
    // Simulate a corrected event in this fixture. The span moves to yesterday
    // without changing the project's lifetime total or number of intervals.
    sqlx::query("DELETE FROM events WHERE project_id=$1")
        .bind(shared)
        .execute(&h.state.db)
        .await
        .unwrap();
    let corrected = events.typing(recent(24 * 60 + 30), M, shared);
    assert_eq!(
        h.post(
            "/api/v1/events/batch",
            &device,
            json!({"events":[corrected]})
        )
        .await
        .status,
        202
    );
    h.drain().await;
    deliver().await;
    let moved = take();
    assert_eq!(moved.len(), 1, "{moved:?}");
    assert_eq!(moved[0]["type"], "project.time.updated");
    assert_eq!(moved[0]["data"]["project_ids"], json!([shared]));
    let pinned = h
        .get(
            &format!(
                "/api/v1/measurements/{}/evidence",
                mine.body["id"].as_str().unwrap()
            ),
            &member,
        )
        .await;
    assert_eq!(pinned.body["credit"][0]["seconds"], 60);

    h.post(
        "/api/v1/events/batch",
        &device,
        json!({"events": [events.typing(recent(20), M, shared)]}),
    )
    .await;
    h.drain().await;
    deliver().await;
    let kinds: Vec<String> = take()
        .iter()
        .map(|v| v["type"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        kinds,
        ["project.time.updated"],
        "the member's own measurement isn't announced to apps"
    );

    let grant = h.get("/api/v1/grants", &member).await.body[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let revoked = h
        .send(
            "DELETE",
            &format!("/api/v1/grants/{grant}"),
            &member,
            "",
            String::new(),
            &[],
        )
        .await;
    assert_eq!(revoked.status, 204);
    assert_eq!(
        h.get("/api/v1/projects", &bearer(&access)).await.status,
        401
    );
    deliver().await;
    let last = take();
    assert_eq!(
        (last[0]["type"].as_str(), &last[0]["data"]),
        (Some("grant.revoked"), &json!({"grant_id": grant}))
    );

    let log = h
        .get(&format!("/api/v1/webhooks/{hook}/deliveries"), &member)
        .await;
    assert_eq!(log.body.as_array().unwrap().len(), 5, "{}", log.body);
    assert!(
        log.body
            .as_array()
            .unwrap()
            .iter()
            .all(|d| d["delivered_at"].is_string()),
        "{}",
        log.body
    );

    // Under the normal settings, a receiver on this computer is refused and retried later.
    let strict = AppState::new(
        h.state.db.clone(),
        Config::new(ORIGIN, Policy::strict()).unwrap(),
    );
    assert_eq!(
        h.post(&format!("/api/v1/webhooks/{hook}/ping"), &member, json!({}))
            .await
            .status,
        202
    );
    assert!(webhooks::run_one(&strict).await.unwrap());
    assert!(take().is_empty());
    let log = h
        .get(&format!("/api/v1/webhooks/{hook}/deliveries"), &member)
        .await;
    assert_eq!(log.body[0]["delivered_at"], Value::Null);
    assert!(log.body[0]["last_error"].is_string(), "{}", log.body[0]);
    let strict_create = Harness {
        app: app(strict.clone()),
        state: strict,
    };
    let refused = strict_create
        .post(
            &format!("/api/v1/apps/{client}/webhooks"),
            &member,
            json!({"url": url}),
        )
        .await;
    assert_eq!(refused.status, 400, "{}", refused.body);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_wakatime_plugin_works_with_one_key_and_stores_no_paths(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("builder-seven").await;
    let key = h
        .post(
            "/api/v1/devices/wakatime-keys",
            &member,
            json!({"label": "Editors"}),
        )
        .await;
    assert_eq!(key.status, 201, "{}", key.body);
    assert_eq!(
        key.body["api_url"],
        format!("{ORIGIN}/api/compat/wakatime/v1")
    );
    let api_key = key.body["api_key"].as_str().unwrap().to_owned();
    assert!(
        Uuid::parse_str(&api_key).is_ok_and(|k| k.get_version_num() == 4),
        "plugins require a UUID v4"
    );
    let basic = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(&api_key)
    );
    let agent = "wakatime/v1.90.0 (linux) go1.22 vscode/1.99 vscode-wakatime/25.0.0";
    let start = chrono::Utc::now().timestamp() - 600;
    let beats: Vec<Value> = (0..4)
        .map(|i| json!({"time": start + i * 60, "entity": "/home/me/clients/acme/secret.rs", "type": "file",
            "project": "orchard", "branch": "private-branch", "language": "Rust", "is_write": true, "lineno": 12}))
        .chain([json!({"time": start + 250, "project": "orchard", "category": "ai coding", "is_write": true})])
        .collect();
    let send = |body: String| {
        let h = &h;
        let basic = basic.clone();
        async move {
            h.send(
                "POST",
                "/api/compat/wakatime/v1/users/current/heartbeats.bulk",
                &Auth::default(),
                "application/json",
                body,
                &[("authorization", &basic), ("user-agent", agent)],
            )
            .await
        }
    };
    let reply = send(Value::Array(beats.clone()).to_string()).await;
    assert_eq!(reply.status, 201, "{}", reply.body);
    let statuses: Vec<i64> = reply.body["responses"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r[1].as_i64().unwrap())
        .collect();
    assert_eq!(statuses, [201, 201, 201, 201, 202]);
    // The offline queue sent twice adds nothing.
    assert_eq!(send(Value::Array(beats).to_string()).await.status, 201);
    let stored: Vec<String> = sqlx::query_scalar("SELECT envelope::text FROM events")
        .fetch_all(&h.state.db)
        .await
        .unwrap();
    assert_eq!(stored.len(), 4);
    for text in &stored {
        for secret in ["secret", "acme", "private-branch", "lineno", "entity"] {
            assert!(!text.contains(secret), "{secret} was stored: {text}");
        }
        assert!(text.contains("\"editor\": \"vscode\""), "{text}");
    }
    h.drain().await;
    let today = h
        .send(
            "GET",
            "/api/compat/wakatime/v1/users/current/statusbar/today",
            &Auth::default(),
            "",
            String::new(),
            &[("authorization", &basic)],
        )
        .await;
    assert_eq!(today.status, 200, "{}", today.body);
    // Three minutes of one-minute gaps, estimated from heartbeats. (Near UTC midnight some fall on yesterday.)
    let seconds = today.body["data"]["grand_total"]["total_seconds"]
        .as_i64()
        .unwrap();
    assert!(
        seconds == 180
            || start.div_euclid(86_400) != chrono::Utc::now().timestamp().div_euclid(86_400),
        "{}",
        today.body
    );
    let projects = h.get("/api/v1/projects", &member).await;
    assert_eq!(projects.body[0]["name"], "orchard");
    let evidence = h
        .get(
            &format!(
                "/api/v1/projects/{}/evidence?{}",
                projects.body[0]["id"].as_str().unwrap(),
                window()
            ),
            &member,
        )
        .await;
    assert_eq!(
        evidence.body["credit"][0]["code"], "LEGACY_HEARTBEAT",
        "{}",
        evidence.body
    );

    // The key does nothing outside the compatibility routes, and other keys don't work inside them.
    assert_eq!(
        h.get("/api/v1/projects", &bearer(&api_key)).await.status,
        401
    );
    let (device, _) = h.pair(&member).await;
    assert_eq!(
        h.get(
            "/api/compat/wakatime/v1/users/current/statusbar/today",
            &device
        )
        .await
        .status,
        401
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn retention_deletes_events_and_keeps_every_total(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("builder-six").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "Long running").await;
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    const DAY: i64 = 24 * 60;
    let batch = json!({"events": [events.typing(recent(10 * DAY), 20 * M, project), events.typing(recent(60), 5 * M, project)]});
    h.post("/api/v1/events/batch", &device, batch).await;
    h.drain().await;
    let wide = {
        let now = chrono::Utc::now();
        let iso =
            |t: chrono::DateTime<chrono::Utc>| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        format!(
            "from={}&to={}",
            iso(now - chrono::Duration::days(60)),
            iso(now + chrono::Duration::hours(1))
        )
    };
    let time_path = format!("/api/v1/projects/{project}/time?{wide}");
    let before = h.get(&time_path, &member).await;
    assert_eq!(before.body["total_seconds"], 1500, "{}", before.body);
    let pinned = h
        .post(
            "/api/v1/measurements",
            &member,
            json!({"project_id": project, "from": before.body["from"], "to": before.body["to"]}),
        )
        .await;
    assert_eq!(pinned.status, 201, "{}", pinned.body);

    // Run retention as if 29 days had passed: the older work is now past the backfill window.
    let later = chrono::Utc::now().timestamp_millis() + 29 * DAY * M;
    let summary = retention::expire(&h.state, later).await.unwrap();
    assert_eq!((summary.members, summary.events_deleted), (1, 1));
    let after = h.get(&time_path, &member).await;
    assert_eq!(after.body["total_seconds"], 1500, "{}", after.body);
    assert_eq!(after.body["status"], before.body["status"]);
    let evidence = h
        .get(
            &format!("/api/v1/projects/{project}/evidence?{wide}"),
            &member,
        )
        .await;
    assert_eq!(
        evidence.body["reasons"][0]["code"], "RETENTION_EXPIRED",
        "{}",
        evidence.body
    );
    assert_eq!(evidence.body["credit"][0]["seconds"], 1500);

    // Running again changes nothing, and new work still adds on top of the frozen history.
    assert_eq!(
        retention::expire(&h.state, later)
            .await
            .unwrap()
            .events_deleted,
        0
    );
    h.post(
        "/api/v1/events/batch",
        &device,
        json!({"events": [events.typing(recent(30), 3 * M, project)]}),
    )
    .await;
    h.drain().await;
    assert_eq!(h.get(&time_path, &member).await.body["total_seconds"], 1680);
    let kept = h
        .get(
            &format!(
                "/api/v1/measurements/{}",
                pinned.body["id"].as_str().unwrap()
            ),
            &member,
        )
        .await;
    assert_eq!(kept.body["total_seconds"], 1500, "{}", kept.body);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn guessing_sign_in_codes_is_slowed_per_visitor(db: PgPool) {
    let mut config = Config::new(ORIGIN, Policy::strict()).unwrap();
    config.client_address = ClientAddress::Forwarded;
    let state = AppState::new(db, config);
    let h = Harness {
        app: app(state.clone()),
        state,
    };
    let attempt = |forwarded: &'static str| {
        let h = &h;
        async move {
            h.send(
                "POST",
                "/api/v1/auth/login",
                &Auth {
                    origin: Some(ORIGIN),
                    ..Default::default()
                },
                "application/json",
                json!({"code": "tdl_wrong"}).to_string(),
                &[("x-forwarded-for", forwarded)],
            )
            .await
        }
    };
    for _ in 0..20 {
        assert_eq!(attempt("203.0.113.5").await.status, 401);
    }
    let blocked = attempt("203.0.113.5").await;
    assert_eq!(blocked.status, 429, "{}", blocked.body);
    assert_eq!(blocked.body["code"], "rate_limited");
    assert!(blocked.headers.contains_key(header::RETRY_AFTER));
    assert!(
        blocked
            .headers
            .contains_key(header::CONTENT_SECURITY_POLICY)
    );
    // Only the entry the proxy appended counts, so a made-up one can't borrow a fresh bucket.
    assert_eq!(attempt("198.51.100.1, 203.0.113.5").await.status, 429);
    assert_eq!(attempt("203.0.113.9").await.status, 401, "someone else");
    assert_eq!(h.get("/healthz", &Auth::default()).await.status, 200);
    assert_eq!(h.get("/health", &Auth::default()).await.status, 200);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_overview_separates_work_with_your_agent_from_agent_alone(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("builder-nine").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "Week").await;
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    // Ten minutes of typing; the agent runs from minute 5 to minute 25.
    let start = recent(180);
    let mut batch = vec![events.typing(start, 10 * M, project)];
    for (at, kind) in [(5, "agent.run.start"), (25, "agent.run.end")] {
        let payload = if kind == "agent.run.start" {
            json!({"harness": "claude-code"})
        } else {
            json!({"status": "completed"})
        };
        let mut event = events.event(start + at * M, kind, "agent", project, payload);
        event["run_id"] = json!("r");
        batch.push(event);
    }
    let sent = h
        .post("/api/v1/events/batch", &device, json!({"events": batch}))
        .await;
    assert_eq!(
        statuses(&sent),
        ["accepted", "accepted", "accepted"],
        "{}",
        sent.body
    );
    h.drain().await;
    let edges = format!(
        "{},{},{}",
        recent(25 * 60),
        recent(3 * 60 + 30),
        chrono::Utc::now().timestamp_millis()
    );
    let overview = h
        .get(&format!("/api/v1/overview?edges={edges}"), &member)
        .await;
    assert_eq!(overview.status, 200, "{}", overview.body);
    let days = overview.body["days"].as_array().unwrap();
    assert_eq!(days.len(), 1, "{}", overview.body);
    let day = &days[0];
    assert_eq!(day["day"], 1);
    assert_eq!(day["seconds"], 600, "{day}");
    assert_eq!(day["counted_ms"], 600_000, "{day}");
    assert_eq!(day["with_agent_seconds"], 300, "{day}");
    assert_eq!(day["agent_alone_seconds"], 900, "{day}");
    let clock = &overview.body["activity"][1];
    assert_eq!(clock["credit_by_reason_ms"]["HUMAN_EDIT"], 600_000);
    assert_eq!(clock["agent_wall_ms"], 1_200_000);
    assert_eq!(clock["overlap_ms"], 300_000);
    assert_eq!(clock["combined_activity_ms"], 1_500_000);
    assert_eq!(clock["partition"]["agent_only_ms"], 900_000);
    assert_eq!(clock["partition"]["human_only_ms"], 300_000);
    assert_eq!(clock["partition"]["same_project_overlap_ms"], 300_000);
    assert_eq!(clock["partition"]["cross_project_only_ms"], 0);
    assert_eq!(clock["partition"]["credited_ms"], 600_000);
    assert_eq!(overview.body["basis"]["scope"], "account");
    assert_eq!(
        overview.body["basis"]["edges_ms"][1],
        edges.split(',').nth(1).unwrap().parse::<i64>().unwrap()
    );
    assert_eq!(
        overview.body["basis"]["metric_definition"],
        "human_productive_time_estimate"
    );
    assert!(overview.body["basis"]["snapshot_id"].is_string());
    assert_eq!(overview.body["sources"][0]["source_id"], "vscode");
    assert!(overview.body["last_activity_at"].is_string());

    // The same day as a timeline: its pieces add up to the overview's figures and counted pieces don't overlap.
    let day = format!(
        "{},{}",
        recent(25 * 60),
        recent(60) // one day, ending after the agent stopped
    );
    let timeline = h
        .get(&format!("/api/v1/timeline?edges={day}"), &member)
        .await;
    assert_eq!(timeline.status, 200, "{}", timeline.body);
    let segments = timeline.body["segments"].as_array().unwrap();
    let total = |kind: &str| -> i64 {
        segments
            .iter()
            .filter(|s| s["kind"] == kind)
            .map(|s| s["end_ms"].as_i64().unwrap() - s["start_ms"].as_i64().unwrap())
            .sum::<i64>()
            / 1000
    };
    assert_eq!(total("you") + total("with_agent"), days[0]["seconds"]);
    assert_eq!(total("with_agent"), days[0]["with_agent_seconds"]);
    assert_eq!(total("agent_alone"), days[0]["agent_alone_seconds"]);
    assert!(total("agent_alone") > 0);
    assert_eq!(
        h.get(&format!("/api/v1/timeline?edges={edges}"), &member)
            .await
            .status,
        400,
        "two days"
    );
    for bad in ["1", "5,4", "0,200000000", "a,b"] {
        assert_eq!(
            h.get(&format!("/api/v1/overview?edges={bad}"), &member)
                .await
                .status,
            400,
            "{bad}"
        );
    }
    // Apps and devices don't get the dashboard view.
    let (access, ..) = authorize(&h, &member, "time:read analytics:read", None).await;
    assert_eq!(
        h.get(&format!("/api/v1/overview?edges={edges}"), &bearer(&access))
            .await
            .status,
        403
    );
    assert_eq!(
        h.get(&format!("/api/v1/overview?edges={edges}"), &device)
            .await
            .status,
        403
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_failing_check_worked_through_is_shown_only_to_its_owner(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("builder-ten").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "Cart").await;
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    // A failure, then two minutes of your editing, then the same check passes.
    let start = recent(60);
    let check = |outcome: &str| json!({"outcome": outcome, "tool": "npm test", "target": "t1", "broad": true});
    let mut batch = vec![
        events.event(start, "test.result", "unknown", project, check("fail")),
        events.typing(start + M, 2 * M, project),
        events.event(
            start + 2 * M,
            "artifact.change",
            "human",
            project,
            json!({"category": "source"}),
        ),
        events.event(
            start + 4 * M,
            "test.result",
            "unknown",
            project,
            check("pass"),
        ),
    ];
    // An ID that arrives twice with different contents is trusted in neither copy.
    let mut forged = events.event(
        start + 5 * M,
        "test.result",
        "unknown",
        project,
        check("fail"),
    );
    forged["payload"]["tool"] = json!("tsc");
    batch.push(forged.clone());
    forged["payload"]["outcome"] = json!("ran");
    batch.push(forged);
    let sent = h
        .post("/api/v1/events/batch", &device, json!({"events": batch}))
        .await;
    assert_eq!(
        statuses(&sent)[4..],
        ["accepted", "conflict"],
        "{}",
        sent.body
    );
    h.drain().await;

    let path = format!(
        "/api/v1/problem-loops?edges={},{}",
        recent(120),
        chrono::Utc::now().timestamp_millis()
    );
    let reply = h.get(&path, &member).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    let loops = reply.body["loops"].as_array().unwrap();
    assert_eq!(loops.len(), 1, "{}", reply.body);
    assert_eq!(loops[0]["tool"], "npm test");
    assert_eq!(loops[0]["solved"], true);
    assert_eq!(loops[0]["your_attempts"], 1);
    assert_eq!(loops[0]["runs"][1]["edits"], 1);
    assert_eq!(loops[0]["runs"][1]["by"], "you");
    // Your time inside the loop is what the ledger counted there, never more than the loop lasted.
    let yours = reply.body["your_seconds"].as_i64().unwrap();
    assert!((120..=240).contains(&yours), "{}", reply.body);
    assert_eq!(loops[0]["your_ms"].as_i64().unwrap() / 1000, yours);

    // It changes no figure, and no app or device can read it.
    let total = h.get(&format!("/api/v1/time?{}", window()), &member).await;
    assert!(total.body["total_seconds"].as_i64().unwrap() >= yours);
    let (access, ..) = authorize(&h, &member, "time:read analytics:read", None).await;
    for auth in [bearer(&access), device] {
        assert_eq!(h.get(&path, &auth).await.status, 403);
    }
    let other = h.sign_in("builder-eleven").await;
    assert_eq!(h.get(&path, &other).await.body["loops"], json!([]));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_dashboard_is_served_beside_the_api(db: PgPool) {
    let dir = std::env::temp_dir().join(format!("tandem-dash-{}", Uuid::new_v4()));
    std::fs::create_dir_all(dir.join("_app/immutable")).unwrap();
    std::fs::write(dir.join("200.html"), "<!doctype html><title>shell</title>").unwrap();
    std::fs::write(
        dir.join("sessions.html"),
        "<!doctype html><title>own</title>",
    )
    .unwrap();
    std::fs::write(dir.join("_app/immutable/app.js"), "export {}").unwrap();
    std::fs::write(dir.join("_app/immutable/app.js.gz"), "gzipped").unwrap();
    let mut config = Config::new(ORIGIN, Policy::strict()).unwrap();
    config.dashboard = Some(dir.clone());
    let state = AppState::new(db, config);
    let h = Harness {
        app: app(state.clone()),
        state,
    };
    let page = h.get("/projects/anything", &Auth::default()).await;
    assert_eq!(page.status, 200);
    assert!(page.body.as_str().unwrap().contains("shell"));
    assert_eq!(page.headers[header::CACHE_CONTROL], "no-cache");
    assert!(
        page.headers[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .contains("frame-ancestors 'none'")
    );
    assert!(page.headers.contains_key(header::X_CONTENT_TYPE_OPTIONS));
    // A page with a start file of its own gets that one, with a query too. Pages below it still get the shell.
    for (path, title) in [
        ("/sessions", "own"),
        ("/sessions?day=2026-12-30", "own"),
        ("/sessions/one", "shell"),
    ] {
        let page = h.get(path, &Auth::default()).await;
        assert_eq!(page.status, 200);
        assert!(page.body.as_str().unwrap().contains(title), "{path}");
        assert_eq!(page.headers[header::CACHE_CONTROL], "no-cache");
    }
    let script = h.get("/_app/immutable/app.js", &Auth::default()).await;
    assert!(
        script.headers[header::CACHE_CONTROL]
            .to_str()
            .unwrap()
            .contains("immutable")
    );
    // A browser that accepts it gets the copy the build compressed.
    let asked = axum::http::Request::get("/_app/immutable/app.js")
        .header(header::HOST, "tandem.test")
        .header(header::ACCEPT_ENCODING, "gzip")
        .body(axum::body::Body::empty())
        .unwrap();
    let small = tower::ServiceExt::oneshot(h.app.clone(), asked)
        .await
        .unwrap();
    assert_eq!(small.headers()[header::CONTENT_ENCODING], "gzip");
    // The API reference is the same shell at another path, under the same policy.
    let docs = h.get("/docs", &Auth::default()).await;
    assert_eq!(docs.status, 200);
    assert!(docs.body.as_str().unwrap().contains("shell"));
    let csp = docs.headers[header::CONTENT_SECURITY_POLICY]
        .to_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        csp,
        "frame-ancestors 'none'; base-uri 'self'; object-src 'none'; form-action 'self'"
    );
    assert!(
        !csp.contains("unsafe-inline") && !csp.contains("unsafe-eval"),
        "the page policy was widened: {csp}"
    );
    // The page reads the document from this same origin, so no CDN and no wider connect-src is needed.
    let document = h.get("/api/v1/openapi.json", &Auth::default()).await;
    assert_eq!(document.status, 200, "{}", document.body);
    assert!(document.body["paths"]["/api/v1/events/batch"].is_object());
    assert!(document.body["paths"]["/api/compat/wakatime/v1/users/current/durations"].is_object());
    let missing = h.get("/api/v1/nothing", &Auth::default()).await;
    assert_eq!(
        (missing.status, missing.body["code"].clone()),
        (StatusCode::NOT_FOUND, json!("not_found"))
    );
    let me = h.get("/api/v1/me", &Auth::default()).await;
    assert_eq!(me.status, 401);
    assert!(
        me.headers[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .contains("default-src 'none'")
    );
    assert_eq!(
        h.get("/..%2f..%2fetc%2fpasswd", &Auth::default())
            .await
            .body
            .as_str()
            .map(|s| s.contains("root:")),
        Some(false)
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_openapi_document_lists_the_routes_and_keeps_review_to_people() {
    let (_, doc) = tandem_server::api();
    let paths: Vec<&String> = doc.paths.paths.keys().collect();
    for expected in [
        "/api/v1/events/batch",
        "/api/v1/projects/{id}/time",
        "/api/v1/measurements",
        "/api/v1/oauth/token",
        "/api/v1/stream",
    ] {
        assert!(
            paths.iter().any(|p| *p == expected),
            "{expected} missing from {paths:?}"
        );
    }
    // Only names in the path template are path parameters; the rest are query parameters.
    let json: Value = serde_json::from_str(&doc.to_json().unwrap()).unwrap();
    for (path, operations) in json["paths"].as_object().unwrap() {
        for operation in operations.as_object().unwrap().values() {
            // Sending and answering projects takes a signed-in person, never an app's token or a computer's key.
            if ["/programs", "/submissions", "/review"]
                .iter()
                .any(|part| path.contains(part))
            {
                assert_eq!(operation["security"], json!([{"session": []}]), "{path}");
            }
            for parameter in operation["parameters"].as_array().into_iter().flatten() {
                if parameter["in"] == "path" {
                    let name = parameter["name"].as_str().unwrap();
                    assert!(path.contains(&format!("{{{name}}}")), "{path} {name}");
                }
            }
        }
    }
    // A duplicated operationId makes the generated client point one route at another's types, so each is unique.
    let mut ids: Vec<&str> = json["paths"]
        .as_object()
        .unwrap()
        .values()
        .flat_map(|operations| operations.as_object().unwrap().values())
        .filter_map(|operation| operation["operationId"].as_str())
        .collect();
    let unique: std::collections::BTreeSet<&str> = ids.iter().copied().collect();
    assert_eq!(ids.len(), unique.len(), "duplicated operationIds: {ids:?}");
    ids.sort_unstable();
    assert!(
        unique.contains("create_evidence_request") && unique.contains("list_evidence_requests"),
        "evidence routes missing: {ids:?}"
    );
    // Two `ToSchema` types with the same name share one component, so one route silently describes the other's body.
    let mut declared: Vec<(String, String)> = Vec::new();
    for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        let file = path.file_name().unwrap().to_string_lossy().into_owned();
        let source = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = source.lines().collect();
        for (at, line) in lines.iter().enumerate() {
            if !line.starts_with("#[derive(") || !line.contains("ToSchema") {
                continue;
            }
            // The derived type is the first declaration after the attribute; enums register a component too.
            let name = lines[at + 1..].iter().take(8).find_map(|next| {
                let trimmed = next.trim();
                let rest = [
                    "pub struct ",
                    "struct ",
                    "pub enum ",
                    "enum ",
                    "pub union ",
                    "union ",
                ]
                .iter()
                .find_map(|kw| trimmed.strip_prefix(kw))?;
                let name = rest
                    .split(['<', '(', '{', ' ', ':'])
                    .next()
                    .filter(|n| !n.is_empty())?;
                Some(name.to_owned())
            });
            if let Some(name) = name {
                declared.push((name, file.clone()));
            }
        }
    }
    let mut sorted = declared.clone();
    sorted.sort();
    let clash = sorted
        .windows(2)
        .filter(|w| w[0].0 == w[1].0)
        .map(|w| (w[0].0.clone(), w[0].1.clone(), w[1].1.clone()))
        .collect::<Vec<_>>();
    assert!(clash.is_empty(), "duplicate schema names: {clash:?}");
    assert!(
        declared.iter().any(|(n, _)| n == "EvidenceDecision")
            && declared.iter().any(|(n, _)| n == "Decision"),
        "the scanner found too little: {declared:?}"
    );
    assert!(
        Config::new(ORIGIN, Policy::diminishing()).is_err(),
        "a shadow policy can't be published"
    );
}

/// A client that was offline gathers what it missed and sends it in one go. Over the limit, the batch is refused whole:
/// a retry after a lost response can never leave half of it stored. At the limit it is taken, all of it.
#[sqlx::test(migrator = "MIGRATOR")]
async fn a_batch_over_the_limit_is_refused_without_storing_any_of_it(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("oversized").await;
    let (device, id) = h.pair(&member).await;
    let project = h.project(&device, "Queue").await;
    let mut events = Events {
        device: id,
        sequence: 0,
    };
    let over = (0..=MAX_BATCH)
        .map(|i| events.typing(recent(1 + i as i64 % 30), M, project))
        .collect::<Vec<_>>();
    let reply = h
        .post("/api/v1/events/batch", &device, json!({"events": over}))
        .await;
    assert_eq!(reply.status, 400, "{}", reply.body);
    assert_eq!(reply.body["code"], "invalid_request");
    assert_eq!(
        reply.body["detail"],
        format!("Send 1 to {MAX_BATCH} events.")
    );
    let stored: i64 = sqlx::query_scalar("SELECT count(*) FROM events")
        .fetch_one(&h.state.db)
        .await
        .unwrap();
    assert_eq!(stored, 0, "a refused batch stores none of its events");

    let fits = (0..MAX_BATCH)
        .map(|i| events.typing(recent(1 + i as i64 % 30), M, project))
        .collect::<Vec<_>>();
    let reply = h
        .post("/api/v1/events/batch", &device, json!({"events": fits}))
        .await;
    assert_eq!(reply.status, 202, "{}", reply.body);
    let statuses = statuses(&reply);
    assert!(
        statuses.iter().all(|s| s == "accepted"),
        "a full batch is taken whole: {statuses:?}"
    );
    let stored: i64 = sqlx::query_scalar("SELECT count(*) FROM events")
        .fetch_one(&h.state.db)
        .await
        .unwrap();
    assert_eq!(stored, MAX_BATCH as i64);
}

/// A client that retries without backing off is stopped by the limiter before its requests reach a handler, and the
/// answer tells it how long to wait. Every request here arrives as one client address, which is what a single busy
/// device looks like to the process.
#[sqlx::test(migrator = "MIGRATOR")]
async fn a_client_that_retries_in_a_tight_loop_is_made_to_wait(db: PgPool) {
    let mut config = Config::new(ORIGIN, Policy::strict()).unwrap();
    // A bucket that empties in a few requests and takes an hour to refill, so the loop reaches the limit without
    // spending seconds on a hundred reads.
    config.limits.client = Rate {
        per_second: 1.0 / 3600.0,
        burst: 6.0,
    };
    let state = AppState::new(db, config);
    let h = Harness {
        app: app(state.clone()),
        state,
    };
    let member = h.sign_in("burst").await;
    let (device, _) = h.pair(&member).await;
    let mut refused = None;
    for _ in 0..12 {
        let reply = h.get("/api/v1/time?window=7d", &device).await;
        if reply.status == StatusCode::TOO_MANY_REQUESTS {
            refused = Some(reply);
            break;
        }
    }
    let reply = refused.expect("a loop of reads is turned away");
    assert_eq!(reply.body["code"], "rate_limited");
    assert_eq!(reply.body["status"], 429);
    let wait = reply.headers["retry-after"]
        .to_str()
        .unwrap()
        .parse::<u64>()
        .unwrap();
    assert!(
        (1..=3600).contains(&wait),
        "the refusal carries a real wait, got {wait}"
    );
}

/// Hold only the span table while the route reads its revision. Once PostgreSQL
/// reports the actual blocked credit query, publish and prune on the lock owner.
#[sqlx::test(migrator = "MIGRATOR")]
async fn public_reads_keep_one_revision_through_publication(db: PgPool) {
    let h = Harness::new(db.clone());
    let member = h.sign_in("revision-reader").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "Shared").await;
    let private = h.project(&device, "Private").await;
    let (access, ..) = authorize(
        &h,
        &member,
        "time:read analytics:read evidence:read",
        Some(vec![project]),
    )
    .await;
    let app = bearer(&access);
    let user: Uuid = sqlx::query_scalar("SELECT user_id FROM devices WHERE id=$1")
        .bind(device_id)
        .fetch_one(&db)
        .await
        .unwrap();
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    let range = window();
    let start = recent(200);
    let mut run = events.event(
        start,
        "agent.run.start",
        "agent",
        project,
        json!({"harness":"claude-code"}),
    );
    run["run_id"] = json!("test");
    let mut end = events.event(
        start + 4 * M,
        "agent.run.end",
        "agent",
        project,
        json!({"status":"completed"}),
    );
    end["run_id"] = json!("test");
    let data = json!({"events":[run,events.typing(start+M,M,project),end,events.typing(start+10*M,M,private)]});
    assert_eq!(
        h.post("/api/v1/events/batch", &device, data).await.status,
        202
    );
    h.drain().await;
    let scoped = h.get(&format!("/api/v1/time?{range}"), &app).await;
    assert_eq!(scoped.body["total_milliseconds"], M, "{}", scoped.body);
    let frozen = h
        .post(
            "/api/v1/measurements",
            &member,
            json!({"project_id":project,"from":scoped.body["from"],"to":scoped.body["to"]}),
        )
        .await;
    assert_eq!(frozen.status, 201, "{}", frozen.body);
    let pin = format!(
        "/api/v1/measurements/{}/evidence",
        frozen.body["id"].as_str().unwrap()
    );
    for (i, (url, auth)) in [
        (pin.clone(), &member),
        (format!("/api/v1/time?{range}"), &app),
        (format!("/api/v1/projects/{project}/time?{range}"), &app),
        (format!("/api/v1/days?{range}"), &app),
        (format!("/api/v1/projects/{project}/days?{range}"), &app),
        (format!("/api/v1/projects/{project}/evidence?{range}"), &app),
        (
            format!("/api/v1/projects/{project}/analytics?{range}"),
            &app,
        ),
        (
            format!("/api/v1/projects/{project}/analytics?{range}"),
            &member,
        ),
        (format!("/api/v1/breakdown?{range}"), &member),
    ]
    .into_iter()
    .enumerate()
    {
        let next = events.typing(start + (20 + 4 * i as i64) * M, M, project);
        assert_eq!(
            h.post("/api/v1/events/batch", &device, json!({"events":[next]}))
                .await
                .status,
            202
        );
        let old = h.get(&url, auth).await;
        assert_eq!(old.status, 200, "{url}: {}", old.body);
        if url.contains("/analytics?") {
            assert!(old.body["alongside_agent_seconds"].as_i64().unwrap() > 0);
        }
        let mut tx = db.begin().await.unwrap();
        sqlx::query("LOCK TABLE credit_chunk_spans IN ACCESS EXCLUSIVE MODE")
            .execute(&mut *tx)
            .await
            .unwrap();
        let publish = async {
            tokio::time::timeout(std::time::Duration::from_secs(5),async {
                while !sqlx::query_scalar::<_,bool>("SELECT EXISTS (SELECT FROM pg_locks WHERE relation='credit_chunk_spans'::regclass
                    AND database=(SELECT oid FROM pg_database WHERE datname=current_database()) AND NOT granted)")
                    .fetch_one(&mut *tx).await.unwrap() {
                    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                }
            }).await.unwrap_or_else(|_| panic!("credit read never blocked for {url}"));
            reconcile::recompute(&h.state, &mut tx, user).await.unwrap();
            sqlx::query("DELETE FROM dirty_users WHERE user_id=$1")
                .bind(user)
                .execute(&mut *tx)
                .await
                .unwrap();
            tx.commit().await.unwrap();
        };
        let (during, ()) = tokio::join!(h.get(&url, auth), publish);
        assert_eq!(during.status, 200, "{url}: {}", during.body);
        assert_eq!(during.body, old.body, "{url}");
        let after = h.get(&format!("/api/v1/time?{range}"), &app).await;
        assert_eq!(after.body["total_milliseconds"], (i as i64 + 2) * M);
    }
    assert_eq!(h.get(&pin, &member).await.body["credit"][0]["seconds"], 60);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn partial_expiry_cannot_rehabilitate_a_conflicting_id(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("split-expiry").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "Conflict expiry").await;
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    let old = events.typing(recent(10 * 24 * 60), M, project);
    let mut newer = events.typing(recent(60), 5 * M, project);
    newer["event_id"] = old["event_id"].clone();
    let good = events.typing(recent(40), M, project);
    let batch = json!({"events":[old,newer,good]});
    let reply = h.post("/api/v1/events/batch", &device, batch).await;
    assert_eq!(statuses(&reply), ["accepted", "conflict", "accepted"]);
    h.drain().await;
    let path = format!("/api/v1/projects/{project}/time?{}", window());
    let before = h.get(&path, &member).await;
    assert_eq!(before.body["total_seconds"], 60, "{}", before.body);
    let later = chrono::Utc::now().timestamp_millis() + 29 * 24 * 60 * M;
    assert_eq!(
        retention::expire(&h.state, later)
            .await
            .unwrap()
            .events_deleted,
        1
    );
    let after = h.get(&path, &member).await;
    assert_eq!(
        after.body["total_seconds"], 60,
        "a retired conflict must never generate fresh credit"
    );
    let sources = h.get("/api/v1/integrations", &member).await;
    assert_eq!(
        sources.body[0]["sources"][0]["project_activity"]["retained_events"], 1,
        "{}",
        sources.body
    );
    let export = h.get("/api/v1/export", &member).await;
    assert_eq!(
        export.body["retired_conflicts"],
        json!([{"device_id":device_id,"event_id":newer["event_id"]}])
    );
    assert_eq!(export.body["event_receipts"].as_array().unwrap().len(), 2);
    let mut third = newer.clone();
    third["duration_ms"] = json!(3 * M);
    let retry = h
        .post(
            "/api/v1/events/batch",
            &device,
            json!({"events":[newer,third]}),
        )
        .await;
    assert_eq!(statuses(&retry), ["duplicate", "rejected"]);
    assert_eq!(
        retention::expire(&h.state, later + 10 * 24 * 60 * M)
            .await
            .unwrap()
            .events_deleted,
        2
    );
    assert_eq!(
        h.get("/api/v1/export", &member).await.body["retired_conflicts"],
        json!([])
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_future_conflicting_copy_is_not_permission_to_credit_the_past(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("clock-edge").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "Clock edge").await;
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    let past = events.typing(recent(10), M, project);
    let mut future = events.typing(recent(-1), M, project);
    future["event_id"] = past["event_id"].clone();
    let good = events.typing(recent(30), 2 * M, project);
    let reply = h
        .post(
            "/api/v1/events/batch",
            &device,
            json!({"events":[good,past,future]}),
        )
        .await;
    assert_eq!(statuses(&reply), ["accepted", "accepted", "conflict"]);
    h.drain().await;
    let response = h
        .get(
            &format!("/api/v1/projects/{project}/time?{}", window()),
            &member,
        )
        .await;
    assert_eq!(response.body["total_seconds"], 120, "{}", response.body);
}
