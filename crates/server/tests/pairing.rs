// SPDX-License-Identifier: AGPL-3.0-only
//! Browser pairing (PKCE) against a real PostgreSQL database. Needs DATABASE_URL for a server where sqlx may create
//! test databases, as the other API tests do.

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use tandem_engine::Policy;
use tandem_server::{AppState, Config, MIGRATOR, accounts, app, auth};
use tower::ServiceExt;
use uuid::Uuid;

const ORIGIN: &str = "https://tandem.test";

struct Harness {
    state: AppState,
    app: Router,
}

#[derive(Clone, Default)]
struct Auth {
    cookie: Option<String>,
    bearer: Option<String>,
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
}

/// The challenge a computer sends for `verifier`.
fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

fn verifier() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

impl Harness {
    fn new(db: PgPool) -> Self {
        let state = AppState::new(db, Config::new(ORIGIN, Policy::strict()).unwrap());
        Harness {
            app: app(state.clone()),
            state,
        }
    }

    async fn post(&self, path: &str, auth: &Auth, body: Value) -> Reply {
        let mut request = Request::builder()
            .method("POST")
            .uri(path)
            .header(header::HOST, "tandem.test")
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(cookie) = &auth.cookie {
            request = request.header(header::COOKIE, cookie);
        }
        if let Some(token) = &auth.bearer {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        if let Some(origin) = auth.origin {
            request = request.header(header::ORIGIN, origin);
        }
        let response = self
            .app
            .clone()
            .oneshot(request.body(Body::from(body.to_string())).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 4 << 20).await.unwrap();
        Reply {
            status,
            body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        }
    }

    async fn sign_in(&self, handle: &str) -> Auth {
        let code = accounts::invite(&self.state.db, handle).await.unwrap();
        let origin = Some(ORIGIN);
        let response = self
            .app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/login")
                    .header(header::HOST, "tandem.test")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::ORIGIN, origin.unwrap())
                    .body(Body::from(json!({ "code": code }).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 204);
        let cookie = response.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        Auth {
            cookie: Some(cookie),
            origin,
            ..Default::default()
        }
    }

    /// A code from the browser, made the way the dashboard makes it.
    async fn browser_code(&self, member: &Auth, challenge: &str) -> String {
        let reply = self
            .post(
                "/api/v1/devices/browser-codes",
                member,
                json!({"label": "Laptop", "challenge": challenge}),
            )
            .await;
        assert_eq!(reply.status, 201, "{}", reply.body);
        reply.body["code"].as_str().unwrap().to_owned()
    }

    async fn register(&self, code: &str, verifier: Option<&str>) -> Reply {
        let mut body = json!({"code": code, "platform": "linux-x86_64"});
        if let Some(verifier) = verifier {
            body["code_verifier"] = json!(verifier);
        }
        self.post("/api/v1/devices/register", &Auth::default(), body)
            .await
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_right_verifier_pairs_once_and_only_the_digest_is_kept(db: PgPool) {
    let h = Harness::new(db.clone());
    let member = h.sign_in("pairing-one").await;
    let v = verifier();
    let code = h.browser_code(&member, &challenge(&v)).await;
    let stored: i64 = sqlx::query_scalar("SELECT count(*) FROM pairing_codes WHERE digest = $1")
        .bind(auth::digest(&code))
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(stored, 1, "the code is stored as a digest");
    let plain: i64 = sqlx::query_scalar("SELECT count(*) FROM pairing_codes WHERE digest = $1")
        .bind(code.as_bytes())
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(plain, 0, "the code itself is never stored");

    let paired = h.register(&code, Some(&v)).await;
    assert_eq!(paired.status, 201, "{}", paired.body);
    assert!(paired.body["token"].as_str().unwrap().starts_with("tdd_"));
    let again = h.register(&code, Some(&v)).await;
    assert_eq!(again.status, 401, "a code works once");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_wrong_verifier_burns_the_code(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("pairing-two").await;
    let v = verifier();
    let code = h.browser_code(&member, &challenge(&v)).await;
    assert_eq!(h.register(&code, Some(&verifier())).await.status, 401);
    // Even the right verifier fails now: one guess per code.
    let right = h.register(&code, Some(&v)).await;
    assert_eq!(right.status, 401, "{}", right.body);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_browser_code_without_a_verifier_is_refused_and_burned(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("pairing-three").await;
    let v = verifier();
    let code = h.browser_code(&member, &challenge(&v)).await;
    assert_eq!(h.register(&code, None).await.status, 401);
    assert_eq!(h.register(&code, Some(&v)).await.status, 401);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_verifier_sent_for_a_typed_code_is_refused_and_the_code_survives(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("pairing-four").await;
    let manual = h
        .post(
            "/api/v1/devices/pairing-codes",
            &member,
            json!({"label": "Desk"}),
        )
        .await;
    assert_eq!(manual.status, 201, "{}", manual.body);
    let code = manual.body["code"].as_str().unwrap();
    let refused = h.register(code, Some(&verifier())).await;
    assert_eq!(refused.status, 400, "{}", refused.body);
    // The typed code still works without a verifier, as it always has (SSH and headless machines).
    let paired = h.register(code, None).await;
    assert_eq!(paired.status, 201, "{}", paired.body);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn browser_codes_expire_after_two_minutes(db: PgPool) {
    let h = Harness::new(db.clone());
    let member = h.sign_in("pairing-five").await;
    let v = verifier();
    let code = h.browser_code(&member, &challenge(&v)).await;
    sqlx::query(
        "UPDATE pairing_codes SET expires_at = now() - interval '1 second' WHERE digest = $1",
    )
    .bind(auth::digest(&code))
    .execute(&db)
    .await
    .unwrap();
    assert_eq!(h.register(&code, Some(&v)).await.status, 401);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn only_a_signed_in_member_can_make_a_browser_code(db: PgPool) {
    let h = Harness::new(db.clone());
    let member = h.sign_in("pairing-six").await;
    let device = {
        let code = h
            .post(
                "/api/v1/devices/pairing-codes",
                &member,
                json!({"label": "Laptop"}),
            )
            .await;
        let paired = h
            .post(
                "/api/v1/devices/register",
                &Auth::default(),
                json!({"code": code.body["code"], "platform": "linux"}),
            )
            .await;
        bearer(paired.body["token"].as_str().unwrap())
    };
    let body = json!({"label": "Laptop", "challenge": challenge(&verifier())});
    assert_eq!(
        h.post(
            "/api/v1/devices/browser-codes",
            &Auth::default(),
            body.clone()
        )
        .await
        .status,
        401,
        "signed out"
    );
    assert_eq!(
        h.post("/api/v1/devices/browser-codes", &device, body.clone())
            .await
            .status,
        403,
        "a device key"
    );
    let grant = Uuid::new_v4();
    let app_id = Uuid::new_v4();
    let owner: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE handle = 'pairing-six'")
        .fetch_one(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO oauth_apps (id, owner_id, name, redirect_uris) VALUES ($1, $2, 'Orchard', ARRAY['https://orchard.test/callback'])")
        .bind(app_id)
        .bind(owner)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO grants (id, app_id, user_id, scopes) VALUES ($1, $2, $3, ARRAY['projects:read'])")
        .bind(grant)
        .bind(app_id)
        .bind(owner)
        .execute(&db)
        .await
        .unwrap();
    let token = format!("app-access-{}", Uuid::new_v4());
    sqlx::query("INSERT INTO tokens (digest, grant_id, kind, expires_at) VALUES ($1, $2, 'access', now() + interval '1 hour')")
        .bind(auth::digest(&token))
        .bind(grant)
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        h.post(
            "/api/v1/devices/browser-codes",
            &bearer(&token),
            body.clone()
        )
        .await
        .status,
        403,
        "an app token"
    );
    let evil = Auth {
        origin: Some("https://evil.test"),
        ..member.clone()
    };
    assert_eq!(
        h.post("/api/v1/devices/browser-codes", &evil, body.clone())
            .await
            .status,
        403,
        "cross-origin"
    );
    let silent = Auth {
        origin: None,
        ..member.clone()
    };
    assert_eq!(
        h.post("/api/v1/devices/browser-codes", &silent, body)
            .await
            .status,
        403,
        "no origin"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_challenge_must_be_43_base64url_characters(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("pairing-seven").await;
    let good = challenge(&verifier());
    for bad in [
        good[..42].to_owned(),
        format!("{good}A"),
        format!("{}+", &good[..42]),
        format!("{}=", &good[..42]),
        String::new(),
    ] {
        let reply = h
            .post(
                "/api/v1/devices/browser-codes",
                &member,
                json!({"label": "Laptop", "challenge": bad}),
            )
            .await;
        assert_eq!(reply.status, 400, "{bad}");
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn browser_codes_are_limited_like_registration(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("pairing-eight").await;
    let body = json!({"label": "Laptop", "challenge": challenge(&verifier())});
    let mut statuses = Vec::new();
    for _ in 0..30 {
        statuses.push(
            h.post("/api/v1/devices/browser-codes", &member, body.clone())
                .await
                .status,
        );
    }
    assert!(
        statuses.contains(&StatusCode::TOO_MANY_REQUESTS),
        "the sensitive limit applies: {statuses:?}"
    );
}
