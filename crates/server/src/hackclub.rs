// SPDX-License-Identifier: AGPL-3.0-only
//! Sign in with Hack Club (OpenID Connect, authorization code flow). Off unless the server has a client ID and secret.
//! Only the subject, issuer, verification fields, times and a digest of the Slack ID are stored; the ID token is checked and then dropped. The
//! Slack display name (or first name) names the member: it becomes the name shown, refreshed at each sign-in, and
//! the handle of a new member.
//!
//! The attempt is bound to the browser that started it by a cookie whose digest is stored with the state, so a link
//! planted by someone else can't sign this browser into their account. Every failure is a redirect carrying a short
//! code and nothing about the provider.

use crate::AppState;
use crate::accounts;
use crate::auth::{self, Caller, Prefix};
use crate::error::{Problem, Result};
use axum::extract::{OriginalUri, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use jsonwebtoken::{Algorithm, DecodingKey, Validation};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, Row, Transaction};
use std::collections::HashMap;
use std::fmt;
use std::time::Duration;
use tokio::sync::{OnceCell, RwLock};
use unicode_normalization::UnicodeNormalization;
use url::Url;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

/// The only scopes asked for: no email, address, phone or birthdate. `profile` and `slack_id` are only read to pick a
/// handle; the Hack Club app has to have all four ticked.
const SCOPE: &str = "openid profile slack_id verification_status";
/// The longest handle taken from a name, leaving room for a suffix under the 32-character limit.
const NAME_LENGTH: usize = 27;
/// Longest name shown for a member.
const SHOWN_LENGTH: usize = 80;
const BINDING: &str = "tandem_hackclub";
const BINDING_PATH: &str = "/api/v1/auth/hackclub";
const SITE_FLOW: &str = "site.";
const LOGIN: &str = "/login";
const SETTINGS: &str = "/settings";
const STATUSES: [&str; 4] = ["needs_submission", "pending", "verified", "ineligible"];
/// Provider responses are read up to this size and no further.
const MAX_BODY: usize = 64 * 1024;

/// Why a sign-in didn't finish: a short code the sign-in page turns into a sentence.
type Outcome<T> = std::result::Result<T, &'static str>;

/// The Hack Club Auth app this server signs members in with.
#[derive(Clone)]
pub struct Settings {
    /// No trailing slash, such as https://auth.hackclub.com.
    pub issuer: String,
    pub client_id: String,
    client_secret: String,
    /// Where Slack display names are looked up by Slack ID: a Cachet server. None skips the lookup.
    pub profiles: Option<String>,
}

impl fmt::Debug for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Settings")
            .field("issuer", &self.issuer)
            .field("client_id", &self.client_id)
            .field("client_secret", &"<redacted>")
            .finish()
    }
}

/// https, or plain http to this computer (tests and local development only).
fn allowed(url: &Url) -> bool {
    match url.scheme() {
        "https" => true,
        "http" => matches!(url.host_str(), Some("127.0.0.1" | "localhost")),
        _ => false,
    }
}

impl Settings {
    /// Off when neither the client ID nor the secret is set. Setting only one is a mistake, so it fails at start.
    pub fn from_options(
        issuer: &str,
        client_id: Option<String>,
        client_secret: Option<String>,
    ) -> anyhow::Result<Option<Settings>> {
        match (client_id, client_secret) {
            (None, None) => Ok(None),
            (Some(id), Some(secret)) => Settings::new(issuer, id, secret).map(Some),
            _ => anyhow::bail!(
                "set both TANDEM_HACKCLUB_CLIENT_ID and TANDEM_HACKCLUB_CLIENT_SECRET, or neither"
            ),
        }
    }

    pub fn new(issuer: &str, client_id: String, client_secret: String) -> anyhow::Result<Settings> {
        let parsed = Url::parse(issuer).ok().filter(|u| {
            allowed(u)
                && u.username().is_empty()
                && u.password().is_none()
                && u.query().is_none()
                && u.fragment().is_none()
        });
        let Some(url) = parsed else {
            anyhow::bail!(
                "TANDEM_HACKCLUB_ISSUER must be an https URL such as https://auth.hackclub.com"
            );
        };
        anyhow::ensure!(
            !client_id.is_empty() && !client_secret.is_empty(),
            "the Hack Club client ID and secret can't be empty"
        );
        Ok(Settings {
            issuer: url.as_str().trim_end_matches('/').to_owned(),
            client_id,
            client_secret,
            profiles: None,
        })
    }

    /// Looks Slack display names up on this Cachet server. An empty string leaves the lookup off.
    pub fn with_profiles(mut self, url: &str) -> anyhow::Result<Settings> {
        let url = url.trim_end_matches('/');
        if url.is_empty() {
            return Ok(self);
        }
        anyhow::ensure!(
            Url::parse(url).is_ok_and(|u| allowed(&u)),
            "TANDEM_SLACK_PROFILES must be an https URL such as https://cachet.dunkirk.sh, or empty"
        );
        self.profiles = Some(url.to_owned());
        Ok(self)
    }
}

struct Endpoints {
    authorize: Url,
    token: Url,
    jwks: Url,
}

/// Talks to the provider. The discovery document is read once; keys are read again only when a token names a key
/// that isn't cached (a rotation).
pub struct Provider {
    pub settings: Settings,
    http: reqwest::Client,
    endpoints: OnceCell<Endpoints>,
    keys: RwLock<HashMap<String, DecodingKey>>,
}

/// The claims read from the ID token. Everything else in it is ignored.
#[derive(Deserialize)]
pub struct Claims {
    pub sub: String,
    /// A string, or a list when the token has several audiences.
    aud: serde_json::Value,
    azp: Option<String>,
    exp: i64,
    iat: i64,
    pub nonce: Option<String>,
    pub verification_status: Option<String>,
    pub ysws_eligible: Option<bool>,
    /// The member's first name, in Hack Club's words.
    nickname: Option<String>,
    slack_id: Option<String>,
}

impl Provider {
    pub fn new(settings: Settings) -> Self {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10))
            .connect_timeout(Duration::from_secs(5))
            .no_proxy()
            .build()
            .expect("the HTTP client builds");
        Provider {
            settings,
            http,
            endpoints: OnceCell::new(),
            keys: RwLock::new(HashMap::new()),
        }
    }

    async fn endpoints(&self) -> Outcome<&Endpoints> {
        self.endpoints.get_or_try_init(|| self.discover()).await
    }

    async fn discover(&self) -> Outcome<Endpoints> {
        #[derive(Deserialize)]
        struct Document {
            issuer: String,
            authorization_endpoint: String,
            token_endpoint: String,
            jwks_uri: String,
        }
        let url = format!("{}/.well-known/openid-configuration", self.settings.issuer);
        let document: Document = self.fetch(self.http.get(url)).await?;
        if document.issuer != self.settings.issuer {
            return Err("provider");
        }
        Ok(Endpoints {
            authorize: endpoint(&document.authorization_endpoint)?,
            token: endpoint(&document.token_endpoint)?,
            jwks: endpoint(&document.jwks_uri)?,
        })
    }

    /// Sends a request and reads a JSON body of at most `MAX_BODY` bytes. Redirects are never followed.
    async fn fetch<T: DeserializeOwned>(&self, request: reqwest::RequestBuilder) -> Outcome<T> {
        let response = request.send().await.map_err(|error| {
            tracing::warn!(%error, "Hack Club didn't answer");
            "provider"
        })?;
        if !response.status().is_success() {
            tracing::warn!(status = %response.status(), "Hack Club refused a request");
            return Err("provider");
        }
        let body = read(response).await?;
        serde_json::from_slice(&body).map_err(|_| "provider")
    }

    /// The Slack display name and picture for a Slack ID. None when there's no lookup server or it has nothing: a
    /// sign-in never fails or waits long for a name.
    async fn slack_profile(&self, id: &str) -> Option<SlackProfile> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Profile {
            display_name: String,
            image_url: Option<String>,
        }
        let base = self.settings.profiles.as_deref()?;
        // The ID goes into a path.
        if !(2..=20).contains(&id.len()) || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return None;
        }
        for attempt in 0..2 {
            let response = self
                .http
                .get(format!("{base}/users/{id}"))
                .timeout(Duration::from_secs(3))
                .send()
                .await
                .ok()?;
            match response.status() {
                StatusCode::OK => {
                    let body = read(response).await.ok()?;
                    let profile: Profile = serde_json::from_slice(&body).ok()?;
                    return Some(SlackProfile {
                        name: Some(profile.display_name).filter(|name| name != "Unknown"),
                        avatar: profile.image_url.as_deref().and_then(slack_picture),
                    });
                }
                // Not cached yet: the server fetches it from Slack in the background.
                StatusCode::ACCEPTED if attempt == 0 => {
                    tokio::time::sleep(Duration::from_millis(1500)).await;
                }
                _ => return None,
            }
        }
        None
    }

    /// Trades the one-time code for an ID token. The access and refresh tokens aren't wanted and are dropped.
    async fn exchange(&self, code: &str, redirect_uri: &str) -> Outcome<String> {
        #[derive(Deserialize)]
        struct Tokens {
            id_token: String,
        }
        let token = self.endpoints().await?.token.clone();
        // client_secret_basic: the secret goes in a header, never in a URL or a log line.
        let form = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("grant_type", "authorization_code")
            .append_pair("code", code)
            .append_pair("redirect_uri", redirect_uri)
            .finish();
        let request = self
            .http
            .post(token)
            .basic_auth(&self.settings.client_id, Some(&self.settings.client_secret))
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(form);
        let tokens: Tokens = self.fetch(request).await?;
        Ok(tokens.id_token)
    }

    /// Checks the whole ID token: RS256 only, a cached key named by its kid, issuer, audience, expiry and issue time,
    /// a subject, and azp when there are several audiences. The nonce is checked by the caller.
    async fn verify(&self, token: &str) -> Outcome<Claims> {
        let header = jsonwebtoken::decode_header(token).map_err(|_| "identity")?;
        if header.alg != Algorithm::RS256 {
            return Err("identity");
        }
        let kid = header.kid.ok_or("identity")?;
        let key = self.key(&kid).await?;
        let mut validation = Validation::new(Algorithm::RS256);
        validation.set_issuer(&[self.settings.issuer.as_str()]);
        validation.set_audience(&[self.settings.client_id.as_str()]);
        validation.set_required_spec_claims(&["exp", "iat", "iss", "aud", "sub"]);
        let claims = jsonwebtoken::decode::<Claims>(token, &key, &validation)
            .map_err(|error| {
                tracing::info!(%error, "ID token refused");
                "identity"
            })?
            .claims;
        let now = Utc::now().timestamp();
        let several = claims.aud.as_array().is_some_and(|all| all.len() > 1);
        let for_us = !several || claims.azp.as_deref() == Some(self.settings.client_id.as_str());
        let issued = claims.iat <= now + 60 && claims.exp > claims.iat;
        if for_us && issued && (1..=200).contains(&claims.sub.len()) {
            Ok(claims)
        } else {
            Err("identity")
        }
    }

    async fn key(&self, kid: &str) -> Outcome<DecodingKey> {
        if let Some(key) = self.keys.read().await.get(kid) {
            return Ok(key.clone());
        }
        // Not cached: the provider may have rotated, so read the set once more.
        #[derive(Deserialize)]
        struct Set {
            keys: Vec<Jwk>,
        }
        #[derive(Deserialize)]
        struct Jwk {
            kty: String,
            kid: Option<String>,
            #[serde(default)]
            n: String,
            #[serde(default)]
            e: String,
        }
        let jwks = self.endpoints().await?.jwks.clone();
        let set: Set = self.fetch(self.http.get(jwks)).await?;
        let fresh: HashMap<String, DecodingKey> = set
            .keys
            .into_iter()
            .filter(|k| k.kty == "RSA")
            .filter_map(|k| Some((k.kid?, DecodingKey::from_rsa_components(&k.n, &k.e).ok()?)))
            .collect();
        let found = fresh.get(kid).cloned();
        *self.keys.write().await = fresh;
        found.ok_or("identity")
    }
}

async fn read(mut response: reqwest::Response) -> Outcome<Vec<u8>> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "provider")? {
        if body.len() + chunk.len() > MAX_BODY {
            return Err("provider");
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// A handle made from a name, such as "Zoë Q. (she/her)" to zoe-q. None when too little of it can be spelled in a handle.
fn handle_from(name: &str) -> Option<String> {
    // Slack names often carry pronouns or a status after a bracket or a bar.
    let name = name.split(['(', '[', '|']).next().unwrap_or_default();
    let mut handle = String::new();
    // Decomposed, so an accented letter keeps its letter and only the accent is dropped.
    for c in name.nfkd().filter(|c| !('\u{300}'..='\u{36f}').contains(c)) {
        if c.is_ascii_alphanumeric() {
            handle.push(c.to_ascii_lowercase());
        } else if !handle.is_empty() && !handle.ends_with('-') {
            handle.push('-');
        }
    }
    // A long name stops after a whole word, not in the middle of one.
    if handle.len() > NAME_LENGTH {
        let mid_word = handle.as_bytes()[NAME_LENGTH] != b'-';
        handle.truncate(NAME_LENGTH);
        if mid_word && let Some(dash) = handle.rfind('-').filter(|dash| *dash >= 3) {
            handle.truncate(dash);
        }
    }
    let handle = handle.trim_end_matches('-');
    accounts::valid_handle(handle).then(|| handle.to_owned())
}

/// Control characters and the invisible ones that steer text direction or hide in a name.
fn invisible(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

/// What Slack has on a member that is shown: a name and a picture, either of which may be missing.
struct SlackProfile {
    name: Option<String>,
    avatar: Option<String>,
}

/// A picture address, kept only when it is on Slack's own picture host and fits the column's rule, so a lookup server
/// can never point a page at another site.
fn slack_picture(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://avatars.slack-edge.com/")?;
    let fits = (1..=200).contains(&rest.len())
        && rest
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'/' | b'-'));
    fits.then(|| url.to_owned())
}

/// The name to show for a member, from "Heidi H. (she/her)" to "Heidi H.". Spacing and capitals are kept; a bracket
/// or a bar ends it, as in a handle. A long one stops after a whole word. None when there is no letter or digit.
fn shown_name(name: &str) -> Option<String> {
    let name = name.split(['(', '[', '|']).next().unwrap_or_default();
    let name = name
        .split_whitespace()
        .map(|word| word.chars().filter(|c| !invisible(*c)).collect::<String>())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let name = match name.char_indices().nth(SHOWN_LENGTH) {
        Some((end, _)) => {
            let cut = &name[..end];
            let whole = name[end..].starts_with(' ');
            match cut.rfind(' ') {
                Some(space) if !whole && space > 0 => &cut[..space],
                _ => cut,
            }
            .to_owned()
        }
        None => name,
    };
    let name = name.trim();
    (name.chars().filter(|c| c.is_alphanumeric()).count() >= 2).then(|| name.to_owned())
}

/// A handle nobody chose, like builder-1a2b3c4d.
fn placeholder(handle: &str) -> bool {
    handle.strip_prefix("builder-").is_some_and(|rest| {
        rest.len() == 8 && rest.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// What a sign-in names the member: the name shown, and a handle when they're new or still have a placeholder.
#[derive(Default)]
struct Names {
    shown: Option<String>,
    avatar: Option<String>,
    handle: Option<String>,
}

/// Looked up before the sign-in's transaction, so nothing is locked while another server answers. The Slack name is
/// asked for at every sign-in, so a change of name there shows up here; when Slack has nothing, the name already
/// shown stays, and a first name is used only if there is none.
async fn wanted_names(state: &AppState, provider: &Provider, claims: &Claims) -> Outcome<Names> {
    let row = sqlx::query(
        "SELECT u.handle, u.display_name FROM identities i JOIN users u ON u.id = i.user_id WHERE i.issuer = $1 AND i.subject = $2",
    )
    .bind(provider.settings.issuer.as_str())
    .bind(&claims.sub)
    .fetch_optional(&state.db)
    .await
    .map_err(db)?;
    let (current, shown) = match &row {
        Some(row) => (
            Some(row.get::<String, _>("handle")),
            row.get::<Option<String>, _>("display_name"),
        ),
        None => (None, None),
    };
    let profile = match claims.slack_id.as_deref() {
        Some(id) => provider.slack_profile(id).await,
        None => None,
    };
    let slack = profile.as_ref().and_then(|p| p.name.clone());
    let avatar = profile.and_then(|p| p.avatar);
    let first = claims.nickname.as_deref();
    let shown = slack
        .as_deref()
        .and_then(shown_name)
        .or(shown)
        .or_else(|| first.and_then(shown_name));
    let handle = current
        .as_deref()
        .is_none_or(placeholder)
        .then(|| {
            slack
                .as_deref()
                .and_then(handle_from)
                .or_else(|| first.and_then(handle_from))
        })
        .flatten();
    Ok(Names {
        shown,
        avatar,
        handle,
    })
}

/// The name itself, then numbered, then with a random ending, for when others got there first.
fn choices(base: &str) -> impl Iterator<Item = String> + '_ {
    std::iter::once(base.to_owned())
        .chain((2..=5).map(move |n| format!("{base}-{n}")))
        .chain((0..3).map(move |_| format!("{base}-{:04x}", rand::random::<u16>())))
}

fn endpoint(text: &str) -> Outcome<Url> {
    let url = Url::parse(text).map_err(|_| "provider")?;
    if allowed(&url) {
        Ok(url)
    } else {
        Err("provider")
    }
}

fn db(error: sqlx::Error) -> &'static str {
    tracing::error!(%error, "database error during Hack Club sign-in");
    "unavailable"
}

/// A path on this site: one leading slash, ASCII, no backslash or control characters, and it stays on this origin.
fn safe_next(next: Option<&str>, origin: &str) -> Option<String> {
    let next = next.unwrap_or("/");
    let plain = next.len() <= 1024
        && next.is_ascii()
        && next.starts_with('/')
        && !next.starts_with("//")
        && !next.contains('\\')
        && !next.chars().any(char::is_control);
    if !plain {
        return None;
    }
    let base = Url::parse(origin).ok()?;
    (base.join(next).ok()?.origin() == base.origin()).then(|| next.to_owned())
}

fn redirect_uri(state: &AppState) -> String {
    format!("{}/api/v1/auth/hackclub/callback", state.config.origin)
}

fn binding_cookie(state: &AppState, value: &str, max_age: i64) -> String {
    let secure = if state.config.origin.starts_with("https://") {
        "; Secure"
    } else {
        ""
    };
    format!(
        "{BINDING}={value}; Path={BINDING_PATH}; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure}"
    )
}

/// A redirect that also sets cookies.
fn redirect(location: &str, cookies: &[String]) -> Response {
    let mut response = (
        StatusCode::SEE_OTHER,
        [(header::LOCATION, location.to_owned())],
    )
        .into_response();
    for cookie in cookies {
        let value = HeaderValue::from_str(cookie).expect("cookies are ASCII");
        response.headers_mut().append(header::SET_COOKIE, value);
    }
    response
}

/// The member signed in on this browser, if any.
async fn session_user(db: &PgPool, headers: &HeaderMap) -> sqlx::Result<Option<Uuid>> {
    let Some(session) = auth::session_cookie(headers) else {
        return Ok(None);
    };
    sqlx::query_scalar("SELECT user_id FROM sessions WHERE digest = $1 AND expires_at > now()")
        .bind(auth::digest(session))
        .fetch_optional(db)
        .await
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct Start {
    /// Where to go after signing in: a path on this site. Defaults to /.
    pub next: Option<String>,
    /// Connect Hack Club to the member signed in on this browser, instead of signing in.
    #[serde(default)]
    pub link: bool,
    /// Confirm the signed-in member again before a sensitive action. Hack Club must ask for a login (prompt=login), and
    /// only the Hack Club account already linked to this member can finish it. The session it gives is fresh.
    #[serde(default)]
    pub reauth: bool,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct Callback {
    pub code: Option<String>,
    pub state: Option<String>,
    /// Set by Hack Club when the member doesn't approve.
    pub error: Option<String>,
}

/// One sign-in attempt, consumed by the callback.
struct Flow {
    next: String,
    /// Set when a signed-in member is connecting their account, or confirming who they are.
    user: Option<Uuid>,
    /// Confirming the member again: the same linked account must sign in, and it gets a fresh session.
    reauth: bool,
    nonce: Vec<u8>,
}

struct Landing {
    to: String,
    session: Option<String>,
}

/// Starts a sign-in, or connects the signed-in member's account, and sends the browser to Hack Club.
#[utoipa::path(get, path = "/api/v1/auth/hackclub/start", tag = "account", params(Start),
    responses((status = 303, description = "To Hack Club, with a cookie that binds the attempt to this browser."),
        (status = 400, description = "next isn't a path on this site."),
        (status = 404, description = "Sign in with Hack Club is off.")))]
pub async fn start(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Start>,
) -> Response {
    let Some(provider) = state.hackclub.clone() else {
        return Problem::not_found().into_response();
    };
    if query.reauth {
        return reauthenticate(&state, &provider, &headers, query.next.as_deref()).await;
    }
    let (next, user) = if query.link {
        match session_user(&state.db, &headers).await {
            Ok(Some(user)) => (SETTINGS.to_owned(), Some(user)),
            Ok(None) => return redirect(&format!("{LOGIN}?error=signed_out"), &[]),
            Err(error) => {
                tracing::error!(%error, "database error during Hack Club sign-in");
                return redirect(&format!("{LOGIN}?error=unavailable"), &[]);
            }
        }
    } else {
        match safe_next(query.next.as_deref(), &state.config.origin) {
            Some(next) => (next, None),
            None => {
                return Problem::bad_request("Use a path on this site, such as /, for next.")
                    .into_response();
            }
        }
    };
    let back = if user.is_some() { SETTINGS } else { LOGIN };
    match begin(&state, &provider, &headers, next, user, false).await {
        Ok((location, binding)) => redirect(&location, &[binding]),
        Err(code) => redirect(&format!("{back}?error={code}"), &[]),
    }
}

/// Starts a fresh login with Hack Club for the member signed in on this browser, so they confirm it's them now.
/// Only this flow asks for a login: a plain sign-in or a link still uses Hack Club's existing session.
async fn reauthenticate(
    state: &AppState,
    provider: &Provider,
    headers: &HeaderMap,
    next: Option<&str>,
) -> Response {
    let user = match session_user(&state.db, headers).await {
        Ok(Some(user)) => user,
        Ok(None) => return redirect(&format!("{LOGIN}?error=signed_out"), &[]),
        Err(error) => {
            tracing::error!(%error, "database error during Hack Club sign-in");
            return redirect(&format!("{LOGIN}?error=unavailable"), &[]);
        }
    };
    let next = safe_next(next, &state.config.origin).unwrap_or_else(|| SETTINGS.to_owned());
    match begin(state, provider, headers, next, Some(user), true).await {
        Ok((location, binding)) => redirect(&location, &[binding]),
        Err(code) => redirect(&format!("{SETTINGS}?error={code}"), &[]),
    }
}

async fn begin(
    state: &AppState,
    provider: &Provider,
    headers: &HeaderMap,
    next: String,
    user: Option<Uuid>,
    reauth: bool,
) -> Outcome<(String, String)> {
    let mut url = provider.endpoints().await?.authorize.clone();
    let mut secret = auth::new_secret(Prefix::SignIn);
    // Include the return host marker in the stored digest. Both cookies stay host-only.
    let next = if state.config.request_origin(headers) != Some(&state.config.origin) {
        secret.insert_str(0, SITE_FLOW);
        if next == "/" {
            "/dashboard".to_owned()
        } else {
            next
        }
    } else {
        next
    };
    let binding = auth::new_secret(Prefix::SignIn);
    let nonce = auth::new_secret(Prefix::SignIn);
    sqlx::query(
        "INSERT INTO sign_in_states (digest, binding_digest, nonce_digest, next, user_id, reauth, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, now() + interval '10 minutes')",
    )
    .bind(auth::digest(&secret))
    .bind(auth::digest(&binding))
    .bind(auth::digest(&nonce))
    .bind(next)
    .bind(user)
    .bind(reauth)
    .execute(&state.db)
    .await
    .map_err(db)?;
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &provider.settings.client_id)
        .append_pair("redirect_uri", &redirect_uri(state))
        .append_pair("scope", SCOPE)
        .append_pair("state", &secret)
        .append_pair("nonce", &nonce);
    if reauth {
        url.query_pairs_mut().append_pair("prompt", "login");
    }
    Ok((url.to_string(), binding_cookie(state, &binding, 600)))
}

/// Where Hack Club sends the member back. Every outcome is a redirect; a failure carries only a short code.
#[utoipa::path(get, path = "/api/v1/auth/hackclub/callback", tag = "account", params(Callback),
    responses((status = 303, description = "Signed in, or back to the sign-in page or Settings with ?error=<code>."),
        (status = 404, description = "Sign in with Hack Club is off.")))]
pub async fn callback(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    Query(query): Query<Callback>,
) -> Response {
    let Some(provider) = state.hackclub.clone() else {
        return Problem::not_found().into_response();
    };
    // Hack Club returns to the registered app host. Finish on the initiating host so the
    // browser supplies its binding and session there, including for linking and reauth.
    if state.config.origin == crate::NEST_APP
        && state.config.request_origin(&headers) == Some(crate::NEST_APP)
        && query
            .state
            .as_deref()
            .is_some_and(|s| s.starts_with(SITE_FLOW))
    {
        let query = uri.query().unwrap_or_default();
        return redirect(
            &format!("{}{BINDING_PATH}/callback?{query}", crate::NEST_SITE),
            &[],
        );
    }
    let (back, outcome) = match take_flow(&state, &headers, query.state.as_deref()).await {
        Ok(flow) => {
            let back = if flow.user.is_some() { SETTINGS } else { LOGIN };
            (
                back,
                complete(&state, &provider, &headers, &query, &flow).await,
            )
        }
        Err(code) => (
            LOGIN,
            Err(if query.error.is_some() {
                "denied"
            } else {
                code
            }),
        ),
    };
    // The binding is spent with the attempt, whatever the outcome.
    let mut cookies = vec![binding_cookie(&state, "", 0)];
    match outcome {
        Ok(landing) => {
            let max_age = accounts::SESSION_DAYS * 86_400;
            cookies.extend(
                landing
                    .session
                    .map(|session| accounts::cookie(&state, &session, max_age)),
            );
            redirect(&landing.to, &cookies)
        }
        Err(code) => {
            tracing::info!(reason = code, "Hack Club sign-in didn't finish");
            redirect(&format!("{back}?error={code}"), &cookies)
        }
    }
}

/// Uses the state once, and only in the browser that started it.
async fn take_flow(state: &AppState, headers: &HeaderMap, secret: Option<&str>) -> Outcome<Flow> {
    let secret = secret.filter(|s| !s.is_empty()).ok_or("state")?;
    let row = sqlx::query(
        "DELETE FROM sign_in_states WHERE digest = $1 AND expires_at > now()
         RETURNING binding_digest, nonce_digest, next, user_id, reauth",
    )
    .bind(auth::digest(secret))
    .fetch_optional(&state.db)
    .await
    .map_err(db)?
    .ok_or("state")?;
    let binding = auth::cookie_value(headers, BINDING).ok_or("state")?;
    if auth::digest(binding) != row.get::<Vec<u8>, _>("binding_digest") {
        return Err("state");
    }
    // Checked again here, so a tampered row can't redirect anywhere off this site.
    let next = row.get::<String, _>("next");
    Ok(Flow {
        next: safe_next(Some(&next), &state.config.origin).unwrap_or_else(|| "/".to_owned()),
        user: row.get("user_id"),
        reauth: row.get("reauth"),
        nonce: row.get("nonce_digest"),
    })
}

async fn complete(
    state: &AppState,
    provider: &Provider,
    headers: &HeaderMap,
    query: &Callback,
    flow: &Flow,
) -> Outcome<Landing> {
    if query.error.is_some() {
        return Err("denied");
    }
    let code = query
        .code
        .as_deref()
        .filter(|c| !c.is_empty())
        .ok_or("provider")?;
    if let Some(user) = flow.user {
        match session_user(&state.db, headers).await.map_err(db)? {
            Some(current) if current == user => {}
            Some(_) => return Err("wrong_account"),
            None => return Err("signed_out"),
        }
    }
    let token = provider.exchange(code, &redirect_uri(state)).await?;
    let claims = provider.verify(&token).await?;
    if claims.nonce.as_deref().map(auth::digest) != Some(flow.nonce.clone()) {
        return Err("identity");
    }
    // Only a plain sign-in names anyone: connecting or confirming leaves the member's names alone.
    let names = match flow.user {
        None => wanted_names(state, provider, &claims).await?,
        Some(_) => Names::default(),
    };
    land(state, provider, flow, &claims, &names).await
}

/// Signs the member in, or connects the account, in one transaction. The subject is locked while it's handled, so two
/// first sign-ins can't each create a member.
async fn land(
    state: &AppState,
    provider: &Provider,
    flow: &Flow,
    claims: &Claims,
    names: &Names,
) -> Outcome<Landing> {
    let mut tx = state.db.begin().await.map_err(db)?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("tandem:hackclub:{}", claims.sub))
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    let status = claims
        .verification_status
        .as_deref()
        .and_then(|s| STATUSES.into_iter().find(|known| *known == s));
    let issuer = provider.settings.issuer.as_str();
    let landing = match flow.user {
        // Only the account this member already has can confirm them, and the session it makes is new.
        Some(user) if flow.reauth => {
            let own: Option<String> =
                sqlx::query_scalar("SELECT subject FROM identities WHERE user_id = $1")
                    .bind(user)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(db)?;
            if own.as_deref() != Some(claims.sub.as_str()) {
                return Err("wrong_account");
            }
            if !record(&mut tx, issuer, claims, status, user)
                .await
                .map_err(db)?
            {
                return Err("linked_elsewhere");
            }
            let session = accounts::start_session(&mut tx, user).await.map_err(db)?;
            Landing {
                to: flow.next.clone(),
                session: Some(session),
            }
        }
        Some(user) => {
            let own: Option<String> =
                sqlx::query_scalar("SELECT subject FROM identities WHERE user_id = $1")
                    .bind(user)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(db)?;
            if own.is_some_and(|subject| subject != claims.sub) {
                return Err("already_linked");
            }
            if !record(&mut tx, issuer, claims, status, user)
                .await
                .map_err(db)?
            {
                return Err("linked_elsewhere");
            }
            Landing {
                to: format!("{SETTINGS}?hackclub=connected"),
                session: None,
            }
        }
        None => {
            let existing: Option<Uuid> = sqlx::query_scalar(
                "SELECT user_id FROM identities WHERE issuer = $1 AND subject = $2",
            )
            .bind(issuer)
            .bind(&claims.sub)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db)?;
            let user = match existing {
                Some(user) => {
                    if let Some(base) = &names.handle {
                        rename(&mut tx, user, base).await.map_err(db)?;
                    }
                    if let Some(shown) = &names.shown {
                        sqlx::query("UPDATE users SET display_name = $2 WHERE id = $1 AND display_name IS DISTINCT FROM $2")
                            .bind(user)
                            .bind(shown)
                            .execute(&mut *tx)
                            .await
                            .map_err(db)?;
                    }
                    if let Some(avatar) = &names.avatar {
                        sqlx::query("UPDATE users SET avatar_url = $2 WHERE id = $1 AND avatar_url IS DISTINCT FROM $2")
                            .bind(user)
                            .bind(avatar)
                            .execute(&mut *tx)
                            .await
                            .map_err(db)?;
                    }
                    user
                }
                None => new_member(&mut tx, names).await?,
            };
            if !record(&mut tx, issuer, claims, status, user)
                .await
                .map_err(db)?
            {
                return Err("linked_elsewhere");
            }
            let session = accounts::start_session(&mut tx, user).await.map_err(db)?;
            Landing {
                to: flow.next.clone(),
                session: Some(session),
            }
        }
    };
    tx.commit().await.map_err(db)?;
    Ok(landing)
}

/// Saves what the provider said about the subject. False when the subject already belongs to another member.
async fn record(
    tx: &mut Transaction<'_, Postgres>,
    issuer: &str,
    claims: &Claims,
    status: Option<&str>,
    user: Uuid,
) -> sqlx::Result<bool> {
    let owner: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO identities (issuer, subject, user_id, verification_status, ysws_eligible, slack_digest)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (issuer, subject) DO UPDATE SET verification_status = excluded.verification_status,
           ysws_eligible = excluded.ysws_eligible, checked_at = now(),
           slack_digest = coalesce(excluded.slack_digest, identities.slack_digest)
         WHERE identities.user_id = excluded.user_id
         RETURNING user_id",
    )
    .bind(issuer)
    .bind(&claims.sub)
    .bind(user)
    .bind(status)
    .bind(claims.ysws_eligible)
    // Only to recognise the member's own rows in Hack Club's public list of approved projects.
    .bind(claims.slack_id.as_deref().map(auth::digest))
    .fetch_optional(&mut **tx)
    .await?;
    Ok(owner.is_some())
}

/// A member for a first sign-in, with a handle after their name when there is one, and otherwise like builder-1a2b3c4d.
async fn new_member(tx: &mut Transaction<'_, Postgres>, names: &Names) -> Outcome<Uuid> {
    let id = Uuid::new_v4();
    let random = std::iter::repeat_with(|| format!("builder-{:08x}", rand::random::<u32>()));
    let base = names.handle.as_deref();
    for handle in base.into_iter().flat_map(choices).chain(random.take(8)) {
        let created: Option<Uuid> = sqlx::query_scalar(
            "INSERT INTO users (id, handle, display_name, avatar_url) VALUES ($1, $2, $3, $4) ON CONFLICT (handle) DO NOTHING RETURNING id",
        )
        .bind(id)
        .bind(handle)
        .bind(&names.shown)
        .bind(&names.avatar)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db)?;
        if created.is_some() {
            return Ok(id);
        }
    }
    Err("unavailable")
}

/// Swaps a placeholder handle for the first free choice. A handle the member chose is never touched.
async fn rename(tx: &mut Transaction<'_, Postgres>, user: Uuid, base: &str) -> sqlx::Result<()> {
    for handle in choices(base) {
        let done = sqlx::query(
            "UPDATE users SET handle = $2 WHERE id = $1 AND handle ~ '^builder-[0-9a-f]{8}$'
             AND NOT EXISTS (SELECT 1 FROM users WHERE handle = $2)",
        )
        .bind(user)
        .bind(handle)
        .execute(&mut **tx)
        .await?;
        if done.rows_affected() > 0 {
            break;
        }
    }
    Ok(())
}

/// The Hack Club account linked to a member, for the member's own settings.
#[derive(Serialize, ToSchema)]
pub struct Link {
    /// Hack Club's own ID for the account. Only an app the member gave `identity:read` is told it, so a program can
    /// match this member to the person it signed in with Hack Club. Never shown on the member's own settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    /// needs_submission, pending, verified or ineligible. Null when the provider didn't say.
    pub verification_status: Option<String>,
    pub ysws_eligible: Option<bool>,
    pub linked_at: DateTime<Utc>,
}

pub async fn linked(db: &PgPool, user: Uuid) -> sqlx::Result<Option<Link>> {
    let row = sqlx::query(
        "SELECT verification_status, ysws_eligible, linked_at FROM identities WHERE user_id = $1",
    )
    .bind(user)
    .fetch_optional(db)
    .await?;
    Ok(row.map(|row| Link {
        subject: None,
        verification_status: row.get("verification_status"),
        ysws_eligible: row.get("ysws_eligible"),
        linked_at: row.get("linked_at"),
    }))
}

/// The linked account with Hack Club's ID of it, for an app the member allowed to confirm who they are.
pub async fn identified(db: &PgPool, user: Uuid) -> sqlx::Result<Option<Link>> {
    let subject: Option<String> =
        sqlx::query_scalar("SELECT subject FROM identities WHERE user_id = $1")
            .bind(user)
            .fetch_optional(db)
            .await?;
    Ok(linked(db, user)
        .await?
        .zip(subject)
        .map(|(link, subject)| Link {
            subject: Some(subject),
            ..link
        }))
}

/// Disconnects Hack Club from the member. The account stays, and signing in then needs an invite code.
/// When Hack Club sign-in is enabled, needs a sign-in from the last 10 minutes.
#[utoipa::path(delete, path = "/api/v1/auth/hackclub", tag = "account",
    responses((status = 204), (status = 403, description = "recent_sign_in_required: sign in again, then disconnect."),
        (status = 404)), security(("session" = [])))]
pub async fn unlink(
    State(state): State<AppState>,
    caller: Caller,
    headers: HeaderMap,
) -> Result<StatusCode> {
    let user = caller.member()?;
    // Otherwise a copied cookie could disconnect first, and then delete without signing in again.
    accounts::recent_sign_in(&state, &headers, user).await?;
    let done = sqlx::query("DELETE FROM identities WHERE user_id = $1")
        .bind(user)
        .execute(&state.db)
        .await?;
    if done.rows_affected() == 0 {
        return Err(Problem::not_found());
    }
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_stays_on_this_site() {
        let origin = "https://tandem.test";
        for ok in [
            "/",
            "/settings",
            "/oauth/authorize?client_id=x&redirect_uri=https%3A%2F%2Fa.test",
        ] {
            assert_eq!(safe_next(Some(ok), origin).as_deref(), Some(ok), "{ok}");
        }
        for bad in [
            "//evil.test",
            "/\\evil.test",
            "\\\\evil.test",
            "https://evil.test/",
            "javascript:alert(1)",
            "evil.test",
            "/ok\r\nLocation: https://evil.test",
            "/\u{e9}",
            "",
        ] {
            assert_eq!(safe_next(Some(bad), origin), None, "{bad:?}");
        }
        assert_eq!(safe_next(None, origin).as_deref(), Some("/"));
    }

    #[test]
    fn handles_come_from_names() {
        for (name, handle) in [
            ("Heidi", "heidi"),
            ("zrl", "zrl"),
            ("Zoë Q. (she/her)", "zoe-q"),
            ("  Orpheus the Dino | shipping ", "orpheus-the-dino"),
            (
                "abcdefghijklmnopqrstuvwxyz-0123456789",
                "abcdefghijklmnopqrstuvwxyz",
            ),
        ] {
            assert_eq!(handle_from(name).as_deref(), Some(handle), "{name}");
        }
        for nothing in [
            "",
            "Al",
            "\u{1f996}\u{1f996}\u{1f996}",
            "(he/him)",
            "\u{645}\u{62d}",
        ] {
            assert_eq!(handle_from(nothing), None, "{nothing:?}");
        }
        // A long name stops after a whole word.
        assert_eq!(
            handle_from("Fazin Ahamed Pallikkara Valappil").as_deref(),
            Some("fazin-ahamed-pallikkara")
        );
        assert!(choices("abcdefghijklmnopqrstuvwxyzz").all(|h| accounts::valid_handle(&h)));
        assert!(placeholder("builder-0a1b2c3d"));
        assert!(!placeholder("builder-one") && !placeholder("heidi"));
    }

    #[test]
    fn shown_names_keep_their_spacing_and_capitals() {
        for (name, shown) in [
            ("Heidi", "Heidi"),
            ("Heidi H. (she/her)", "Heidi H."),
            ("  Zoë   Q.\u{200b} | shipping ", "Zoë Q."),
            (
                "Fazin Ahamed Pallikkara Valappil",
                "Fazin Ahamed Pallikkara Valappil",
            ),
        ] {
            assert_eq!(shown_name(name).as_deref(), Some(shown), "{name}");
        }
        let long = "Wolfeschlegelsteinhausenbergerdorff ".repeat(4);
        let cut = shown_name(&long).unwrap();
        assert!(
            cut.chars().count() <= SHOWN_LENGTH && cut.ends_with("dorff"),
            "{cut}"
        );
        for nothing in ["", " ", "(he/him)", "\u{1f996}", "x"] {
            assert_eq!(shown_name(nothing), None, "{nothing:?}");
        }
    }

    #[test]
    fn only_https_or_this_computer() {
        assert!(Settings::new("https://auth.hackclub.com/", "id".into(), "s".into()).is_ok());
        assert!(Settings::new("http://127.0.0.1:9000", "id".into(), "s".into()).is_ok());
        for bad in [
            "http://auth.hackclub.com",
            "ftp://auth.hackclub.com",
            "https://u:p@auth.hackclub.com",
            "https://auth.hackclub.com/?x=1",
        ] {
            assert!(
                Settings::new(bad, "id".into(), "s".into()).is_err(),
                "{bad}"
            );
        }
        let settings =
            Settings::new("https://auth.hackclub.com", "id".into(), "topsecret".into()).unwrap();
        assert!(!format!("{settings:?}").contains("topsecret"));
    }
}
