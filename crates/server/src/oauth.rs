// SPDX-License-Identifier: AGPL-3.0-only
//! OAuth 2.0 authorization code with PKCE (RFC 9700): exact redirect matching, S256 only, short access tokens,
//! rotating refresh tokens with reuse detection, and grants the member can revoke at once.

use crate::AppState;
use crate::auth::{self, Caller, Prefix, SCOPES};
use crate::error::{Problem, Result};
use crate::webhooks;
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Form, Json};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::Row;
use url::Url;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

const ACCESS_SECONDS: i64 = 30 * 60;
const REFRESH_DAYS: i64 = 30;

/// A redirect must be an exact https URL, or http on this computer for native apps, with no fragment.
fn valid_redirect(uri: &str) -> bool {
    Url::parse(uri).is_ok_and(|u| {
        u.fragment().is_none()
            && u.username().is_empty()
            && (u.scheme() == "https"
                || (u.scheme() == "http" && matches!(u.host_str(), Some("127.0.0.1" | "[::1]"))))
    }) && uri.len() <= 500
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewApp {
    pub name: String,
    pub redirect_uris: Vec<String>,
    /// Server apps get a client secret. Native and browser apps rely on PKCE alone.
    #[serde(default)]
    pub confidential: bool,
}

#[derive(Serialize, ToSchema)]
pub struct App {
    pub client_id: Uuid,
    pub name: String,
    pub redirect_uris: Vec<String>,
    pub confidential: bool,
    /// Shown once, when the app is created.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
}

#[utoipa::path(post, path = "/api/v1/apps", tag = "developers", request_body = NewApp, responses((status = 201, body = App)), security(("session" = [])))]
pub async fn create_app(
    State(state): State<AppState>,
    caller: Caller,
    Json(new): Json<NewApp>,
) -> Result<(StatusCode, Json<App>)> {
    let owner = caller.member()?;
    let name = new.name.trim().to_owned();
    if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
        return Err(Problem::bad_request(
            "The app name needs 1 to 80 characters.",
        ));
    }
    if new.redirect_uris.is_empty()
        || new.redirect_uris.len() > 10
        || !new.redirect_uris.iter().all(|u| valid_redirect(u))
    {
        return Err(Problem::bad_request(
            "Give 1 to 10 https redirect URLs, or http://127.0.0.1 ones for native apps.",
        ));
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM oauth_apps WHERE owner_id = $1")
        .bind(owner)
        .fetch_one(&state.db)
        .await?;
    if count >= 20 {
        return Err(Problem::conflict(
            "app_limit",
            "An account holds at most 20 apps.",
        ));
    }
    let id = Uuid::new_v4();
    let secret = new
        .confidential
        .then(|| auth::new_secret(Prefix::ClientSecret));
    sqlx::query("INSERT INTO oauth_apps (id, owner_id, name, redirect_uris, secret_digest) VALUES ($1, $2, $3, $4, $5)")
        .bind(id)
        .bind(owner)
        .bind(&name)
        .bind(&new.redirect_uris)
        .bind(secret.as_deref().map(auth::digest))
        .execute(&state.db)
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(App {
            client_id: id,
            name,
            redirect_uris: new.redirect_uris,
            confidential: new.confidential,
            client_secret: secret,
        }),
    ))
}

#[utoipa::path(get, path = "/api/v1/apps", tag = "developers", responses((status = 200, body = Vec<App>)), security(("session" = [])))]
pub async fn apps(State(state): State<AppState>, caller: Caller) -> Result<Json<Vec<App>>> {
    let rows = sqlx::query("SELECT id, name, redirect_uris, secret_digest IS NOT NULL AS confidential FROM oauth_apps WHERE owner_id = $1 ORDER BY created_at")
        .bind(caller.member()?)
        .fetch_all(&state.db)
        .await?;
    Ok(Json(
        rows.iter()
            .map(|r| App {
                client_id: r.get("id"),
                name: r.get("name"),
                redirect_uris: r.get("redirect_uris"),
                confidential: r.get("confidential"),
                client_secret: None,
            })
            .collect(),
    ))
}

#[utoipa::path(delete, path = "/api/v1/apps/{id}", tag = "developers", params(("id" = Uuid, Path)), responses((status = 204)), security(("session" = [])))]
pub async fn delete_app(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
) -> Result<StatusCode> {
    let owner = caller.member()?;
    let mut tx = state.db.begin().await?;
    sqlx::query("DELETE FROM measurements WHERE grant_id IN (SELECT g.id FROM grants g JOIN oauth_apps a ON a.id = g.app_id WHERE a.id = $1 AND a.owner_id = $2)")
        .bind(id)
        .bind(owner)
        .execute(&mut *tx)
        .await?;
    let done = sqlx::query("DELETE FROM oauth_apps WHERE id = $1 AND owner_id = $2")
        .bind(id)
        .bind(owner)
        .execute(&mut *tx)
        .await?;
    if done.rows_affected() == 0 {
        return Err(Problem::not_found());
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, ToSchema, IntoParams, Clone)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct AuthorizeRequest {
    pub client_id: Uuid,
    pub redirect_uri: String,
    /// Space-separated scopes.
    pub scope: String,
    #[serde(default)]
    pub state: String,
    pub code_challenge: String,
    pub code_challenge_method: String,
    #[serde(default)]
    pub response_type: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct ScopeInfo {
    pub scope: String,
    pub description: String,
}

#[derive(Serialize, ToSchema)]
pub struct Consent {
    pub app_name: String,
    pub redirect_host: String,
    pub scopes: Vec<ScopeInfo>,
}

/// Checks a request before the member sees it. Nothing is redirected until the redirect URL is proven.
async fn check(state: &AppState, request: &AuthorizeRequest) -> Result<(String, Vec<String>)> {
    let row = sqlx::query("SELECT name, redirect_uris FROM oauth_apps WHERE id = $1")
        .bind(request.client_id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| Problem::bad_request("Unknown app."))?;
    let allowed: Vec<String> = row.get("redirect_uris");
    if !allowed.contains(&request.redirect_uri) {
        return Err(Problem::bad_request(
            "That redirect URL isn't registered for this app.",
        ));
    }
    if request
        .response_type
        .as_deref()
        .is_some_and(|t| t != "code")
    {
        return Err(Problem::bad_request(
            "Only the authorization code flow is supported.",
        ));
    }
    let challenge_ok = request.code_challenge.len() == 43
        && request
            .code_challenge
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if request.code_challenge_method != "S256" || !challenge_ok {
        return Err(Problem::bad_request("PKCE with S256 is required."));
    }
    if request.state.len() > 512 {
        return Err(Problem::bad_request("`state` is too long."));
    }
    let mut scopes: Vec<String> = request
        .scope
        .split_ascii_whitespace()
        .map(str::to_owned)
        .collect();
    scopes.sort();
    scopes.dedup();
    if scopes.iter().any(|s| s == auth::CONTINUITY)
        && (!state.config.scoped_review_pilot
            || !["time:read", "measurements:create", "evidence:read"]
                .iter()
                .all(|required| scopes.iter().any(|s| s == required)))
    {
        return Err(Problem::bad_request(
            "Continuity needs the review pilot and explicit time, measurement creation and evidence access.",
        ));
    }
    if scopes.is_empty()
        || !scopes
            .iter()
            .all(|s| SCOPES.iter().any(|(name, _)| name == s))
    {
        return Err(Problem::bad_request("Unknown or missing scope."));
    }
    Ok((row.get("name"), scopes))
}

#[utoipa::path(get, path = "/api/v1/oauth/authorize", tag = "oauth", params(AuthorizeRequest), responses((status = 200, body = Consent)), security(("session" = [])))]
pub async fn consent(
    State(state): State<AppState>,
    caller: Caller,
    Query(request): Query<AuthorizeRequest>,
) -> Result<Json<Consent>> {
    caller.member()?;
    let (app_name, scopes) = check(&state, &request).await?;
    let host = Url::parse(&request.redirect_uri)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_default();
    Ok(Json(Consent {
        app_name,
        redirect_host: host,
        scopes: scopes
            .into_iter()
            .map(|s| ScopeInfo {
                description: SCOPES
                    .iter()
                    .find(|(n, _)| *n == s)
                    .map_or("", |(_, d)| d)
                    .to_owned(),
                scope: s,
            })
            .collect(),
    }))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Decision {
    #[serde(flatten)]
    #[schema(inline)]
    pub request: DecisionRequest,
    pub approve: bool,
    /// The projects to share. Leave out to share every project, including later ones.
    pub project_ids: Option<Vec<Uuid>>,
}

#[derive(Deserialize, ToSchema, Clone)]
pub struct DecisionRequest {
    pub client_id: Uuid,
    pub redirect_uri: String,
    pub scope: String,
    #[serde(default)]
    pub state: String,
    pub code_challenge: String,
    pub code_challenge_method: String,
}

#[derive(Serialize, ToSchema)]
pub struct Redirect {
    pub redirect: String,
}

#[utoipa::path(post, path = "/api/v1/oauth/authorize", tag = "oauth", request_body = Decision, responses((status = 200, body = Redirect)), security(("session" = [])))]
pub async fn decide(
    State(state): State<AppState>,
    caller: Caller,
    Json(decision): Json<serde_json::Value>,
) -> Result<Json<Redirect>> {
    let user = caller.member()?;
    // Flattening and deny_unknown_fields don't mix in serde, so unknown fields are checked by hand.
    let known = [
        "client_id",
        "redirect_uri",
        "scope",
        "state",
        "code_challenge",
        "code_challenge_method",
        "approve",
        "project_ids",
    ];
    if decision
        .as_object()
        .is_none_or(|o| o.keys().any(|k| !known.contains(&k.as_str())))
    {
        return Err(Problem::bad_request("Unknown field."));
    }
    let parsed: DecisionRequest = serde_json::from_value(decision.clone())
        .map_err(|_| Problem::bad_request("Incomplete request."))?;
    let approve = decision["approve"]
        .as_bool()
        .ok_or_else(|| Problem::bad_request("Say whether you approve."))?;
    let project_ids: Option<Vec<Uuid>> = serde_json::from_value(decision["project_ids"].clone())
        .map_err(|_| Problem::bad_request("Invalid project list."))?;
    let request = AuthorizeRequest {
        client_id: parsed.client_id,
        redirect_uri: parsed.redirect_uri,
        scope: parsed.scope,
        state: parsed.state,
        code_challenge: parsed.code_challenge,
        code_challenge_method: parsed.code_challenge_method,
        response_type: None,
    };
    let (_, scopes) = check(&state, &request).await?;
    let mut redirect =
        Url::parse(&request.redirect_uri).map_err(|_| Problem::bad_request("Bad redirect URL."))?;
    if !approve {
        redirect
            .query_pairs_mut()
            .append_pair("error", "access_denied")
            .append_pair("state", &request.state);
        return Ok(Json(Redirect {
            redirect: redirect.into(),
        }));
    }
    if let Some(ids) = &project_ids {
        let owned: i64 =
            sqlx::query_scalar("SELECT count(*) FROM projects WHERE user_id = $1 AND id = ANY($2)")
                .bind(user)
                .bind(ids)
                .fetch_one(&state.db)
                .await?;
        if ids.is_empty() || owned != ids.len() as i64 {
            return Err(Problem::bad_request(
                "Choose at least one of your own projects.",
            ));
        }
    }
    let code = auth::new_secret(Prefix::Code);
    let mut tx = state.db.begin().await?;
    let grant = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO grants (id, app_id, user_id, scopes, project_ids) VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(grant)
    .bind(request.client_id)
    .bind(user)
    .bind(&scopes)
    .bind(&project_ids)
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO oauth_codes (digest, grant_id, redirect_uri, code_challenge, expires_at) VALUES ($1, $2, $3, $4, now() + interval '5 minutes')")
        .bind(auth::digest(&code))
        .bind(grant)
        .bind(&request.redirect_uri)
        .bind(&request.code_challenge)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    redirect
        .query_pairs_mut()
        .append_pair("code", &code)
        .append_pair("state", &request.state);
    Ok(Json(Redirect {
        redirect: redirect.into(),
    }))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TokenRequest {
    pub grant_type: String,
    pub client_id: Uuid,
    pub client_secret: Option<String>,
    pub code: Option<String>,
    pub redirect_uri: Option<String>,
    pub code_verifier: Option<String>,
    pub refresh_token: Option<String>,
}

fn oauth_error(code: &'static str) -> Response {
    (
        StatusCode::BAD_REQUEST,
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({"error": code})),
    )
        .into_response()
}

/// RFC 6749 token endpoint, form-encoded, with RFC 6749 error bodies.
#[utoipa::path(post, path = "/api/v1/oauth/token", tag = "oauth",
    request_body(content = TokenRequest, content_type = "application/x-www-form-urlencoded"), responses((status = 200, body = Object)))]
pub async fn token(
    State(state): State<AppState>,
    Form(request): Form<TokenRequest>,
) -> Result<Response> {
    let app = sqlx::query("SELECT secret_digest FROM oauth_apps WHERE id = $1")
        .bind(request.client_id)
        .fetch_optional(&state.db)
        .await?;
    let Some(app) = app else {
        return Ok(oauth_error("invalid_client"));
    };
    if let Some(expected) = app.get::<Option<Vec<u8>>, _>("secret_digest") {
        // Comparing digests of high-entropy secrets leaks nothing useful through timing.
        if request.client_secret.as_deref().map(auth::digest) != Some(expected) {
            return Ok(oauth_error("invalid_client"));
        }
    }
    let mut tx = state.db.begin().await?;
    let grant: Uuid = match request.grant_type.as_str() {
        "authorization_code" => {
            let (Some(code), Some(redirect_uri), Some(verifier)) =
                (&request.code, &request.redirect_uri, &request.code_verifier)
            else {
                return Ok(oauth_error("invalid_request"));
            };
            let row = sqlx::query(
                "SELECT c.grant_id, c.redirect_uri, c.code_challenge, c.used_at IS NOT NULL AS used
                 FROM oauth_codes c JOIN grants g ON g.id = c.grant_id
                 WHERE c.digest = $1 AND g.app_id = $2 AND c.expires_at > now() AND g.revoked_at IS NULL FOR UPDATE OF c",
            )
            .bind(auth::digest(code))
            .bind(request.client_id)
            .fetch_optional(&mut *tx)
            .await?;
            let Some(row) = row else {
                return Ok(oauth_error("invalid_grant"));
            };
            let grant: Uuid = row.get("grant_id");
            if row.get::<bool, _>("used") {
                // A code presented twice may have been stolen: everything it issued stops working.
                webhooks::revoke_grants(&mut tx, &[grant]).await?;
                tx.commit().await?;
                return Ok(oauth_error("invalid_grant"));
            }
            let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
            let verifier_ok = (43..=128).contains(&verifier.len())
                && challenge == row.get::<String, _>("code_challenge");
            if !verifier_ok || *redirect_uri != row.get::<String, _>("redirect_uri") {
                return Ok(oauth_error("invalid_grant"));
            }
            sqlx::query("UPDATE oauth_codes SET used_at = now() WHERE digest = $1")
                .bind(auth::digest(code))
                .execute(&mut *tx)
                .await?;
            grant
        }
        "refresh_token" => {
            let Some(refresh) = &request.refresh_token else {
                return Ok(oauth_error("invalid_request"));
            };
            let row = sqlx::query(
                "SELECT t.grant_id, t.used_at IS NOT NULL AS used FROM tokens t JOIN grants g ON g.id = t.grant_id
                 WHERE t.digest = $1 AND t.kind = 'refresh' AND g.app_id = $2 AND t.expires_at > now() AND g.revoked_at IS NULL FOR UPDATE OF t",
            )
            .bind(auth::digest(refresh))
            .bind(request.client_id)
            .fetch_optional(&mut *tx)
            .await?;
            let Some(row) = row else {
                return Ok(oauth_error("invalid_grant"));
            };
            let grant: Uuid = row.get("grant_id");
            if row.get::<bool, _>("used") {
                webhooks::revoke_grants(&mut tx, &[grant]).await?;
                tx.commit().await?;
                return Ok(oauth_error("invalid_grant"));
            }
            sqlx::query("UPDATE tokens SET used_at = now() WHERE digest = $1")
                .bind(auth::digest(refresh))
                .execute(&mut *tx)
                .await?;
            grant
        }
        _ => return Ok(oauth_error("unsupported_grant_type")),
    };
    let access = auth::new_secret(Prefix::Access);
    let refresh = auth::new_secret(Prefix::Refresh);
    sqlx::query(
        "INSERT INTO tokens (digest, grant_id, kind, expires_at) VALUES
           ($1, $3, 'access', now() + $4 * interval '1 second'), ($2, $3, 'refresh', now() + $5 * interval '1 day')",
    )
    .bind(auth::digest(&access))
    .bind(auth::digest(&refresh))
    .bind(grant)
    .bind(ACCESS_SECONDS)
    .bind(REFRESH_DAYS)
    .execute(&mut *tx)
    .await?;
    let scopes: Vec<String> = sqlx::query_scalar("SELECT scopes FROM grants WHERE id = $1")
        .bind(grant)
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({"access_token": access, "token_type": "Bearer", "expires_in": ACCESS_SECONDS, "refresh_token": refresh, "scope": scopes.join(" ")})),
    )
        .into_response())
}

#[derive(Deserialize, ToSchema)]
pub struct RevokeRequest {
    pub token: String,
    pub client_id: Uuid,
}

/// RFC 7009: revoking any token ends its whole grant.
#[utoipa::path(post, path = "/api/v1/oauth/revoke", tag = "oauth",
    request_body(content = RevokeRequest, content_type = "application/x-www-form-urlencoded"), responses((status = 200)))]
pub async fn revoke(
    State(state): State<AppState>,
    Form(request): Form<RevokeRequest>,
) -> Result<StatusCode> {
    let mut tx = state.db.begin().await?;
    let grants: Vec<Uuid> = sqlx::query_scalar(
        "SELECT g.id FROM grants g JOIN tokens t ON t.grant_id = g.id WHERE t.digest = $1 AND g.app_id = $2",
    )
    .bind(auth::digest(&request.token))
    .bind(request.client_id)
    .fetch_all(&mut *tx)
    .await?;
    webhooks::revoke_grants(&mut tx, &grants).await?;
    tx.commit().await?;
    Ok(StatusCode::OK)
}

#[derive(Serialize, ToSchema)]
pub struct Grant {
    pub id: Uuid,
    /// Unanswered requests for extra access on this grant with a live measurement.
    pub pending_requests: i64,
    pub app_name: String,
    pub scopes: Vec<String>,
    pub project_ids: Option<Vec<Uuid>>,
    pub created_at: DateTime<Utc>,
    pub last_used_at: Option<DateTime<Utc>>,
}

/// The apps you've let read your data, and when each last did.
#[utoipa::path(get, path = "/api/v1/grants", tag = "account", responses((status = 200, body = Vec<Grant>)), security(("session" = [])))]
pub async fn grants(State(state): State<AppState>, caller: Caller) -> Result<Json<Vec<Grant>>> {
    let rows = sqlx::query(
        "SELECT g.id, a.name, g.scopes, g.project_ids, g.created_at, (SELECT max(at) FROM access_log l WHERE l.grant_id = g.id) AS last_used,
            (SELECT count(*) FROM evidence_requests r JOIN measurements m ON m.id=r.measurement_id
              WHERE r.grant_id=g.id AND r.user_id=g.user_id AND r.decision IS NULL
                AND cardinality(r.extra)>0 AND m.expires_at>now()) AS pending_requests
         FROM grants g JOIN oauth_apps a ON a.id = g.app_id WHERE g.user_id = $1 AND g.revoked_at IS NULL ORDER BY g.created_at",
    )
    .bind(caller.member()?)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(
        rows.iter()
            .map(|r| Grant {
                id: r.get("id"),
                app_name: r.get("name"),
                scopes: r.get("scopes"),
                project_ids: r.get("project_ids"),
                created_at: r.get("created_at"),
                last_used_at: r.get("last_used"),
                pending_requests: r.get("pending_requests"),
            })
            .collect(),
    ))
}

#[utoipa::path(delete, path = "/api/v1/grants/{id}", tag = "account", params(("id" = Uuid, Path)), responses((status = 204)), security(("session" = [])))]
pub async fn revoke_grant(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
) -> Result<StatusCode> {
    let user = caller.member()?;
    let mut tx = state.db.begin().await?;
    let own: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM grants WHERE id = $1 AND user_id = $2")
        .bind(id)
        .bind(user)
        .fetch_all(&mut *tx)
        .await?;
    if webhooks::revoke_grants(&mut tx, &own).await? == 0 {
        return Err(Problem::not_found());
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
