// SPDX-License-Identifier: AGPL-3.0-only
//! Sign in with Hack Club against a mock OpenID provider on 127.0.0.1. Its signing key is made when the tests run, so
//! no key is ever committed. Needs DATABASE_URL, as the other API tests do.

use axum::body::{Body, to_bytes};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, Request, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use rsa::PrivateKey as RsaPrivateKey;
use rsa::pkcs1::{EncodeRsaPrivateKey, EncodeRsaPublicKey};
use rsa::traits::PublicKeyParts;
use serde_json::{Value, json};
use sqlx::{PgPool, Row};
use std::sync::{Arc, Mutex, OnceLock};
use tandem_engine::Policy;
use tandem_server::hackclub::Settings;
use tandem_server::journal::Journal;
use tandem_server::limits::ClientAddress;
use tandem_server::{AppState, Config, MIGRATOR, accounts, app, retention};
use tower::ServiceExt;
use url::Url;
use uuid::Uuid;

const ORIGIN: &str = "https://tandem.test";
const CLIENT_ID: &str = "tandem-client-id";
const SECRET: &str = "tandem-client-secret-do-not-leak";
const KID: &str = "k1";
const REDIRECT: &str = "https://tandem.test/api/v1/auth/hackclub/callback";
const SUBJECT: &str = "ident!abc123";

/// The key the mock signs with. Made once per test run, never written to the repository.
fn key() -> &'static RsaPrivateKey {
    static KEY: OnceLock<RsaPrivateKey> = OnceLock::new();
    KEY.get_or_init(|| {
        RsaPrivateKey::new(&mut rand_core::UnwrapErr(getrandom::SysRng), 2048).expect("a key")
    })
}

fn jwk(kid: &str, key: &RsaPrivateKey) -> Value {
    let public = key.to_public_key();
    json!({
        "kty": "RSA", "kid": kid, "alg": "RS256", "use": "sig",
        "n": URL_SAFE_NO_PAD.encode(public.n().to_be_bytes_trimmed_vartime()),
        "e": URL_SAFE_NO_PAD.encode(public.e().to_be_bytes_trimmed_vartime()),
    })
}

fn sign(key: &RsaPrivateKey, kid: &str, claims: &Value) -> String {
    let der = key.to_pkcs1_der().expect("der");
    let mut header = Header::new(Algorithm::RS256);
    header.kid = Some(kid.to_owned());
    jsonwebtoken::encode(&header, claims, &EncodingKey::from_rsa_der(der.as_bytes()))
        .expect("signed")
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// The mock provider's state: the next ID token to hand out, and the keys it publishes.
#[derive(Default)]
struct Served {
    redirect: &'static str,
    next_token: Option<String>,
    keys: Vec<Value>,
}

#[derive(Clone)]
struct Mock {
    base: String,
    served: Arc<Mutex<Served>>,
}

/// Stands in for the Slack profile lookup.
async fn slack_profile(Path(id): Path<String>) -> Response {
    let name = match id.as_str() {
        "U0HEIDI" => "Heidi H. (she/her)",
        // A lookup server that names a picture on some other site.
        "U0ELSE" => {
            return Json(
                json!({"id": id, "displayName": "Else", "imageUrl": "https://evil.example/a.png"}),
            )
            .into_response();
        }
        // Not cached yet.
        "U0SLOW" => {
            return (
                StatusCode::ACCEPTED,
                Json(json!({"displayName": "Unknown"})),
            )
                .into_response();
        }
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    Json(json!({
        "id": id,
        "displayName": name,
        "realName": "Never Used",
        "imageUrl": "https://avatars.slack-edge.com/2026-07-01/1_abc_512.png",
    }))
    .into_response()
}

async fn discovery(State(mock): State<Mock>) -> Json<Value> {
    Json(json!({
        "issuer": mock.base,
        "authorization_endpoint": format!("{}/oauth/authorize", mock.base),
        "token_endpoint": format!("{}/oauth/token", mock.base),
        "jwks_uri": format!("{}/oauth/discovery/keys", mock.base),
        "response_types_supported": ["code"],
    }))
}

async fn keys(State(mock): State<Mock>) -> Json<Value> {
    Json(json!({ "keys": mock.served.lock().unwrap().keys.clone() }))
}

/// Checks the client authenticates with its secret in the Basic header, and the redirect URI, then hands out the ID
/// token the test prepared.
async fn token(State(mock): State<Mock>, headers: HeaderMap, body: String) -> Response {
    let basic = format!("Basic {}", STANDARD.encode(format!("{CLIENT_ID}:{SECRET}")));
    let form: Vec<(String, String)> = url::form_urlencoded::parse(body.as_bytes())
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    let field = |name: &str| {
        form.iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    };
    if headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        != Some(basic.as_str())
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if field("grant_type") != Some("authorization_code")
        || field("redirect_uri") != Some(mock.served.lock().unwrap().redirect)
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let Some(id_token) = mock.served.lock().unwrap().next_token.take() else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    Json(json!({
        "id_token": id_token,
        "access_token": "access-not-stored",
        "refresh_token": "refresh-not-stored",
        "token_type": "Bearer",
    }))
    .into_response()
}

async fn start_mock() -> Mock {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let served = Arc::new(Mutex::new(Served {
        redirect: REDIRECT,
        next_token: None,
        keys: vec![jwk(KID, key())],
    }));
    let mock = Mock { base, served };
    let routes = Router::new()
        .route("/.well-known/openid-configuration", get(discovery))
        .route("/oauth/discovery/keys", get(keys))
        .route("/oauth/token", post(token))
        .route("/users/{id}", get(slack_profile))
        .with_state(mock.clone());
    tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
    mock
}

struct Harness {
    app: axum::Router,
    state: AppState,
    mock: Mock,
}

#[derive(Default)]
struct Req {
    cookie: Option<String>,
    origin: bool,
    body: Option<Value>,
    forwarded: Option<&'static str>,
}

struct Reply {
    status: StatusCode,
    body: Value,
    headers: HeaderMap,
}

/// What `start` returned: the state and nonce the provider was sent, and the binding cookie for this browser.
struct Attempt {
    state: String,
    nonce: String,
    binding: String,
}

/// The value of a cookie the response sets, without its attributes.
fn cookie_named(headers: &HeaderMap, name: &str) -> Option<String> {
    let prefix = format!("{name}=");
    headers
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find_map(|v| v.strip_prefix(&prefix))
        .map(|rest| rest.split(';').next().unwrap_or_default().to_owned())
}

fn location(reply: &Reply) -> String {
    reply
        .headers
        .get(header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned()
}

fn assert_refused(reply: &Reply, to: &str) {
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    assert_eq!(location(reply), to);
    assert!(
        cookie_named(&reply.headers, "tandem_session").is_none(),
        "no session for a refused sign-in"
    );
}

/// Makes a standalone ID token with the test key.
fn id_token(mock: &Mock, nonce: &str, edit: impl FnOnce(&mut Value)) -> String {
    let mut claims = json!({
        "iss": mock.base, "aud": CLIENT_ID, "azp": CLIENT_ID, "sub": SUBJECT,
        "iat": now(), "exp": now() + 600, "nonce": nonce,
        "verification_status": "verified", "ysws_eligible": true,
    });
    edit(&mut claims);
    sign(key(), KID, &claims)
}

impl Harness {
    async fn new(db: PgPool) -> Self {
        Self::setup(db, |_, _| {}).await
    }

    /// A server with Hack Club on, after `edit` has changed the config.
    async fn setup(db: PgPool, edit: impl FnOnce(&Mock, &mut Config)) -> Self {
        let mock = start_mock().await;
        let mut config = Config::new(ORIGIN, Policy::strict()).unwrap();
        config.hackclub = Some(
            Settings::new(&mock.base, CLIENT_ID.into(), SECRET.into())
                .and_then(|settings| settings.with_profiles(&mock.base))
                .unwrap(),
        );
        edit(&mock, &mut config);
        let state = AppState::new(db, config);
        Harness {
            app: app(state.clone()),
            state,
            mock,
        }
    }

    async fn send(&self, method: &str, path: &str, req: Req) -> Reply {
        self.send_to("tandem.test", method, path, req).await
    }

    async fn send_to(&self, host: &str, method: &str, path: &str, req: Req) -> Reply {
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, host);
        if let Some(cookie) = &req.cookie {
            builder = builder.header(header::COOKIE, cookie);
        }
        if req.origin {
            builder = builder.header(header::ORIGIN, ORIGIN);
        }
        if let Some(ip) = req.forwarded {
            builder = builder.header("x-forwarded-for", ip);
        }
        let body = match &req.body {
            Some(value) => {
                builder = builder.header(header::CONTENT_TYPE, "application/json");
                value.to_string()
            }
            None => String::new(),
        };
        let response = self
            .app
            .clone()
            .oneshot(builder.body(Body::from(body)).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
        let body = serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
        Reply {
            status,
            body,
            headers,
        }
    }

    /// Signs a member in with an invite code. Returns the session cookie and the handle.
    async fn member(&self, handle: &str) -> String {
        let code = accounts::invite(&self.state.db, handle).await.unwrap();
        let reply = self
            .send(
                "POST",
                "/api/v1/auth/login",
                Req {
                    origin: true,
                    body: Some(json!({"code": code})),
                    ..Req::default()
                },
            )
            .await;
        assert_eq!(reply.status, 204, "{}", reply.body);
        format!(
            "tandem_session={}",
            cookie_named(&reply.headers, "tandem_session").unwrap()
        )
    }

    async fn user_id(&self, handle: &str) -> Uuid {
        sqlx::query_scalar("SELECT id FROM users WHERE handle = $1")
            .bind(handle)
            .fetch_one(&self.state.db)
            .await
            .unwrap()
    }

    /// Starts a sign-in, or a link when `session` is given with `link=true`, and reads what the browser was sent.
    async fn attempt(&self, query: &str, session: Option<&str>) -> Attempt {
        let reply = self
            .send(
                "GET",
                &format!("/api/v1/auth/hackclub/start?{query}"),
                Req {
                    cookie: session.map(str::to_owned),
                    ..Req::default()
                },
            )
            .await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
        let target = Url::parse(&location(&reply)).unwrap();
        assert!(
            target
                .as_str()
                .starts_with(&format!("{}/oauth/authorize?", self.mock.base))
        );
        let param = |name: &str| {
            target
                .query_pairs()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.into_owned())
                .unwrap_or_else(|| panic!("{name} missing"))
        };
        assert_eq!(param("response_type"), "code");
        assert_eq!(param("client_id"), CLIENT_ID);
        assert_eq!(param("redirect_uri"), REDIRECT);
        assert_eq!(
            param("scope"),
            "openid profile slack_id verification_status"
        );
        Attempt {
            state: param("state"),
            nonce: param("nonce"),
            binding: cookie_named(&reply.headers, "tandem_hackclub").expect("binding cookie"),
        }
    }

    /// Sends the browser back from Hack Club with the given state, binding and session cookies.
    async fn finish(&self, state: &str, binding: Option<&str>, session: Option<&str>) -> Reply {
        let cookie: Vec<String> = [
            session.map(str::to_owned),
            binding.map(|b| format!("tandem_hackclub={b}")),
        ]
        .into_iter()
        .flatten()
        .collect();
        self.send(
            "GET",
            &format!("/api/v1/auth/hackclub/callback?code=auth-code&state={state}"),
            Req {
                cookie: (!cookie.is_empty()).then(|| cookie.join("; ")),
                ..Req::default()
            },
        )
        .await
    }

    /// Completes an attempt with the ID token the provider will hand out next.
    async fn complete(&self, attempt: &Attempt, token: String, session: Option<&str>) -> Reply {
        self.mock.served.lock().unwrap().next_token = Some(token);
        self.finish(&attempt.state, Some(&attempt.binding), session)
            .await
    }

    /// A full sign-in as `subject`, which must succeed.
    async fn sign_in(&self, next: &str, subject: &str) -> (Reply, Option<String>) {
        let attempt = self.attempt(&format!("next={next}"), None).await;
        let token = id_token(&self.mock, &attempt.nonce, |c| c["sub"] = json!(subject));
        let reply = self.complete(&attempt, token, None).await;
        let session = cookie_named(&reply.headers, "tandem_session");
        (reply, session)
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn nest_returns_to_the_host_that_started_sign_in(db: PgPool) {
    let site = "tandem.fazin.surf";
    let app = "app.tandem.fazin.surf";
    let registered = "https://app.tandem.fazin.surf/api/v1/auth/hackclub/callback";
    let h = Harness::setup(db, |mock, config| {
        config.origin = format!("https://{app}");
        mock.served.lock().unwrap().redirect = registered;
    })
    .await;
    let start = h
        .send_to(site, "GET", "/api/v1/auth/hackclub/start", Req::default())
        .await;
    let binding = cookie_named(&start.headers, "tandem_hackclub").unwrap();
    let target = Url::parse(&location(&start)).unwrap();
    let params: std::collections::HashMap<_, _> = target.query_pairs().collect();
    assert_eq!(params["redirect_uri"], registered);
    let path = format!(
        "/api/v1/auth/hackclub/callback?code=abc&state={}",
        params["state"]
    );
    let relay = h.send_to(app, "GET", &path, Req::default()).await;
    assert_eq!(location(&relay), format!("https://{site}{path}"));
    assert!(!relay.headers.contains_key(header::SET_COOKIE));
    let token = id_token(&h.mock, &params["nonce"], |_| {});
    h.mock.served.lock().unwrap().next_token = Some(token);
    let reply = h
        .send_to(
            site,
            "GET",
            &path,
            Req {
                cookie: Some(format!("tandem_hackclub={binding}")),
                ..Req::default()
            },
        )
        .await;
    assert_eq!(location(&reply), "/dashboard");
    assert!(cookie_named(&reply.headers, "tandem_session").is_some());
    for cookie in reply.headers.get_all(header::SET_COOKIE) {
        assert!(!cookie.to_str().unwrap().to_lowercase().contains("domain="));
    }
    assert_refused(
        &h.send_to(site, "GET", &path, Req::default()).await,
        "/login?error=state",
    );
    for host in [site, app] {
        for origin in [site, app] {
            let request = Request::post("/api/v1/auth/login")
                .header(header::HOST, host)
                .header(header::ORIGIN, format!("https://{origin}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"code":"invalid"}"#))
                .unwrap();
            let result = h.app.clone().oneshot(request).await.unwrap();
            assert_eq!(
                result.status(),
                if host == origin {
                    StatusCode::UNAUTHORIZED
                } else {
                    StatusCode::FORBIDDEN
                }
            );
        }
    }
}

/// Signs `subject` in with these profile claims and says what their handle is afterwards.
async fn handle_after(h: &Harness, db: &PgPool, subject: &str, profile: Value) -> String {
    let attempt = h.attempt("next=/", None).await;
    let token = id_token(&h.mock, &attempt.nonce, |claims| {
        claims["sub"] = json!(subject);
        for (key, value) in profile.as_object().expect("claims") {
            claims[key] = value.clone();
        }
    });
    let reply = h.complete(&attempt, token, None).await;
    assert_eq!(location(&reply), "/", "{}", reply.body);
    sqlx::query_scalar(
        "SELECT u.handle FROM users u JOIN identities i ON i.user_id = u.id WHERE i.subject = $1",
    )
    .bind(subject)
    .fetch_one(db)
    .await
    .unwrap()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_new_member_is_named_after_slack_then_their_first_name(db: PgPool) {
    let h = Harness::new(db.clone()).await;
    let heidi = json!({"slack_id": "U0HEIDI", "nickname": "Heidi"});
    assert_eq!(handle_after(&h, &db, "a", heidi.clone()).await, "heidi-h");
    assert_eq!(
        handle_after(&h, &db, "b", heidi).await,
        "heidi-h-2",
        "the first one is taken"
    );
    for (subject, slack, expected) in [
        ("c", "U0SLOW", "orpheus"),
        ("d", "U0GONE", "orpheus-2"),
        ("e", "../x", "orpheus-3"),
    ] {
        let profile = json!({"slack_id": slack, "nickname": "Orpheus", "name": "Orpheus Dino"});
        assert_eq!(handle_after(&h, &db, subject, profile).await, expected);
    }
    let unspellable = handle_after(&h, &db, "f", json!({"nickname": "Al"})).await;
    assert!(unspellable.starts_with("builder-"), "{unspellable}");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn only_a_placeholder_handle_is_replaced_at_the_next_sign_in(db: PgPool) {
    let h = Harness::new(db.clone()).await;
    let first = handle_after(&h, &db, SUBJECT, json!({})).await;
    assert!(first.starts_with("builder-"), "{first}");
    let named = handle_after(&h, &db, SUBJECT, json!({"nickname": "Orpheus"})).await;
    assert_eq!(named, "orpheus");
    let kept = handle_after(&h, &db, SUBJECT, json!({"slack_id": "U0HEIDI"})).await;
    assert_eq!(kept, "orpheus", "a real handle stays");
    assert_eq!(count(&db, "SELECT count(*) FROM users").await, 1);
}

async fn shown_after(h: &Harness, db: &PgPool, subject: &str, profile: Value) -> String {
    handle_after(h, db, subject, profile).await;
    sqlx::query_scalar(
        "SELECT COALESCE(u.display_name, '') FROM users u JOIN identities i ON i.user_id = u.id WHERE i.subject = $1",
    )
    .bind(subject)
    .fetch_one(db)
    .await
    .unwrap()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_shown_name_follows_slack_at_each_sign_in(db: PgPool) {
    let h = Harness::new(db.clone()).await;
    let first = shown_after(&h, &db, SUBJECT, json!({"nickname": "Heidi"})).await;
    assert_eq!(first, "Heidi", "no Slack ID: the first name");
    let slack = shown_after(
        &h,
        &db,
        SUBJECT,
        json!({"slack_id": "U0HEIDI", "nickname": "Heidi"}),
    )
    .await;
    assert_eq!(
        slack, "Heidi H.",
        "spacing and capitals stay, the pronouns go"
    );
    let kept = shown_after(
        &h,
        &db,
        SUBJECT,
        json!({"slack_id": "U0GONE", "nickname": "Other"}),
    )
    .await;
    assert_eq!(
        kept, "Heidi H.",
        "when Slack has nothing, the name already shown stays"
    );
    let handle: String = sqlx::query_scalar("SELECT handle FROM users")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(
        handle, "heidi",
        "a handle made from the first name stays as it was"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_picture_follows_slack_and_only_slack_hosts_are_kept(db: PgPool) {
    let h = Harness::new(db.clone()).await;
    let picture = || async {
        sqlx::query_scalar::<_, Option<String>>("SELECT avatar_url FROM users")
            .fetch_one(&db)
            .await
            .unwrap()
    };
    handle_after(&h, &db, SUBJECT, json!({"nickname": "Heidi"})).await;
    assert_eq!(picture().await, None, "no Slack ID: no picture");
    handle_after(&h, &db, SUBJECT, json!({"slack_id": "U0HEIDI"})).await;
    assert_eq!(
        picture().await.as_deref(),
        Some("https://avatars.slack-edge.com/2026-07-01/1_abc_512.png")
    );
    handle_after(&h, &db, SUBJECT, json!({"slack_id": "U0ELSE"})).await;
    assert_eq!(
        picture().await.as_deref(),
        Some("https://avatars.slack-edge.com/2026-07-01/1_abc_512.png"),
        "an address on another site is dropped and the picture stays as it was"
    );
}

async fn count(db: &PgPool, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(db).await.unwrap()
}

/// Changes a member's handle as the web app does.
async fn put_handle(h: &Harness, session: &str, handle: &str) -> Reply {
    h.send(
        "PUT",
        "/api/v1/me/handle",
        Req {
            cookie: Some(session.to_owned()),
            origin: true,
            body: Some(json!({"handle": handle})),
            ..Req::default()
        },
    )
    .await
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn first_sign_in_creates_one_member_and_the_next_reuses_it(db: PgPool) {
    let h = Harness::new(db.clone()).await;
    let (reply, session) = h.sign_in("/projects", SUBJECT).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    assert_eq!(location(&reply), "/projects");
    let session = format!("tandem_session={}", session.expect("a session"));
    assert_eq!(count(&db, "SELECT count(*) FROM users").await, 1);
    let handle: String = sqlx::query_scalar("SELECT handle FROM users")
        .fetch_one(&db)
        .await
        .unwrap();
    assert!(
        handle.len() == 16
            && handle.starts_with("builder-")
            && handle[8..].chars().all(|c| c.is_ascii_hexdigit()),
        "random pseudonym, got {handle}"
    );
    // What the provider said is kept; nothing else about the person is.
    let row =
        sqlx::query("SELECT issuer, subject, verification_status, ysws_eligible FROM identities")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(row.get::<String, _>("subject"), SUBJECT);
    assert_eq!(row.get::<String, _>("issuer"), h.mock.base);
    assert_eq!(row.get::<String, _>("verification_status"), "verified");
    assert!(row.get::<bool, _>("ysws_eligible"));
    let me = h
        .send(
            "GET",
            "/api/v1/me",
            Req {
                cookie: Some(session.clone()),
                ..Req::default()
            },
        )
        .await;
    assert_eq!(me.body["handle"], handle);
    assert_eq!(me.body["hackclub"]["verification_status"], "verified");

    // A second sign-in with the same subject is the same member.
    let (again, session) = h.sign_in("/", SUBJECT).await;
    assert_eq!(again.status, StatusCode::SEE_OTHER, "{}", again.body);
    assert!(session.is_some());
    assert_eq!(count(&db, "SELECT count(*) FROM users").await, 1);
    assert_eq!(count(&db, "SELECT count(*) FROM identities").await, 1);
    let sessions: i64 = sqlx::query_scalar("SELECT count(DISTINCT user_id) FROM sessions")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(sessions, 1);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_wrong_state_is_refused(db: PgPool) {
    let h = Harness::new(db).await;
    let attempt = h.attempt("next=/", None).await;
    let token = id_token(&h.mock, &attempt.nonce, |_| {});
    h.mock.served.lock().unwrap().next_token = Some(token);
    let reply = h
        .finish("not-a-state-we-issued", Some(&attempt.binding), None)
        .await;
    assert_refused(&reply, "/login?error=state");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_state_works_once(db: PgPool) {
    let h = Harness::new(db).await;
    let attempt = h.attempt("next=/", None).await;
    let token = id_token(&h.mock, &attempt.nonce, |_| {});
    assert_eq!(
        h.complete(&attempt, token.clone(), None).await.status,
        StatusCode::SEE_OTHER
    );
    let reused = h.complete(&attempt, token, None).await;
    assert_refused(&reused, "/login?error=state");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_expired_state_is_refused(db: PgPool) {
    let h = Harness::new(db.clone()).await;
    let attempt = h.attempt("next=/", None).await;
    sqlx::query("UPDATE sign_in_states SET expires_at = now() - interval '1 minute'")
        .execute(&db)
        .await
        .unwrap();
    let token = id_token(&h.mock, &attempt.nonce, |_| {});
    assert_refused(
        &h.complete(&attempt, token, None).await,
        "/login?error=state",
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_missing_or_another_browsers_binding_is_refused(db: PgPool) {
    let h = Harness::new(db).await;
    // No cookie at all: the state alone isn't enough.
    let first = h.attempt("next=/", None).await;
    let token = id_token(&h.mock, &first.nonce, |_| {});
    h.mock.served.lock().unwrap().next_token = Some(token.clone());
    assert_refused(
        &h.finish(&first.state, None, None).await,
        "/login?error=state",
    );

    // A state started in one browser, finished with the cookie from another attempt.
    let mine = h.attempt("next=/", None).await;
    let theirs = h.attempt("next=/", None).await;
    h.mock.served.lock().unwrap().next_token = Some(token);
    assert_refused(
        &h.finish(&mine.state, Some(&theirs.binding), None).await,
        "/login?error=state",
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_token_that_fails_any_check_is_refused(db: PgPool) {
    let h = Harness::new(db).await;
    let cases: [(&str, fn(&mut Value)); 7] = [
        ("a different nonce", |c| c["nonce"] = json!("another-nonce")),
        ("no nonce", |c| {
            c.as_object_mut().unwrap().remove("nonce");
        }),
        ("the wrong audience", |c| c["aud"] = json!("someone-else")),
        ("the wrong issuer", |c| {
            c["iss"] = json!("https://evil.example")
        }),
        ("an expired token", |c| {
            c["iat"] = json!(now() - 7200);
            c["exp"] = json!(now() - 3600);
        }),
        ("an issue time in the future", |c| {
            c["iat"] = json!(now() + 3600);
            c["exp"] = json!(now() + 7200);
        }),
        ("an empty subject", |c| c["sub"] = json!("")),
    ];
    for (what, edit) in cases {
        let attempt = h.attempt("next=/", None).await;
        let token = id_token(&h.mock, &attempt.nonce, edit);
        assert_refused(
            &h.complete(&attempt, token, None).await,
            "/login?error=identity",
        );
        assert_eq!(
            count(&h.state.db, "SELECT count(*) FROM users").await,
            0,
            "{what}"
        );
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_tampered_signature_is_refused(db: PgPool) {
    let h = Harness::new(db).await;
    let attempt = h.attempt("next=/", None).await;
    let token = id_token(&h.mock, &attempt.nonce, |_| {});
    let mut parts = token.split('.');
    let (head, _, sig) = (
        parts.next().unwrap(),
        parts.next().unwrap(),
        parts.next().unwrap(),
    );
    let mut claims: Value = serde_json::from_slice(
        &URL_SAFE_NO_PAD
            .decode(token.split('.').nth(1).unwrap())
            .unwrap(),
    )
    .unwrap();
    claims["sub"] = json!("ident!someone-else");
    let forged = format!(
        "{head}.{}.{sig}",
        URL_SAFE_NO_PAD.encode(claims.to_string())
    );
    assert_refused(
        &h.complete(&attempt, forged, None).await,
        "/login?error=identity",
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn unsigned_and_hmac_tokens_are_refused(db: PgPool) {
    let h = Harness::new(db).await;
    let claims_of = |nonce: &str| {
        json!({
            "iss": h.mock.base, "aud": CLIENT_ID, "sub": SUBJECT, "iat": now(), "exp": now() + 600,
            "nonce": nonce, "verification_status": "verified",
        })
    };
    // alg none, with an empty signature.
    let attempt = h.attempt("next=/", None).await;
    let head = URL_SAFE_NO_PAD.encode(json!({"alg": "none", "kid": KID}).to_string());
    let none = format!(
        "{head}.{}.",
        URL_SAFE_NO_PAD.encode(claims_of(&attempt.nonce).to_string())
    );
    assert_refused(
        &h.complete(&attempt, none, None).await,
        "/login?error=identity",
    );

    // HS256 keyed with the public key, which anyone can read.
    let attempt = h.attempt("next=/", None).await;
    let public_der = key().to_public_key().to_pkcs1_der().unwrap();
    let mut header = Header::new(Algorithm::HS256);
    header.kid = Some(KID.to_owned());
    let hs = jsonwebtoken::encode(
        &header,
        &claims_of(&attempt.nonce),
        &EncodingKey::from_secret(public_der.as_bytes()),
    )
    .unwrap();
    assert_refused(
        &h.complete(&attempt, hs, None).await,
        "/login?error=identity",
    );

    // An RS256 token with no key id can't be matched to a key.
    let attempt = h.attempt("next=/", None).await;
    let mut header = Header::new(Algorithm::RS256);
    header.kid = None;
    let no_kid = jsonwebtoken::encode(
        &header,
        &claims_of(&attempt.nonce),
        &EncodingKey::from_rsa_der(key().to_pkcs1_der().unwrap().as_bytes()),
    )
    .unwrap();
    assert_refused(
        &h.complete(&attempt, no_kid, None).await,
        "/login?error=identity",
    );
    assert_eq!(count(&h.state.db, "SELECT count(*) FROM users").await, 0);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_unknown_key_is_fetched_again_once_and_then_refused_or_accepted(db: PgPool) {
    let h = Harness::new(db).await;
    let other = RsaPrivateKey::new(&mut rand_core::UnwrapErr(getrandom::SysRng), 2048).unwrap();
    let attempt = h.attempt("next=/", None).await;
    let rotated = {
        let mut claims = json!({"iss": h.mock.base, "aud": CLIENT_ID, "sub": SUBJECT, "iat": now(), "exp": now() + 600, "nonce": attempt.nonce});
        claims["verification_status"] = json!("pending");
        sign(&other, "k2", &claims)
    };
    // The provider hasn't published k2, so it's refused after one fetch.
    assert_refused(
        &h.complete(&attempt, rotated.clone(), None).await,
        "/login?error=identity",
    );
    // Published now: the next sign-in fetches the set and accepts the token.
    h.mock.served.lock().unwrap().keys.push(jwk("k2", &other));
    let attempt = h.attempt("next=/", None).await;
    let claims_again = {
        let mut claims = json!({"iss": h.mock.base, "aud": CLIENT_ID, "sub": SUBJECT, "iat": now(), "exp": now() + 600, "nonce": attempt.nonce});
        claims["verification_status"] = json!("pending");
        sign(&other, "k2", &claims)
    };
    let reply = h.complete(&attempt, claims_again, None).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    let status: String = sqlx::query_scalar("SELECT verification_status FROM identities")
        .fetch_one(&h.state.db)
        .await
        .unwrap();
    assert_eq!(status, "pending");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn several_audiences_need_azp_for_this_client(db: PgPool) {
    let h = Harness::new(db).await;
    let attempt = h.attempt("next=/", None).await;
    let token = id_token(&h.mock, &attempt.nonce, |c| {
        c["aud"] = json!([CLIENT_ID, "other-client"]);
        c.as_object_mut().unwrap().remove("azp");
    });
    assert_refused(
        &h.complete(&attempt, token, None).await,
        "/login?error=identity",
    );
    let attempt = h.attempt("next=/", None).await;
    let token = id_token(&h.mock, &attempt.nonce, |c| {
        c["aud"] = json!([CLIENT_ID, "other-client"])
    });
    assert_eq!(
        h.complete(&attempt, token, None).await.status,
        StatusCode::SEE_OTHER
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn open_redirects_are_refused(db: PgPool) {
    let h = Harness::new(db.clone()).await;
    for next in [
        "//evil.example",
        "/%5C%5Cevil.example",
        "/\\evil.example",
        "https://evil.example/",
        "javascript:alert(1)",
        "evil.example",
        "/%0d%0aSet-Cookie:x",
    ] {
        let reply = h
            .send(
                "GET",
                &format!(
                    "/api/v1/auth/hackclub/start?next={}",
                    url::form_urlencoded::byte_serialize(next.as_bytes()).collect::<String>()
                ),
                Req::default(),
            )
            .await;
        if next.starts_with("/%") {
            // Percent-encoded text is a plain path on this site, not an escape.
            assert_eq!(reply.status, StatusCode::SEE_OTHER, "{next}");
        } else {
            assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{next}");
            assert!(reply.headers.get(header::LOCATION).is_none(), "{next}");
        }
    }
    // A stored destination is checked again when the callback uses it.
    let attempt = h.attempt("next=/projects", None).await;
    sqlx::query("UPDATE sign_in_states SET next = '//evil.example'")
        .execute(&db)
        .await
        .unwrap();
    let token = id_token(&h.mock, &attempt.nonce, |_| {});
    assert_eq!(location(&h.complete(&attempt, token, None).await), "/");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_signed_in_member_connects_their_account(db: PgPool) {
    let h = Harness::new(db.clone()).await;
    let session = h.member("linking-member").await;
    let attempt = h.attempt("link=true", Some(&session)).await;
    let token = id_token(&h.mock, &attempt.nonce, |c| {
        c["sub"] = json!("ident!linked")
    });
    let reply = h.complete(&attempt, token, Some(&session)).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    assert_eq!(location(&reply), "/settings?hackclub=connected");
    assert!(
        cookie_named(&reply.headers, "tandem_session").is_none(),
        "no new session when linking"
    );
    let owner: Uuid =
        sqlx::query_scalar("SELECT user_id FROM identities WHERE subject = 'ident!linked'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(owner, h.user_id("linking-member").await);
    let me = h
        .send(
            "GET",
            "/api/v1/me",
            Req {
                cookie: Some(session),
                ..Req::default()
            },
        )
        .await;
    assert_eq!(me.body["hackclub"]["verification_status"], "verified");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn linking_needs_the_same_member_and_a_session(db: PgPool) {
    let h = Harness::new(db.clone()).await;
    let owner = h.member("first-member").await;
    let other = h.member("second-member").await;
    let attempt = h.attempt("link=true", Some(&owner)).await;
    let token = id_token(&h.mock, &attempt.nonce, |c| c["sub"] = json!("ident!mine"));
    let reply = h.complete(&attempt, token.clone(), Some(&other)).await;
    assert_eq!(location(&reply), "/settings?error=wrong_account");
    assert_eq!(count(&db, "SELECT count(*) FROM identities").await, 0);
    // The attempt is spent even though it failed.
    let reply = h.complete(&attempt, token, Some(&owner)).await;
    assert_eq!(location(&reply), "/login?error=state");

    // Starting without a session goes to sign-in, not to the provider.
    let reply = h
        .send(
            "GET",
            "/api/v1/auth/hackclub/start?link=true",
            Req::default(),
        )
        .await;
    assert_refused(&reply, "/login?error=signed_out");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_subject_linked_elsewhere_or_a_second_subject_is_refused(db: PgPool) {
    let h = Harness::new(db.clone()).await;
    let (_, _) = h.sign_in("/", "ident!taken").await;
    let second = h.member("someone-else").await;
    let attempt = h.attempt("link=true", Some(&second)).await;
    let token = id_token(&h.mock, &attempt.nonce, |c| c["sub"] = json!("ident!taken"));
    assert_eq!(
        location(&h.complete(&attempt, token, Some(&second)).await),
        "/settings?error=linked_elsewhere"
    );

    // A member who already has a Hack Club account can't add another.
    let first = h.member("taken-member").await;
    let attempt = h.attempt("link=true", Some(&first)).await;
    let token = id_token(&h.mock, &attempt.nonce, |c| c["sub"] = json!("ident!first"));
    assert_eq!(
        h.complete(&attempt, token, Some(&first)).await.status,
        StatusCode::SEE_OTHER
    );
    let attempt = h.attempt("link=true", Some(&first)).await;
    let token = id_token(&h.mock, &attempt.nonce, |c| {
        c["sub"] = json!("ident!second")
    });
    assert_eq!(
        location(&h.complete(&attempt, token, Some(&first)).await),
        "/settings?error=already_linked"
    );
    let owner: String = sqlx::query_scalar("SELECT subject FROM identities WHERE user_id = $1")
        .bind(h.user_id("taken-member").await)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(owner, "ident!first");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_disabled_sign_in_is_not_found(db: PgPool) {
    let h = Harness::setup(db, |_, config| config.hackclub = None).await;
    let start = h
        .send("GET", "/api/v1/auth/hackclub/start", Req::default())
        .await;
    assert_eq!(start.status, StatusCode::NOT_FOUND);
    let callback = h
        .send(
            "GET",
            "/api/v1/auth/hackclub/callback?code=x&state=y",
            Req::default(),
        )
        .await;
    assert_eq!(callback.status, StatusCode::NOT_FOUND);
    let methods = h.send("GET", "/api/v1/auth/methods", Req::default()).await;
    assert_eq!(
        methods.body,
        json!({"invite_code": true, "hackclub": false, "model_estimated": false, "model_synthetic": false})
    );
    // Only one of the ID and the secret is a mistake that stops startup.
    assert!(Settings::from_options("https://auth.hackclub.com", Some("id".into()), None).is_err());
    assert!(
        Settings::from_options("https://auth.hackclub.com", None, None)
            .unwrap()
            .is_none()
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn methods_say_what_is_on(db: PgPool) {
    let h = Harness::new(db).await;
    let methods = h.send("GET", "/api/v1/auth/methods", Req::default()).await;
    assert_eq!(
        methods.body,
        json!({"invite_code": true, "hackclub": true, "model_estimated": false, "model_synthetic": false})
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_unreachable_provider_is_a_provider_error(db: PgPool) {
    let h = Harness::setup(db, |_, config| {
        config.hackclub =
            Some(Settings::new("http://127.0.0.1:1", CLIENT_ID.into(), SECRET.into()).unwrap());
    })
    .await;
    let reply = h
        .send("GET", "/api/v1/auth/hackclub/start?next=/", Req::default())
        .await;
    assert_refused(&reply, "/login?error=provider");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_wrong_client_secret_is_a_provider_error(db: PgPool) {
    let h = Harness::setup(db, |mock, config| {
        config.hackclub =
            Some(Settings::new(&mock.base, CLIENT_ID.into(), "not-the-secret".into()).unwrap());
    })
    .await;
    let attempt = h.attempt("next=/", None).await;
    let token = id_token(&h.mock, &attempt.nonce, |_| {});
    assert_refused(
        &h.complete(&attempt, token, None).await,
        "/login?error=provider",
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_client_secret_never_reaches_a_browser_or_a_log(db: PgPool) {
    let h = Harness::new(db).await;
    let mut seen = String::new();
    let start = h
        .send("GET", "/api/v1/auth/hackclub/start?next=/", Req::default())
        .await;
    seen.push_str(&format!("{:?}{}", start.headers, start.body));
    let attempt = h.attempt("next=/", None).await;
    let token = id_token(&h.mock, &attempt.nonce, |_| {});
    let done = h.complete(&attempt, token, None).await;
    seen.push_str(&format!("{:?}{}", done.headers, done.body));
    let methods = h.send("GET", "/api/v1/auth/methods", Req::default()).await;
    seen.push_str(&format!("{:?}{}", methods.headers, methods.body));
    assert!(!seen.contains(SECRET));
    assert!(!format!("{:?}", h.state.config).contains(SECRET));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn deleting_an_account_removes_the_link_and_a_restored_backup_cannot_revive_it(db: PgPool) {
    let folder = std::env::temp_dir().join(format!("tandem-hackclub-journal-{}", Uuid::new_v4()));
    let mut h = Harness::new(db.clone()).await;
    let (journal, _) = Journal::open(&db, &folder).await.unwrap();
    h.state.journal = Some(journal);
    h.app = app(h.state.clone());

    let (_, session) = h.sign_in("/", "ident!leaving").await;
    let session = format!("tandem_session={}", session.unwrap());
    let handle: String = sqlx::query_scalar("SELECT handle FROM users")
        .fetch_one(&db)
        .await
        .unwrap();
    let user = h.user_id(&handle).await;
    let deleted = h
        .send(
            "DELETE",
            "/api/v1/account",
            Req {
                cookie: Some(session),
                origin: true,
                body: Some(json!({"confirm": handle})),
                ..Req::default()
            },
        )
        .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{}", deleted.body);
    assert_eq!(count(&db, "SELECT count(*) FROM identities").await, 0);

    // A backup from before the deletion brings the member and the link back. The journal deletes them again.
    sqlx::query("INSERT INTO users (id, handle) VALUES ($1, $2)")
        .bind(user)
        .bind(&handle)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO identities (issuer, subject, user_id, verification_status, ysws_eligible) VALUES ($1, 'ident!leaving', $2, 'verified', true)")
        .bind(&h.mock.base)
        .bind(user)
        .execute(&db)
        .await
        .unwrap();
    let (_, applied) = Journal::open(&db, &folder).await.unwrap();
    assert_eq!(applied, 1);
    assert_eq!(count(&db, "SELECT count(*) FROM identities").await, 0);
    assert_eq!(count(&db, "SELECT count(*) FROM users").await, 0);

    // Signing in with the same Hack Club account now makes a new member; the deleted one isn't back.
    let (reply, _) = h.sign_in("/", "ident!leaving").await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    let members: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM users")
        .fetch_all(&db)
        .await
        .unwrap();
    assert_eq!(members.len(), 1);
    assert_ne!(members[0], user);
    std::fs::remove_dir_all(&folder).unwrap();
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn export_includes_the_identity_record(db: PgPool) {
    let h = Harness::new(db).await;
    let (_, session) = h.sign_in("/", SUBJECT).await;
    let session = format!("tandem_session={}", session.unwrap());
    let export = h
        .send(
            "GET",
            "/api/v1/export",
            Req {
                cookie: Some(session),
                ..Req::default()
            },
        )
        .await;
    assert_eq!(export.status, StatusCode::OK, "{}", export.body);
    let identities = &export.body["identities"][0];
    assert_eq!(identities["subject"], SUBJECT);
    assert_eq!(identities["verification_status"], "verified");
    assert_eq!(identities["ysws_eligible"], true);
    let text = export.body.to_string();
    assert!(!text.contains("access-not-stored") && !text.contains("refresh-not-stored"));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn disconnecting_removes_the_link_and_needs_the_web_app(db: PgPool) {
    let h = Harness::new(db).await;
    let (_, session) = h.sign_in("/", SUBJECT).await;
    let session = format!("tandem_session={}", session.unwrap());
    let no_origin = h
        .send(
            "DELETE",
            "/api/v1/auth/hackclub",
            Req {
                cookie: Some(session.clone()),
                ..Req::default()
            },
        )
        .await;
    assert_eq!(no_origin.status, StatusCode::FORBIDDEN);
    let gone = h
        .send(
            "DELETE",
            "/api/v1/auth/hackclub",
            Req {
                cookie: Some(session.clone()),
                origin: true,
                ..Req::default()
            },
        )
        .await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT);
    let me = h
        .send(
            "GET",
            "/api/v1/me",
            Req {
                cookie: Some(session.clone()),
                ..Req::default()
            },
        )
        .await;
    assert!(me.body.get("hackclub").is_none());
    let again = h
        .send(
            "DELETE",
            "/api/v1/auth/hackclub",
            Req {
                cookie: Some(session),
                origin: true,
                ..Req::default()
            },
        )
        .await;
    assert_eq!(again.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn members_change_their_handle_and_taken_or_bad_ones_are_refused(db: PgPool) {
    let h = Harness::new(db).await;
    let mover = h.member("old-name").await;
    let other = h.member("other-name").await;
    assert_eq!(
        put_handle(&h, &mover, "new-name").await.status,
        StatusCode::NO_CONTENT
    );
    let me = h
        .send(
            "GET",
            "/api/v1/me",
            Req {
                cookie: Some(mover.clone()),
                ..Req::default()
            },
        )
        .await;
    assert_eq!(me.body["handle"], "new-name");
    let old = h
        .send("GET", "/api/v1/public/old-name", Req::default())
        .await;
    assert_eq!(
        old.status,
        StatusCode::NOT_FOUND,
        "the old handle isn't kept"
    );
    let taken = put_handle(&h, &other, "new-name").await;
    assert_eq!(taken.status, StatusCode::CONFLICT);
    assert_eq!(taken.body["code"], "handle_taken");
    for bad in ["Bad Name", "ab", "-starts-with-hyphen", "UPPER"] {
        assert_eq!(
            put_handle(&h, &other, bad).await.status,
            StatusCode::BAD_REQUEST,
            "{bad}"
        );
    }
    let no_origin = h
        .send(
            "PUT",
            "/api/v1/me/handle",
            Req {
                cookie: Some(other),
                body: Some(json!({"handle": "fine-name"})),
                ..Req::default()
            },
        )
        .await;
    assert_eq!(no_origin.status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn expired_sign_in_states_are_removed_by_retention(db: PgPool) {
    let h = Harness::new(db.clone()).await;
    let _ = h.attempt("next=/", None).await;
    let _ = h.attempt("next=/", None).await;
    sqlx::query("UPDATE sign_in_states SET expires_at = now() - interval '1 minute' WHERE digest = (SELECT digest FROM sign_in_states LIMIT 1)")
        .execute(&db)
        .await
        .unwrap();
    retention::expire(&h.state, chrono::Utc::now().timestamp_millis())
        .await
        .unwrap();
    assert_eq!(count(&db, "SELECT count(*) FROM sign_in_states").await, 1);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn starts_are_rate_limited_per_visitor(db: PgPool) {
    let h = Harness::setup(db, |_, config| {
        config.client_address = ClientAddress::Forwarded
    })
    .await;
    for _ in 0..20 {
        let reply = h
            .send(
                "GET",
                "/api/v1/auth/hackclub/start?next=/",
                Req {
                    forwarded: Some("203.0.113.7"),
                    ..Req::default()
                },
            )
            .await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER);
    }
    let blocked = h
        .send(
            "GET",
            "/api/v1/auth/hackclub/start?next=/",
            Req {
                forwarded: Some("203.0.113.7"),
                ..Req::default()
            },
        )
        .await;
    assert_eq!(blocked.status, StatusCode::TOO_MANY_REQUESTS);
}

#[test]
fn the_openapi_document_lists_the_sign_in_routes() {
    let (_, doc) = tandem_server::api();
    for path in [
        "/api/v1/auth/methods",
        "/api/v1/auth/hackclub/start",
        "/api/v1/auth/hackclub/callback",
        "/api/v1/auth/hackclub",
        "/api/v1/me/handle",
    ] {
        assert!(doc.paths.paths.contains_key(path), "{path} missing");
    }
    let json: Value = serde_json::from_str(&doc.to_json().unwrap()).unwrap();
    assert!(json["paths"]["/api/v1/auth/hackclub/start"]["get"]["parameters"].is_array());
}
