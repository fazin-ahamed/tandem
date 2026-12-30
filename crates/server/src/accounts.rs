// SPDX-License-Identifier: AGPL-3.0-only
//! Sign-in, devices, projects, the public profile, export and deletion.

use crate::AppState;
use crate::auth::{self, Caller, Credential, Prefix, SESSION_COOKIE};
use crate::error::{Problem, Result};
use crate::{hackclub, time, webhooks};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{Postgres, Row, Transaction};
use utoipa::ToSchema;
use uuid::Uuid;

pub(crate) const SESSION_DAYS: i64 = 30;

pub fn valid_handle(handle: &str) -> bool {
    let bytes = handle.as_bytes();
    let plain = |b: &u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    (3..=32).contains(&bytes.len())
        && bytes.first().is_some_and(plain)
        && bytes.last().is_some_and(plain)
        && bytes.iter().all(|b| plain(b) || *b == b'-')
}

pub(crate) fn name(value: &str, what: &str) -> Result<String> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > 80 || value.chars().any(char::is_control) {
        return Err(Problem::bad_request(format!(
            "The {what} needs 1 to 80 characters."
        )));
    }
    Ok(value.to_owned())
}

pub async fn exists(db: &sqlx::PgPool, handle: &str) -> sqlx::Result<bool> {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users WHERE handle = $1)")
        .bind(handle)
        .fetch_one(db)
        .await
}

/// Creates the member if new, and a one-time sign-in code valid for 15 minutes.
pub async fn invite(db: &sqlx::PgPool, handle: &str) -> anyhow::Result<String> {
    anyhow::ensure!(
        valid_handle(handle),
        "use 3 to 32 lowercase letters, digits or hyphens"
    );
    let user: Uuid = sqlx::query_scalar(
        "INSERT INTO users (id, handle) VALUES ($1, $2) ON CONFLICT (handle) DO UPDATE SET handle = excluded.handle RETURNING id",
    )
    .bind(Uuid::new_v4())
    .bind(handle)
    .fetch_one(db)
    .await?;
    let code = auth::new_secret(Prefix::Login);
    sqlx::query("INSERT INTO login_codes (digest, user_id, expires_at) VALUES ($1, $2, now() + interval '15 minutes')")
        .bind(auth::digest(&code))
        .bind(user)
        .execute(db)
        .await?;
    Ok(code)
}

/// A new browser session for the member, created in the caller's transaction.
pub(crate) async fn start_session(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
) -> sqlx::Result<String> {
    let session = auth::new_secret(Prefix::Session);
    sqlx::query("INSERT INTO sessions (digest, user_id, expires_at) VALUES ($1, $2, now() + $3 * interval '1 day')")
        .bind(auth::digest(&session))
        .bind(user)
        .bind(SESSION_DAYS)
        .execute(&mut **tx)
        .await?;
    Ok(session)
}

/// Maximum session age for sensitive actions when Hack Club sign-in is linked and enabled.
pub(crate) const RECENT_MINUTES: i64 = 10;

/// Refuses older browser sessions before export, deletion or unlinking. The dashboard asks the member to sign in again.
///
/// It applies only to a member who can sign in again by themselves, with a connected Hack Club account. A member who
/// signs in with invite codes depends on whoever runs the server for a new one, and must never need that to delete
/// their account or download their data.
pub(crate) async fn recent_sign_in(
    state: &AppState,
    headers: &HeaderMap,
    user: Uuid,
) -> Result<()> {
    if state.hackclub.is_none() || hackclub::linked(&state.db, user).await?.is_none() {
        return Ok(());
    }
    let fresh: bool = match auth::session_cookie(headers) {
        Some(session) => sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM sessions WHERE digest = $1 AND created_at > now() - $2 * interval '1 minute')",
        )
        .bind(auth::digest(session))
        .bind(RECENT_MINUTES)
        .fetch_one(&state.db)
        .await?,
        None => false,
    };
    if fresh {
        return Ok(());
    }
    Err(Problem::new(
        StatusCode::FORBIDDEN,
        "recent_sign_in_required",
        "Sign in again to do this. Your last sign-in is more than 10 minutes old.",
    ))
}

pub(crate) fn cookie(state: &AppState, value: &str, max_age: i64) -> String {
    let secure = if state.config.origin.starts_with("https://") {
        "; Secure"
    } else {
        ""
    };
    format!("{SESSION_COOKIE}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure}")
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Login {
    pub code: String,
}

#[utoipa::path(post, path = "/api/v1/auth/login", tag = "account", request_body = Login, responses((status = 204)))]
pub async fn login(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(login): Json<Login>,
) -> Result<Response> {
    auth::require_same_origin(&headers, &state)?;
    let mut tx = state.db.begin().await?;
    // The code works once, and deleting it is how it's used.
    let user: Uuid = sqlx::query_scalar(
        "DELETE FROM login_codes WHERE digest = $1 AND expires_at > now() RETURNING user_id",
    )
    .bind(auth::digest(login.code.trim()))
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| {
        Problem::new(
            StatusCode::UNAUTHORIZED,
            "bad_code",
            "That code is wrong, used or expired.",
        )
    })?;
    let session = start_session(&mut tx, user).await?;
    tx.commit().await?;
    Ok((
        StatusCode::NO_CONTENT,
        [(
            header::SET_COOKIE,
            cookie(&state, &session, SESSION_DAYS * 86_400),
        )],
    )
        .into_response())
}

#[derive(Serialize, ToSchema)]
pub struct Methods {
    /// Always on: a one-time code from whoever runs this Tandem.
    pub invite_code: bool,
    /// Sign in with Hack Club. On only when the server has its client ID and secret.
    pub hackclub: bool,
    /// The official figures here are estimated by a model, not counted by the rules.
    pub model_estimated: bool,
    /// That model learned from made-up data only.
    pub model_synthetic: bool,
}

#[utoipa::path(get, path = "/api/v1/auth/methods", tag = "account", responses((status = 200, body = Methods)))]
pub async fn methods(State(state): State<AppState>) -> Json<Methods> {
    let model = (state.config.policy.id == tandem_engine::Policy::model().id)
        .then(|| state.models.current())
        .flatten()
        .filter(|bundle| state.config.may_publish(bundle));
    Json(Methods {
        invite_code: true,
        hackclub: state.hackclub.is_some(),
        model_estimated: model.is_some(),
        model_synthetic: model.is_some_and(|bundle| bundle.synthetic()),
    })
}

#[utoipa::path(post, path = "/api/v1/auth/logout", tag = "account", responses((status = 204)), security(("session" = [])))]
pub async fn logout(
    State(state): State<AppState>,
    caller: Caller,
    headers: HeaderMap,
) -> Result<Response> {
    caller.member()?;
    if let Some(session) = auth::session_cookie(&headers) {
        sqlx::query("DELETE FROM sessions WHERE digest = $1")
            .bind(auth::digest(session))
            .execute(&state.db)
            .await?;
    }
    Ok((
        StatusCode::NO_CONTENT,
        [(header::SET_COOKIE, cookie(&state, "", 0))],
    )
        .into_response())
}

#[derive(Serialize, ToSchema)]
pub struct Me {
    pub id: Uuid,
    pub handle: String,
    /// The name to show: the member's Slack or Hack Club name, or the handle when there is none.
    pub display_name: String,
    /// The member's Slack picture, an https address on Slack's own picture host. Null when there is none.
    pub avatar_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub public: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub share_total: Option<bool>,
    /// Whether the member is on the leaderboard, shown to the signed-in member only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub leaderboard: Option<bool>,
    /// Whether this sign-in may read `/api/v1/ops/`, which is a server setting and not something a member
    /// chooses. Only a browser session is told: an app's token never runs the machine.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operator: Option<bool>,
    /// What programs and reviewers are waiting for, shown to the signed-in member only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<crate::review::Badge>,
    /// The linked Hack Club account. The signed-in member sees it, and so does an app they gave `identity:read`, which
    /// also learns Hack Club's ID of the account so it can match this member to the person it signed in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hackclub: Option<hackclub::Link>,
}

#[utoipa::path(get, path = "/api/v1/me", tag = "account", responses((status = 200, body = Me)),
    security(("session" = []), ("oauth" = ["profile:read"])))]
pub async fn me(State(state): State<AppState>, caller: Caller) -> Result<Json<Me>> {
    let user = caller.reader("profile:read")?;
    let row =
        sqlx::query("SELECT handle, COALESCE(display_name, handle) AS display_name, avatar_url, public, share_total, leaderboard FROM users WHERE id = $1")
            .bind(user)
            .fetch_one(&state.db)
            .await?;
    let member = matches!(caller.credential, Credential::Session);
    let handle: String = row.get("handle");
    let operator = member.then(|| crate::ops::listed(&state, &handle));
    let review = match member {
        true => Some(crate::review::badge(&state.db, user).await?),
        false => None,
    };
    let hackclub = match &caller.credential {
        Credential::Session => hackclub::linked(&state.db, user).await?,
        // Only an app the member gave `identity:read` is told which Hack Club account this is.
        Credential::App(app) if app.scopes.iter().any(|s| s == "identity:read") => {
            hackclub::identified(&state.db, user).await?
        }
        _ => None,
    };
    time::log_access(&state, &caller, "profile.read", None).await?;
    Ok(Json(Me {
        id: user,
        handle,
        display_name: row.get("display_name"),
        avatar_url: row.get("avatar_url"),
        public: member.then(|| row.get("public")),
        share_total: member.then(|| row.get("share_total")),
        leaderboard: member.then(|| row.get("leaderboard")),
        operator,
        review,
        hackclub,
    }))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct HandleChange {
    pub handle: String,
}

/// Changes the member's handle. The old one stops working at once and is kept nowhere.
#[utoipa::path(put, path = "/api/v1/me/handle", tag = "account", request_body = HandleChange,
    responses((status = 204), (status = 409, description = "The handle is taken.")), security(("session" = [])))]
pub async fn change_handle(
    State(state): State<AppState>,
    caller: Caller,
    Json(change): Json<HandleChange>,
) -> Result<StatusCode> {
    let user = caller.member()?;
    if !valid_handle(&change.handle) {
        return Err(Problem::bad_request(
            "Use 3 to 32 lowercase letters, digits or hyphens, starting and ending with a letter or digit.",
        ));
    }
    match sqlx::query("UPDATE users SET handle = $2 WHERE id = $1")
        .bind(user)
        .bind(&change.handle)
        .execute(&state.db)
        .await
    {
        Ok(_) => Ok(StatusCode::NO_CONTENT),
        Err(sqlx::Error::Database(error)) if error.is_unique_violation() => Err(Problem::conflict(
            "handle_taken",
            "That handle is taken. Choose another.",
        )),
        Err(error) => Err(error.into()),
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ProfileSettings {
    pub public: bool,
    pub share_total: bool,
}

#[utoipa::path(patch, path = "/api/v1/me", tag = "account", request_body = ProfileSettings, responses((status = 204)), security(("session" = [])))]
pub async fn update_me(
    State(state): State<AppState>,
    caller: Caller,
    Json(settings): Json<ProfileSettings>,
) -> Result<StatusCode> {
    sqlx::query("UPDATE users SET public = $2, share_total = $3 WHERE id = $1")
        .bind(caller.member()?)
        .bind(settings.public)
        .bind(settings.share_total)
        .execute(&state.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize, ToSchema)]
pub struct Device {
    pub id: Uuid,
    pub label: String,
    pub platform: String,
    pub created_at: DateTime<Utc>,
    pub last_seen_at: Option<DateTime<Utc>>,
}

#[utoipa::path(get, path = "/api/v1/devices", tag = "devices", responses((status = 200, body = Vec<Device>)), security(("session" = [])))]
pub async fn devices(State(state): State<AppState>, caller: Caller) -> Result<Json<Vec<Device>>> {
    let rows = sqlx::query(
        "SELECT id, label, platform, created_at, last_seen_at FROM devices WHERE user_id = $1 AND revoked_at IS NULL ORDER BY created_at",
    )
    .bind(caller.member()?)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(
        rows.iter()
            .map(|r| Device {
                id: r.get("id"),
                label: r.get("label"),
                platform: r.get("platform"),
                created_at: r.get("created_at"),
                last_seen_at: r.get("last_seen_at"),
            })
            .collect(),
    ))
}

#[utoipa::path(delete, path = "/api/v1/devices/{id}", tag = "devices", params(("id" = Uuid, Path)), responses((status = 204)), security(("session" = [])))]
pub async fn revoke_device(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
) -> Result<StatusCode> {
    let done = sqlx::query("UPDATE devices SET revoked_at = now() WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL")
        .bind(id)
        .bind(caller.member()?)
        .execute(&state.db)
        .await?;
    if done.rows_affected() == 0 {
        return Err(Problem::not_found());
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PairingRequest {
    pub label: String,
}

#[derive(Serialize, ToSchema)]
pub struct PairingCode {
    /// The future device id for this browser approval. It grants no access.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attempt_id: Option<Uuid>,
    pub code: String,
    pub expires_in_seconds: i64,
}

#[utoipa::path(post, path = "/api/v1/devices/pairing-codes", tag = "devices", request_body = PairingRequest,
    responses((status = 201, body = PairingCode)), security(("session" = [])))]
pub async fn pairing_code(
    State(state): State<AppState>,
    caller: Caller,
    Json(request): Json<PairingRequest>,
) -> Result<(StatusCode, Json<PairingCode>)> {
    let user = caller.member()?;
    let label = name(&request.label, "device name")?;
    let code = auth::new_secret(Prefix::Pairing);
    sqlx::query("INSERT INTO pairing_codes (digest, user_id, label, expires_at) VALUES ($1, $2, $3, now() + interval '10 minutes')")
        .bind(auth::digest(&code))
        .bind(user)
        .bind(label)
        .execute(&state.db)
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(PairingCode {
            code,
            attempt_id: None,
            expires_in_seconds: 600,
        }),
    ))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BrowserPairing {
    pub label: String,
    /// base64url of the SHA-256 of the computer's PKCE verifier: 43 characters.
    pub challenge: String,
}

fn bad_code() -> Problem {
    Problem::new(
        StatusCode::UNAUTHORIZED,
        "bad_code",
        "That pairing code is wrong, used or expired.",
    )
}

/// A code for a computer that signed in through the browser. It needs the verifier whose challenge is given here,
/// and expires in two minutes: the computer exchanges it as soon as the browser hands it over.
#[utoipa::path(post, path = "/api/v1/devices/browser-codes", tag = "devices", request_body = BrowserPairing,
    responses((status = 201, body = PairingCode)), security(("session" = [])))]
pub async fn browser_code(
    State(state): State<AppState>,
    caller: Caller,
    Json(request): Json<BrowserPairing>,
) -> Result<(StatusCode, Json<PairingCode>)> {
    let user = caller.member()?;
    let label = name(&request.label, "device name")?;
    let challenge = &request.challenge;
    if challenge.len() != 43
        || !challenge
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(Problem::bad_request(
            "The sign-in request from the computer isn't valid.",
        ));
    }
    let code = auth::new_secret(Prefix::Pairing);
    let attempt_id = Uuid::new_v4();
    sqlx::query("INSERT INTO pairing_codes (digest, user_id, label, challenge, reserved_device_id, expires_at) VALUES ($1, $2, $3, $4, $5, now() + interval '2 minutes')")
        .bind(auth::digest(&code))
        .bind(user)
        .bind(label)
        .bind(challenge)
        .bind(attempt_id)
        .execute(&state.db)
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(PairingCode {
            code,
            attempt_id: Some(attempt_id),
            expires_in_seconds: 120,
        }),
    ))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Register {
    pub code: String,
    /// Such as "linux-x86_64".
    #[serde(default)]
    pub platform: String,
    /// The PKCE verifier. Required for a code from the browser, and refused for one typed in by hand.
    #[serde(default)]
    pub code_verifier: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct Registered {
    /// Put this in every event this device sends.
    pub device_id: Uuid,
    /// Shown once. It can only send events and create projects.
    pub token: String,
}

#[utoipa::path(post, path = "/api/v1/devices/register", tag = "devices", request_body = Register, responses((status = 201, body = Registered)))]
pub async fn register(
    State(state): State<AppState>,
    Json(register): Json<Register>,
) -> Result<(StatusCode, Json<Registered>)> {
    if register.platform.len() > 40 {
        return Err(Problem::bad_request("The platform name is too long."));
    }
    let mut tx = state.db.begin().await?;
    // Used up as soon as it's read. Returning early below rolls that back, and a wrong answer commits it.
    let row = sqlx::query("DELETE FROM pairing_codes WHERE digest = $1 AND expires_at > now() RETURNING user_id, label, challenge, reserved_device_id")
        .bind(auth::digest(register.code.trim()))
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(bad_code)?;
    match (
        row.get::<Option<String>, _>("challenge"),
        register.code_verifier,
    ) {
        (None, None) => {}
        // A hand-typed code has no verifier. Sending one is a mistake, so the code is kept for the right request.
        (None, Some(_)) => {
            return Err(Problem::bad_request(
                "This code was made for typing in, so it takes no code_verifier.",
            ));
        }
        // Any answer that isn't the verifier of this challenge burns the code, so guessing gets one try.
        (Some(challenge), verifier) => {
            if verifier
                .is_none_or(|v| URL_SAFE_NO_PAD.encode(Sha256::digest(v.as_bytes())) != challenge)
            {
                tx.commit().await?;
                return Err(bad_code());
            }
        }
    }
    let device_id = row
        .get::<Option<Uuid>, _>("reserved_device_id")
        .unwrap_or_else(Uuid::new_v4);
    let token = auth::new_secret(Prefix::Device);
    sqlx::query("INSERT INTO devices (id, user_id, label, platform, token_digest) VALUES ($1, $2, $3, $4, $5)")
        .bind(device_id)
        .bind(row.get::<Uuid, _>("user_id"))
        .bind(row.get::<String, _>("label"))
        .bind(register.platform)
        .bind(auth::digest(&token))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(Registered { device_id, token })))
}

#[derive(Serialize, ToSchema)]
pub struct Project {
    pub id: Uuid,
    pub name: String,
    pub repo_url: String,
    pub public: bool,
    pub archived: bool,
}

fn project_row(row: &sqlx::postgres::PgRow) -> Project {
    Project {
        id: row.get("id"),
        name: row.get("name"),
        repo_url: row.get("repo_url"),
        public: row.get("public"),
        archived: row.get::<Option<DateTime<Utc>>, _>("archived_at").is_some(),
    }
}

#[utoipa::path(get, path = "/api/v1/projects", tag = "projects", responses((status = 200, body = Vec<Project>)),
    security(("session" = []), ("oauth" = ["projects:read"])))]
pub async fn projects(State(state): State<AppState>, caller: Caller) -> Result<Json<Vec<Project>>> {
    let user = match caller.credential {
        // The recorder needs the list to map folders to projects.
        Credential::Device { .. } => caller.user,
        _ => caller.reader("projects:read")?,
    };
    let rows = sqlx::query("SELECT id, name, repo_url, public, archived_at FROM projects WHERE user_id = $1 ORDER BY lower(name), id")
        .bind(user)
        .fetch_all(&state.db)
        .await?;
    time::log_access(&state, &caller, "projects.read", None).await?;
    Ok(Json(
        rows.iter()
            .map(project_row)
            .filter(|p| caller.sees(p.id))
            .collect(),
    ))
}

#[utoipa::path(get, path = "/api/v1/projects/{id}", tag = "projects", params(("id" = Uuid, Path)),
    responses((status = 200, body = Project)), security(("session" = []), ("oauth" = ["projects:read"])))]
pub async fn project(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
) -> Result<Json<Project>> {
    let user = caller.reader("projects:read")?;
    time::owned_project(&state, &caller, user, id).await?;
    let row =
        sqlx::query("SELECT id, name, repo_url, public, archived_at FROM projects WHERE id = $1")
            .bind(id)
            .fetch_one(&state.db)
            .await?;
    time::log_access(&state, &caller, "project.read", Some(id)).await?;
    Ok(Json(project_row(&row)))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewProject {
    pub name: String,
    #[serde(default)]
    pub repo_url: String,
}

/// At most this many projects per account.
pub(crate) const MAX_PROJECTS: i64 = 500;

fn repo(url: &str) -> Result<String> {
    if url.is_empty() {
        return Ok(String::new());
    }
    let parsed = url::Url::parse(url)
        .map_err(|_| Problem::bad_request("The repository link isn't a URL."))?;
    if parsed.scheme() != "https"
        || url.len() > 200
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err(Problem::bad_request(
            "Use an https repository link without a password, at most 200 characters.",
        ));
    }
    Ok(url.to_owned())
}

#[utoipa::path(post, path = "/api/v1/projects", tag = "projects", request_body = NewProject,
    responses((status = 201, body = Project)), security(("session" = []), ("device" = [])))]
pub async fn create_project(
    State(state): State<AppState>,
    caller: Caller,
    Json(new): Json<NewProject>,
) -> Result<(StatusCode, Json<Project>)> {
    if matches!(caller.credential, Credential::App(_)) {
        return Err(Problem::forbidden("Apps can only read."));
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM projects WHERE user_id = $1")
        .bind(caller.user)
        .fetch_one(&state.db)
        .await?;
    if count >= MAX_PROJECTS {
        return Err(Problem::conflict(
            "project_limit",
            "An account holds at most 500 projects.",
        ));
    }
    let row = sqlx::query(
        "INSERT INTO projects (id, user_id, name, repo_url) VALUES ($1, $2, $3, $4) RETURNING id, name, repo_url, public, archived_at",
    )
    .bind(Uuid::new_v4())
    .bind(caller.user)
    .bind(name(&new.name, "project name")?)
    .bind(repo(&new.repo_url)?)
    .fetch_one(&state.db)
    .await?;
    Ok((StatusCode::CREATED, Json(project_row(&row))))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectPatch {
    pub name: Option<String>,
    pub repo_url: Option<String>,
    pub public: Option<bool>,
    pub archived: Option<bool>,
}

#[utoipa::path(patch, path = "/api/v1/projects/{id}", tag = "projects", params(("id" = Uuid, Path)), request_body = ProjectPatch,
    responses((status = 200, body = Project)), security(("session" = [])))]
pub async fn update_project(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
    Json(patch): Json<ProjectPatch>,
) -> Result<Json<Project>> {
    let user = caller.member()?;
    let new_name = patch
        .name
        .as_deref()
        .map(|n| name(n, "project name"))
        .transpose()?;
    let new_repo = patch.repo_url.as_deref().map(repo).transpose()?;
    let mapping_changes = new_name.is_some() || new_repo.is_some();
    let mut tx = state.db.begin().await?;
    let row = sqlx::query(
        "UPDATE projects SET name = coalesce($3, name), repo_url = coalesce($4, repo_url), public = coalesce($5, public),
           repo_managed = repo_managed OR $4 IS NOT NULL,
           archived_at = CASE WHEN $6 IS NULL THEN archived_at WHEN $6 THEN coalesce(archived_at, now()) ELSE NULL END
         WHERE id = $1 AND user_id = $2 RETURNING id, name, repo_url, public, archived_at",
    )
    .bind(id)
    .bind(user)
    .bind(new_name)
    .bind(new_repo)
    .bind(patch.public)
    .bind(patch.archived)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(Problem::not_found)?;
    if mapping_changes {
        webhooks::mapping_updated(&mut tx, user, id).await?;
    }
    tx.commit().await?;
    Ok(Json(project_row(&row)))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RepoLink {
    pub repo_url: String,
}

/// Lets the recorder link a repository it found. It never replaces a link, never overrides one the owner set or
/// cleared, and never adds one to a public project. Apps can't call it.
#[utoipa::path(put, path = "/api/v1/projects/{id}/repo", tag = "projects", params(("id" = Uuid, Path)), request_body = RepoLink,
    responses((status = 200, body = Project),
        (status = 409, description = "repo_differs: another link is set. repo_by_owner: the owner set or cleared it by hand. repo_public: the project is public.")),
    security(("session" = []), ("device" = [])))]
pub async fn link_repo(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
    Json(link): Json<RepoLink>,
) -> Result<Json<Project>> {
    if matches!(caller.credential, Credential::App(_)) {
        return Err(Problem::forbidden("Apps can only read."));
    }
    let value = repo(&link.repo_url)?;
    if value.is_empty() {
        return Err(Problem::bad_request("The repository link is empty."));
    }
    let mut tx = state.db.begin().await?;
    let row = sqlx::query(
        "SELECT id, name, repo_url, public, archived_at, repo_managed FROM projects WHERE id = $1 AND user_id = $2 FOR UPDATE",
    )
    .bind(id)
    .bind(caller.user)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(Problem::not_found)?;
    if row.get::<String, _>("repo_url") == value {
        return Ok(Json(project_row(&row)));
    }
    if row.get("repo_managed") {
        return Err(Problem::conflict(
            "repo_by_owner",
            "The owner set or cleared this repository link by hand.",
        ));
    }
    if !row.get::<String, _>("repo_url").is_empty() {
        return Err(Problem::conflict(
            "repo_differs",
            "The project already has another repository link.",
        ));
    }
    if row.get("public") {
        return Err(Problem::conflict(
            "repo_public",
            "A public project's repository link is set by its owner.",
        ));
    }
    let row = sqlx::query(
        "UPDATE projects SET repo_url = $2 WHERE id = $1 RETURNING id, name, repo_url, public, archived_at",
    )
    .bind(id)
    .bind(&value)
    .fetch_one(&mut *tx)
    .await?;
    webhooks::mapping_updated(&mut tx, caller.user, id).await?;
    tx.commit().await?;
    Ok(Json(project_row(&row)))
}

#[derive(Serialize, ToSchema)]
pub struct PublicProfile {
    pub handle: String,
    /// The name to show: the member's Slack or Hack Club name, or the handle when there is none.
    pub display_name: String,
    /// The member's Slack picture, left out when there is none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar_url: Option<String>,
    /// Whole hours over the last 365 days, only when the member shares it. Never dates or live activity.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_hours: Option<i64>,
    pub projects: Vec<String>,
}

#[utoipa::path(get, path = "/api/v1/public/{handle}", tag = "public", params(("handle" = String, Path)), responses((status = 200, body = PublicProfile)))]
pub async fn public_profile(
    State(state): State<AppState>,
    Path(handle): Path<String>,
) -> Result<Json<PublicProfile>> {
    if !valid_handle(&handle) {
        return Err(Problem::not_found());
    }
    let row = sqlx::query("SELECT id, COALESCE(display_name, handle) AS display_name, avatar_url, share_total FROM users WHERE handle = $1 AND public")
        .bind(&handle)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(Problem::not_found)?;
    let user: Uuid = row.get("id");
    let total_hours = if row.get::<bool, _>("share_total") {
        // A coarse figure, floored to the hour and ending at the last completed UTC day.
        let today = chrono::Utc::now().timestamp_millis().div_euclid(86_400_000) * 86_400_000;
        let (mut tx, ledger) = time::snapshot(&state, user).await?;
        let window = tandem_engine::Span::new(today - 365 * 86_400_000, today);
        let ms: i64 = time::credit(&mut tx, user, &ledger, None, window)
            .await?
            .values()
            .sum();
        tx.commit().await?;
        Some(ms / 3_600_000)
    } else {
        None
    };
    let projects: Vec<String> =
        sqlx::query_scalar("SELECT name FROM projects WHERE user_id = $1 AND public AND archived_at IS NULL ORDER BY lower(name)")
            .bind(user)
            .fetch_all(&state.db)
            .await?;
    Ok(Json(PublicProfile {
        handle,
        display_name: row.get("display_name"),
        avatar_url: row.get("avatar_url"),
        total_hours,
        projects,
    }))
}

/// Everything Tandem holds about the member, as JSON. With Hack Club linked and enabled, needs a sign-in from the last 10 minutes.
#[utoipa::path(get, path = "/api/v1/export", tag = "account", responses((status = 200, body = Object),
    (status = 403, description = "recent_sign_in_required: sign in again, then download.")), security(("session" = [])))]
pub async fn export(
    State(state): State<AppState>,
    caller: Caller,
    headers: HeaderMap,
) -> Result<Response> {
    let user = caller.member()?;
    recent_sign_in(&state, &headers, user).await?;
    // Read raw events, their immutable receipts and any expiry exclusions
    // from one snapshot, even if retention completes during this export.
    let mut tx = state.db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let mut one = async |sql: &'static str| -> sqlx::Result<Value> {
        let value: Option<Value> = sqlx::query_scalar(sql)
            .bind(user)
            .fetch_one(&mut *tx)
            .await?;
        Ok(value.unwrap_or_else(|| json!([])))
    };
    let body = json!({
        "exported_at": chrono::Utc::now(),
        "policy": state.config.policy,
        "account": one("SELECT jsonb_agg(to_jsonb(u)) FROM (SELECT id, handle, display_name, public, share_total, leaderboard, created_at FROM users WHERE id = $1) u").await?,
        "projects": one("SELECT jsonb_agg(to_jsonb(p)) FROM (SELECT id, name, repo_url, repo_managed, public, archived_at, created_at FROM projects WHERE user_id = $1) p").await?,
        "devices": one("SELECT jsonb_agg(to_jsonb(d)) FROM (SELECT id, label, platform, created_at, last_seen_at, revoked_at FROM devices WHERE user_id = $1) d").await?,
        "events": one("SELECT jsonb_agg(envelope ORDER BY occurred_at_ms) FROM events WHERE user_id = $1").await?,
        "retired_conflicts": one("SELECT coalesce(jsonb_agg(jsonb_build_object('device_id', device_id,'event_id', event_id)), '[]') FROM events WHERE user_id=$1 AND retired_conflict").await?,
        "event_receipts": one("SELECT jsonb_agg(to_jsonb(e)) FROM (SELECT device_id, event_id, encode(digest, 'hex') AS event_digest, received_at, coalesce(ingest_channel, 'legacy_unverified') AS transport, observer_root, CASE WHEN ingest_channel IS NULL THEN NULL ELSE ingest_channel = 'wakatime_compat' END AS derived FROM events WHERE user_id = $1 ORDER BY received_at, device_id, event_id, digest) e").await?,
        "measurements": one("SELECT jsonb_agg(to_jsonb(m)) FROM (SELECT id, response, created_at, expires_at FROM measurements WHERE user_id = $1) m").await?,
        "grants": one("SELECT jsonb_agg(to_jsonb(g)) FROM (SELECT g.id, a.name AS app, g.scopes, g.project_ids, g.created_at, g.revoked_at FROM grants g JOIN oauth_apps a ON a.id = g.app_id WHERE g.user_id = $1) g").await?,
        "access_log": one("SELECT jsonb_agg(to_jsonb(l)) FROM (SELECT grant_id, action, project_id, at FROM access_log WHERE user_id = $1) l").await?,
        "program_roles": one("SELECT jsonb_agg(to_jsonb(r)) FROM (SELECT p.name AS program, m.role, m.added_at FROM program_members m JOIN programs p ON p.id = m.program_id WHERE m.user_id = $1) r").await?,
        // An answer nobody has told the maker about yet is left out, as it is on their own page. So is what the checks
        // found, until there is an answer.
        "sent_projects": one("SELECT jsonb_agg(to_jsonb(s)) FROM (SELECT s.id, p.name AS program, s.project_id, s.project_name, s.code_url, s.demo_url, s.about, s.features, s.whats_new, s.fix_note, s.from_ms, s.to_ms, s.total_ms, s.days, s.policy_id, s.policy_digest, s.sent_at, s.shipped, submission_shown(s.state, s.decided_at) AS state, CASE WHEN submission_shown(s.state, s.decided_at) = 'approved' THEN s.counted_ms END AS counted_ms,
            CASE WHEN submission_shown(s.state, s.decided_at) IN ('fixes', 'approved', 'declined') THEN
              (SELECT jsonb_agg(jsonb_build_object('kind', c.kind, 'state', c.state, 'checked_at', c.checked_at, 'findings', c.findings, 'facts', c.facts)) FROM submission_checks c WHERE c.submission_id = s.id) END AS checks,
            (SELECT jsonb_agg(jsonb_build_object('handle', u.handle, 'first_at', v.first_at, 'last_at', v.last_at)) FROM submission_views v JOIN users u ON u.id = v.reviewer_id WHERE v.submission_id = s.id) AS opened_by,
            (SELECT jsonb_agg(jsonb_build_object('action', a.action, 'message', a.message, 'detail', a.detail, 'answered_at', a.answered_at) ORDER BY a.id) FROM submission_answers a WHERE a.submission_id = s.id AND a.undone_at IS NULL AND (a.action IN ('hold','release') OR (a.action IN ('fixes', 'approve', 'agree') AND a.answered_at <= now() - interval '5 minutes'))) AS answers
            FROM submissions s JOIN programs p ON p.id = s.program_id WHERE s.user_id = $1) s").await?,
        "answers_given": one("SELECT jsonb_agg(to_jsonb(a)) FROM (SELECT submission_id, action, message, detail - 'reply' AS detail, answered_at, undone_at FROM submission_answers WHERE reviewer_id = $1) a").await?,
        // The choice and which examples were answered. The answers themselves carry no account.
        "shared_learning": one("SELECT jsonb_agg(joined_at) FROM learning_members WHERE user_id = $1").await?,
        "time_reviews": one("SELECT jsonb_agg(to_jsonb(r)) FROM (SELECT start_ms, release_digest, predicted_ms, adjustable_ms, minutes FROM time_reviews WHERE user_id=$1) r").await?,
        "research_preferences": one("SELECT jsonb_agg(to_jsonb(r)) FROM (SELECT consent_version, participating, dismissed, answered FROM research_preferences WHERE user_id = $1) r").await?,
        "identities": one("SELECT jsonb_agg(to_jsonb(i)) FROM (SELECT issuer, subject, verification_status, ysws_eligible, linked_at, checked_at, encode(slack_digest, 'hex') AS slack_digest FROM identities WHERE user_id = $1) i").await?,
        // The owner-only shadow ledger is Tandem holding data about this person too, so a subject access request
        // has to hand it over. Nothing else in the API serves it (7.1, M47).
        "shadow_revisions": one("SELECT jsonb_agg(to_jsonb(r) ORDER BY r.policy_id, r.revision) FROM (SELECT policy_id, revision, engine_digest, feature_digest, model_digest, calibration_digest, policy_digest, release_digest, input_digest, cutoff_ms, frozen_before_ms, total_ms, human_ms, delegated_ms, owned_ms, status, fallback_used, fallback_reason, created_at FROM shadow_ledger_releases WHERE user_id = $1) r").await?,
        "shadow_spans": one("SELECT jsonb_agg(to_jsonb(s) ORDER BY s.policy_id, s.revision, s.start_ms) FROM (SELECT policy_id, revision, project_id, start_ms, end_ms, weight_ppm, human_ppm, delegated_ppm, reason, release_digest FROM weighted_credit_spans WHERE user_id = $1) s").await?,
        "shadow_daily_totals": one("SELECT jsonb_agg(to_jsonb(d) ORDER BY d.policy_id, d.revision, d.day) FROM (SELECT policy_id, revision, day, project_id, total_ms, human_ms, delegated_ms, owned_ms FROM daily_weighted_totals WHERE user_id = $1) d").await?,
        "shadow_objective_graphs": one("SELECT jsonb_agg(to_jsonb(g) ORDER BY g.policy_id, g.revision) FROM (SELECT policy_id, revision, graph_revision, horizon_ms, cutoff_ms, encode(digest, 'hex') AS digest, node_count, edge_count, objective_count, confidence_pm, created_at FROM objective_graphs WHERE user_id = $1) g").await?,
        "shadow_objective_edges": one("SELECT jsonb_agg(to_jsonb(e) ORDER BY e.policy_id, e.revision, e.from_node, e.to_node) FROM (SELECT policy_id, revision, from_node, to_node, basis, hard, score_pm, proximity_pm, groups, confidence_pm FROM objective_edges WHERE user_id = $1) e").await?,
    });
    tx.commit().await?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/json"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"tandem-export.json\"",
            ),
        ],
        body.to_string(),
    )
        .into_response())
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteAccount {
    /// Your handle, typed to confirm.
    pub confirm: String,
}

/// Deletes the member and everything linked to them. Returns whether they existed.
pub(crate) async fn erase(tx: &mut Transaction<'_, Postgres>, user: Uuid) -> sqlx::Result<bool> {
    // Apps hear their access ended before the grants themselves are deleted.
    let grants: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM grants WHERE user_id = $1")
        .bind(user)
        .fetch_all(&mut **tx)
        .await?;
    webhooks::revoke_grants(tx, &grants).await?;
    // Measurements hold their ledger revision, so they go first.
    sqlx::query("DELETE FROM measurements WHERE user_id = $1")
        .bind(user)
        .execute(&mut **tx)
        .await?;
    let done = sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(user)
        .execute(&mut **tx)
        .await?;
    Ok(done.rows_affected() > 0)
}

/// Removes the member and everything linked to them at once. Sessions, device keys, grants and measurements go too.
/// Requires the handle. With Hack Club linked and enabled, also needs a sign-in from the last 10 minutes.
#[utoipa::path(delete, path = "/api/v1/account", tag = "account", request_body = DeleteAccount,
    responses((status = 204), (status = 403, description = "recent_sign_in_required: sign in again, then delete.")),
    security(("session" = [])))]
pub async fn delete_account(
    State(state): State<AppState>,
    caller: Caller,
    headers: HeaderMap,
    Json(request): Json<DeleteAccount>,
) -> Result<Response> {
    let user = caller.member()?;
    recent_sign_in(&state, &headers, user).await?;
    let handle: String = sqlx::query_scalar("SELECT handle FROM users WHERE id = $1")
        .bind(user)
        .fetch_one(&state.db)
        .await?;
    if request.confirm != handle {
        return Err(Problem::bad_request("Type your handle exactly to confirm."));
    }
    // Recorded before the database confirms, so a crash in between still ends with the account deleted.
    if let Some(journal) = &state.journal {
        journal.record(user).map_err(|error| {
            tracing::error!(%error, "could not write the deletion journal");
            Problem::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "unavailable",
                "Try again shortly.",
            )
        })?;
    }
    let mut tx = state.db.begin().await?;
    erase(&mut tx, user).await?;
    tx.commit().await?;
    Ok((
        StatusCode::NO_CONTENT,
        [(header::SET_COOKIE, cookie(&state, "", 0))],
    )
        .into_response())
}
