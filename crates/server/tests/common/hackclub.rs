// SPDX-License-Identifier: AGPL-3.0-only
//! A mock Hack Club provider on 127.0.0.1 for the tests that need a sign-in with Hack Club. Its key is made when the
//! tests run, so none is committed. The same mock is in `tests/hackclub.rs`.

use super::{Auth, Harness, ORIGIN, Reply};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use rsa::PrivateKey as RsaPrivateKey;
use rsa::pkcs1::EncodeRsaPrivateKey;
use rsa::traits::PublicKeyParts;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::sync::{Arc, Mutex, OnceLock};
use tandem_engine::Policy;
use tandem_server::hackclub::Settings;
use tandem_server::{AppState, Config, app};
use url::Url;

pub const CLIENT_ID: &str = "tandem-client-id";
pub const SECRET: &str = "tandem-client-secret-do-not-leak";
pub const KID: &str = "k1";
pub const REDIRECT: &str = "https://tandem.test/api/v1/auth/hackclub/callback";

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

#[derive(Default)]
struct Served {
    next_token: Option<String>,
}

#[derive(Clone)]
pub struct Mock {
    pub base: String,
    served: Arc<Mutex<Served>>,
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

async fn keys() -> Json<Value> {
    Json(json!({ "keys": [jwk(KID, key())] }))
}

/// Hands out the ID token the test prepared, once the client authenticates.
async fn token(State(mock): State<Mock>, headers: HeaderMap) -> Response {
    let basic = format!("Basic {}", STANDARD.encode(format!("{CLIENT_ID}:{SECRET}")));
    if headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        != Some(basic.as_str())
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Some(id_token) = mock.served.lock().unwrap().next_token.take() else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    Json(json!({"id_token": id_token, "access_token": "not-stored", "token_type": "Bearer"}))
        .into_response()
}

/// A harness whose server has Hack Club sign-in on, against a mock provider.
pub async fn harness(db: PgPool) -> (Harness, Mock) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let mock = Mock {
        base: base.clone(),
        served: Arc::new(Mutex::new(Served::default())),
    };
    let routes = Router::new()
        .route("/.well-known/openid-configuration", get(discovery))
        .route("/oauth/discovery/keys", get(keys))
        .route("/oauth/token", post(token))
        .with_state(mock.clone());
    tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
    let mut config = Config::new(ORIGIN, Policy::strict()).unwrap();
    config.hackclub = Some(Settings::new(&base, CLIENT_ID.into(), SECRET.into()).unwrap());
    let state = AppState::new(db, config);
    (
        Harness {
            app: app(state.clone()),
            state,
        },
        mock,
    )
}

/// An ID token for `subject`, signed with the mock's key, bound to `nonce`.
pub fn id_token(mock: &Mock, nonce: &str, subject: &str) -> String {
    let now = chrono::Utc::now().timestamp();
    let claims = json!({
        "iss": mock.base, "aud": CLIENT_ID, "azp": CLIENT_ID, "sub": subject,
        "iat": now, "exp": now + 600, "nonce": nonce,
        "verification_status": "verified", "ysws_eligible": true,
    });
    sign(key(), KID, &claims)
}

/// What the browser was sent when a sign-in started: the state and nonce the provider sees, and the binding cookie.
pub struct Attempt {
    pub state: String,
    pub nonce: String,
    pub binding: String,
    /// Where the provider was asked to send the browser.
    pub authorize: Url,
}

fn cookie_named(headers: &HeaderMap, name: &str) -> Option<String> {
    let prefix = format!("{name}=");
    headers
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find_map(|v| v.strip_prefix(&prefix))
        .map(|rest| rest.split(';').next().unwrap_or_default().to_owned())
}

/// The session cookie a reply set, if any, as a `Cookie` header value.
pub fn session_of(reply: &Reply) -> Option<String> {
    cookie_named(&reply.headers, "tandem_session").map(|v| format!("tandem_session={v}"))
}

pub fn location(reply: &Reply) -> String {
    reply
        .headers
        .get(header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned()
}

/// Starts a sign-in (or a re-confirmation, with `reauth=true`) and reads where the browser was sent.
pub async fn attempt(h: &Harness, query: &str, session: Option<&str>) -> Attempt {
    let reply = h
        .send(
            "GET",
            &format!("/api/v1/auth/hackclub/start?{query}"),
            &Auth {
                cookie: session.map(str::to_owned),
                ..Default::default()
            },
            String::new(),
        )
        .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    let authorize = Url::parse(&location(&reply)).unwrap();
    let param = |name: &str| {
        authorize
            .query_pairs()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.into_owned())
            .unwrap_or_else(|| panic!("{name} missing"))
    };
    Attempt {
        state: param("state"),
        nonce: param("nonce"),
        binding: cookie_named(&reply.headers, "tandem_hackclub").expect("binding cookie"),
        authorize,
    }
}

/// Sends the browser back from the provider with the ID token it was given.
pub async fn complete(
    h: &Harness,
    mock: &Mock,
    attempt: &Attempt,
    token: String,
    session: Option<&str>,
) -> Reply {
    mock.served.lock().unwrap().next_token = Some(token);
    let mut cookies = vec![format!("tandem_hackclub={}", attempt.binding)];
    cookies.extend(session.map(str::to_owned));
    h.send(
        "GET",
        &format!(
            "/api/v1/auth/hackclub/callback?code=auth-code&state={}",
            attempt.state
        ),
        &Auth {
            cookie: Some(cookies.join("; ")),
            ..Default::default()
        },
        String::new(),
    )
    .await
}
