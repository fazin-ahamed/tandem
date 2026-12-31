// SPDX-License-Identifier: AGPL-3.0-only
//! Helpers for the API tests added with the access log, breakdown, source health and recent sign-in. Each file in
//! `tests/` is its own crate, so each one includes this module; the copy in `api.rs` is left as it was.
#![allow(dead_code)]

pub mod hackclub;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use base64::Engine;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use tandem_engine::Policy;
use tandem_server::{AppState, Config, accounts, app, reconcile};
use tower::ServiceExt;
use uuid::Uuid;

pub const ORIGIN: &str = "https://tandem.test";
pub const M: i64 = 60_000;

pub struct Harness {
    pub state: AppState,
    pub app: Router,
}

#[derive(Clone, Default)]
pub struct Auth {
    pub cookie: Option<String>,
    pub bearer: Option<String>,
    /// Sent as the Origin header, as a browser would on changes.
    pub origin: Option<&'static str>,
}

pub fn bearer(token: &str) -> Auth {
    Auth {
        bearer: Some(token.to_owned()),
        ..Default::default()
    }
}

pub struct Reply {
    pub status: StatusCode,
    pub body: Value,
    pub headers: axum::http::HeaderMap,
}

impl Harness {
    pub fn new(db: PgPool) -> Self {
        let config = Config::new(ORIGIN, Policy::strict()).unwrap();
        let state = AppState::new(db, config);
        Harness {
            app: app(state.clone()),
            state,
        }
    }

    /// A harness that stores the evidence graph's links, which a deployment has to ask for.
    pub fn keeping_edges(db: PgPool) -> Self {
        let mut config = Config::new(ORIGIN, Policy::strict()).unwrap();
        config.keep_graph_edges = true;
        let state = AppState::new(db, config);
        Harness {
            app: app(state.clone()),
            state,
        }
    }

    /// A harness whose rate budget is wide enough for one test that walks every route in a single go. The
    /// deployed budget is the default; a sweep is not a client, and a 429 partway through would quietly turn an
    /// isolation check into a check of nothing.
    pub fn sweeping(db: PgPool) -> Self {
        Self::sweeping_with_policy(db, Policy::strict())
    }

    pub fn sweeping_with_policy(db: PgPool, policy: Policy) -> Self {
        let mut config = Config::new(ORIGIN, policy).unwrap();
        let room = tandem_server::limits::Rate {
            per_second: 100_000.0,
            burst: 100_000.0,
        };
        config.limits = tandem_server::limits::Limits {
            total: room,
            client: room,
            credential: room,
            ..Default::default()
        };
        let state = AppState::new(db, config);
        Harness {
            app: app(state.clone()),
            state,
        }
    }

    /// A harness with an operator list, which a deployment has to set on purpose. The rate budget is the wide
    /// one, because the ops tests read every route of a page and then some.
    pub fn operators(db: PgPool, handles: &[&str]) -> Self {
        let mut config = Config::new(ORIGIN, Policy::strict()).unwrap();
        config.operators = handles.iter().map(|h| (*h).to_owned()).collect();
        let room = tandem_server::limits::Rate {
            per_second: 100_000.0,
            burst: 100_000.0,
        };
        config.limits = tandem_server::limits::Limits {
            total: room,
            client: room,
            credential: room,
            ..Default::default()
        };
        let state = AppState::new(db, config);
        Harness {
            app: app(state.clone()),
            state,
        }
    }

    pub async fn send(&self, method: &str, path: &str, auth: &Auth, body: String) -> Reply {
        self.send_with(method, path, auth, body, &[]).await
    }

    pub async fn send_with(
        &self,
        method: &str,
        path: &str,
        auth: &Auth,
        body: String,
        extra: &[(&str, &str)],
    ) -> Reply {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, "tandem.test");
        if !body.is_empty() {
            request = request.header(header::CONTENT_TYPE, "application/json");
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

    pub async fn get(&self, path: &str, auth: &Auth) -> Reply {
        self.send("GET", path, auth, String::new()).await
    }

    pub async fn post(&self, path: &str, auth: &Auth, body: Value) -> Reply {
        self.send("POST", path, auth, body.to_string()).await
    }

    pub async fn delete(&self, path: &str, auth: &Auth, body: Value) -> Reply {
        self.send("DELETE", path, auth, body.to_string()).await
    }

    /// A DELETE without a body, such as revoking a grant.
    pub async fn remove(&self, path: &str, auth: &Auth) -> Reply {
        self.send("DELETE", path, auth, String::new()).await
    }

    pub async fn form(&self, path: &str, fields: &[(&str, &str)]) -> Reply {
        let body = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(fields)
            .finish();
        let request = Request::builder()
            .method("POST")
            .uri(path)
            .header(header::HOST, "tandem.test")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(body))
            .unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = to_bytes(response.into_body(), 4 << 20).await.unwrap();
        Reply {
            status,
            body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
            headers,
        }
    }

    /// Signs a member in with a one-time code, and returns their browser's auth.
    pub async fn sign_in(&self, handle: &str) -> Auth {
        let code = accounts::invite(&self.state.db, handle).await.unwrap();
        self.login(&code).await
    }

    pub async fn login(&self, code: &str) -> Auth {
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

    /// Pairs a computer whose platform is `linux`, and returns (device auth, device id).
    pub async fn pair(&self, member: &Auth) -> (Auth, Uuid) {
        self.pair_as(member, "linux").await
    }

    pub async fn pair_as(&self, member: &Auth, platform: &str) -> (Auth, Uuid) {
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
                json!({"code": code.body["code"], "platform": platform}),
            )
            .await;
        assert_eq!(reply.status, 201, "{}", reply.body);
        (
            bearer(reply.body["token"].as_str().unwrap()),
            reply.body["device_id"].as_str().unwrap().parse().unwrap(),
        )
    }

    pub async fn project(&self, device: &Auth, name: &str) -> Uuid {
        let reply = self
            .post("/api/v1/projects", device, json!({"name": name}))
            .await;
        assert_eq!(reply.status, 201, "{}", reply.body);
        reply.body["id"].as_str().unwrap().parse().unwrap()
    }

    /// Computes every waiting member's ledger now.
    pub async fn drain(&self) {
        sqlx::query("UPDATE dirty_users SET due_at = now()")
            .execute(&self.state.db)
            .await
            .unwrap();
        while reconcile::run_one(&self.state).await.unwrap() {}
    }
}

pub struct Events {
    pub device: Uuid,
    pub sequence: u64,
}

impl Events {
    pub fn event(
        &mut self,
        at: i64,
        kind: &str,
        actor: &str,
        project: Option<Uuid>,
        payload: Value,
    ) -> Value {
        self.sequence += 1;
        let mut event = json!({
            "schema_version": 1, "event_id": Uuid::new_v4(), "device_id": self.device, "boot_id": Uuid::from_u128(7),
            "source_id": "vscode", "source_version": "1.0.0", "sequence": self.sequence, "event_type": kind,
            "actor": actor, "actor_basis": "observed_interaction", "project_basis": "workspace",
            "occurred_at_ms": at, "payload": payload,
        });
        if let Some(project) = project {
            event["project_id"] = json!(project);
        }
        event
    }

    /// A measured stretch of editing.
    pub fn typing(&mut self, at: i64, ms: i64, project: Uuid) -> Value {
        let mut event = self.event(
            at,
            "human.activity.span",
            "human",
            Some(project),
            json!({"surface": "editor", "activity": "edit"}),
        );
        event["duration_ms"] = json!(ms);
        event
    }

    /// An editor heartbeat, as the recorder's WakaTime endpoint sends it: the editor's name and the language, never a path.
    pub fn heartbeat(
        &mut self,
        at: i64,
        project: Uuid,
        editor: &str,
        language: Option<&str>,
    ) -> Value {
        let mut payload = json!({"write": true, "editor": editor});
        if let Some(language) = language {
            payload["language"] = json!(language);
        }
        self.event(at, "editor.heartbeat", "unknown", Some(project), payload)
    }

    /// An agent run from `start` to `end` on `project`, reported by this device.
    pub fn run(
        &mut self,
        start: i64,
        end: i64,
        project: Uuid,
        run: &str,
        harness: &str,
        model: Option<&str>,
    ) -> Vec<Value> {
        let mut begin = json!({"harness": harness});
        if let Some(model) = model {
            begin["model"] = json!(model);
        }
        let mut open = self.event(start, "agent.run.start", "agent", Some(project), begin);
        open["run_id"] = json!(run);
        let mut close = self.event(
            end,
            "agent.run.end",
            "agent",
            Some(project),
            json!({"status": "completed"}),
        );
        close["run_id"] = json!(run);
        vec![open, close]
    }
}

pub fn statuses(reply: &Reply) -> Vec<String> {
    reply.body["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["status"].as_str().unwrap().to_owned())
        .collect()
}

/// A timestamp this many minutes before now, in milliseconds.
pub fn recent(minutes_ago: i64) -> i64 {
    chrono::Utc::now().timestamp_millis() - minutes_ago * M
}

pub fn iso(at_ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at_ms)
        .unwrap()
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// Creates an app, asks for `scope` as the member, and exchanges the code. Returns the app's access token.
pub async fn authorize(
    h: &Harness,
    member: &Auth,
    scope: &str,
    projects: Option<Vec<Uuid>>,
) -> String {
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
    token.body["access_token"].as_str().unwrap().into()
}

/// The grant an app's access token belongs to, by the app's name.
pub async fn grant_of(db: &PgPool, app_name: &str) -> Uuid {
    sqlx::query_scalar(
        "SELECT g.id FROM grants g JOIN oauth_apps a ON a.id = g.app_id WHERE a.name = $1 ORDER BY g.created_at DESC LIMIT 1",
    )
    .bind(app_name)
    .fetch_one(db)
    .await
    .unwrap()
}

pub const DAY: i64 = 86_400_000;

/// The UTC day a moment falls in, which is the key its chunk is stored under.
pub fn day_of(ms: i64) -> i64 {
    ms.div_euclid(DAY) * DAY
}

/// One day's credit for one ledger revision, as migration 0011 stores it: a chunk plus its spans. Every start must
/// fall inside `day`. Seeded credit has to go through here because `credit_spans` is a view of the chunks now.
pub async fn seed_chunk(
    db: &PgPool,
    user: Uuid,
    policy: &str,
    day: i64,
    revision: i64,
    spans: &[(Uuid, i64, i64)],
) -> sqlx::Result<()> {
    let mut ordered: Vec<&(Uuid, i64, i64)> = spans.iter().collect();
    ordered.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    let text: Vec<String> = ordered
        .iter()
        .map(|(p, a, b)| format!("{p}|{a}|{b}|direct|seeded"))
        .collect();
    let digest = Sha256::digest(text.join("\n").as_bytes()).to_vec();
    let mut tx = db.begin().await?;
    sqlx::query(
        "INSERT INTO credit_chunks (user_id, policy_id, day, from_revision, to_revision, digest)
         VALUES ($1, $2, $3, $4, NULL, $5)",
    )
    .bind(user)
    .bind(policy)
    .bind(day)
    .bind(revision)
    .bind(&digest)
    .execute(&mut *tx)
    .await?;
    for (project, start, end) in spans {
        sqlx::query(
            "INSERT INTO credit_chunk_spans (user_id, policy_id, day, from_revision, project_id, span, kind, reason)
             VALUES ($1, $2, $3, $4, $5, int8range($6, $7), 'direct', 'seeded')",
        )
        .bind(user)
        .bind(policy)
        .bind(day)
        .bind(revision)
        .bind(project)
        .bind(start)
        .bind(end)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}

/// Credit spread over the days its spans start on, for a revision already in `ledgers`.
pub async fn seed_credit(
    db: &PgPool,
    user: Uuid,
    policy: &str,
    revision: i64,
    spans: &[(Uuid, i64, i64)],
) {
    let mut days: std::collections::BTreeMap<i64, Vec<(Uuid, i64, i64)>> = Default::default();
    for span in spans {
        days.entry(day_of(span.1)).or_default().push(*span);
    }
    for (day, rows) in days {
        seed_chunk(db, user, policy, day, revision, &rows)
            .await
            .unwrap();
    }
}
