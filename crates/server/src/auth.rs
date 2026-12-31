// SPDX-License-Identifier: AGPL-3.0-only
//! Who is calling. Three kinds of credential, each limited to what it is for: a browser session (everything a
//! member can do), a device key (sending events), and an app token (reading what its grant allows).

use crate::AppState;
use crate::error::{Problem, Result};
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::{HeaderMap, Method, header};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};
use sqlx::Row;
use uuid::Uuid;

pub const SESSION_COOKIE: &str = "tandem_session";

#[derive(Clone, Copy)]
pub enum Prefix {
    Login,
    Session,
    Pairing,
    Device,
    Agent,
    Access,
    Refresh,
    Code,
    ClientSecret,
    SignIn,
}

impl Prefix {
    pub fn text(self) -> &'static str {
        match self {
            Prefix::Login => "tdl_",
            Prefix::Session => "tds_",
            Prefix::Pairing => "tdp_",
            Prefix::Device => "tdd_",
            Prefix::Agent => "tdm_",
            Prefix::Access => "tda_",
            Prefix::Refresh => "tdr_",
            Prefix::Code => "tdc_",
            Prefix::ClientSecret => "tdk_",
            Prefix::SignIn => "tdh_",
        }
    }
}

/// 256 random bits. Only the SHA-256 digest is ever stored.
pub fn new_secret(prefix: Prefix) -> String {
    let bytes: [u8; 32] = rand::random();
    format!("{}{}", prefix.text(), URL_SAFE_NO_PAD.encode(bytes))
}

pub fn digest(secret: &str) -> Vec<u8> {
    Sha256::digest(secret.as_bytes()).to_vec()
}

pub(crate) const CONTINUITY: &str = "evidence:continuity";

pub const SCOPES: &[(&str, &str)] = &[
    ("profile:read", "See your handle and name"),
    (
        "projects:read",
        "See your project names and repository links",
    ),
    ("time:read", "Read your tracked hours"),
    (
        "measurements:create",
        "Save a fixed record of your hours for a date range",
    ),
    (
        "analytics:read",
        "See agent runtime and how you worked alongside it",
    ),
    ("evidence:read", "See why time was or wasn't counted"),
    (
        CONTINUITY,
        "For selected projects, let Tandem check up to 60 seconds of focus, edits and device interruptions before each saved window. Only a separately approved answer can use this check.",
    ),
    (
        "identity:read",
        "Confirm which Hack Club account you are, so a program can match your hours to you",
    ),
];

#[derive(Clone, Debug)]
pub struct AppAccess {
    pub grant: Uuid,
    pub scopes: Vec<String>,
    /// None means every project.
    pub projects: Option<Vec<Uuid>>,
}

#[derive(Clone, Debug)]
pub enum Credential {
    Session,
    Device { id: Uuid },
    App(AppAccess),
}

#[derive(Clone, Debug)]
pub struct Caller {
    pub user: Uuid,
    pub credential: Credential,
}

impl Caller {
    /// The signed-in member, using the web app.
    pub fn member(&self) -> Result<Uuid> {
        match self.credential {
            Credential::Session => Ok(self.user),
            _ => Err(Problem::forbidden(
                "This needs you to be signed in on the web.",
            )),
        }
    }

    /// A signed-in member, or one of their paired computers, so the desktop app can show what any member sees.
    /// Connected apps are refused.
    pub fn member_or_computer(&self) -> Result<Uuid> {
        match self.credential {
            Credential::Session | Credential::Device { .. } => Ok(self.user),
            Credential::App(_) => self.member(),
        }
    }

    /// A signed-in member, or an app whose grant has `scope`.
    pub fn reader(&self, scope: &str) -> Result<Uuid> {
        match &self.credential {
            Credential::Session => Ok(self.user),
            Credential::App(app) if app.scopes.iter().any(|s| s == scope) => Ok(self.user),
            Credential::App(_) => Err(Problem::forbidden(format!(
                "The app wasn't given the {scope} scope."
            ))),
            Credential::Device { .. } => {
                Err(Problem::forbidden("A device key can only send events."))
            }
        }
    }

    /// Whether this caller may see `project` at all.
    pub fn sees(&self, project: Uuid) -> bool {
        match &self.credential {
            Credential::App(AppAccess {
                projects: Some(allowed),
                ..
            }) => allowed.contains(&project),
            _ => true,
        }
    }

    pub fn grant(&self) -> Option<Uuid> {
        match &self.credential {
            Credential::App(app) => Some(app.grant),
            _ => None,
        }
    }
}

pub(crate) fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
}

pub fn session_cookie(headers: &HeaderMap) -> Option<&str> {
    cookie_value(headers, SESSION_COOKIE)
}

pub fn cookie_value<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|pair| {
            let (found, value) = pair.trim().split_once('=')?;
            (found == name).then_some(value)
        })
}

/// Uploads stamp the device in the same transaction as the events. Authentication
/// still happens before extracting the body, without holding a connection for it.
pub struct UploadCaller(pub Caller);

impl FromRequestParts<AppState> for UploadCaller {
    type Rejection = Problem;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self> {
        Caller::authenticate(parts, state, false).await.map(Self)
    }
}

impl FromRequestParts<AppState> for Caller {
    type Rejection = Problem;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self> {
        Self::authenticate(parts, state, true).await
    }
}

impl Caller {
    async fn authenticate(parts: &mut Parts, state: &AppState, stamp_device: bool) -> Result<Self> {
        if let Some(token) = bearer(&parts.headers) {
            if token.starts_with(Prefix::Device.text()) {
                // `last_seen_at` is written at most once a minute: a write on every upload costs a commit.
                let row = sqlx::query(if stamp_device {
                    "WITH device AS (
                         SELECT id, user_id, last_seen_at FROM devices WHERE token_digest = $1 AND revoked_at IS NULL
                     ), seen AS (
                         UPDATE devices SET last_seen_at = now() WHERE id IN (
                             SELECT id FROM device
                             WHERE last_seen_at IS NULL OR last_seen_at < now() - interval '1 minute')
                     )
                     SELECT id, user_id FROM device"
                } else {
                    "SELECT id, user_id FROM devices WHERE token_digest = $1 AND revoked_at IS NULL"
                })
                .bind(digest(token))
                .fetch_optional(&state.db)
                .await?
                .ok_or_else(Problem::unauthorized)?;
                return Ok(Caller {
                    user: row.get("user_id"),
                    credential: Credential::Device { id: row.get("id") },
                });
            }
            let row = sqlx::query(
                "SELECT g.id, g.user_id, g.scopes, g.project_ids FROM tokens t JOIN grants g ON g.id = t.grant_id
                 WHERE t.digest = $1 AND t.kind = 'access' AND t.expires_at > now() AND g.revoked_at IS NULL",
            )
            .bind(digest(token))
            .fetch_optional(&state.db)
            .await?
            .ok_or_else(Problem::unauthorized)?;
            let access = AppAccess {
                grant: row.get("id"),
                scopes: row.get("scopes"),
                projects: row.get("project_ids"),
            };
            return Ok(Caller {
                user: row.get("user_id"),
                credential: Credential::App(access),
            });
        }
        let cookie = session_cookie(&parts.headers).ok_or_else(Problem::unauthorized)?;
        // A browser attaches the cookie by itself, so a change must also come from Tandem's own pages.
        if !matches!(parts.method, Method::GET | Method::HEAD) {
            require_same_origin(&parts.headers, state)?;
        }
        let user: Uuid = sqlx::query_scalar(
            "SELECT user_id FROM sessions WHERE digest = $1 AND expires_at > now()",
        )
        .bind(digest(cookie))
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(Problem::unauthorized)?;
        Ok(Caller {
            user,
            credential: Credential::Session,
        })
    }
}

pub fn require_same_origin(headers: &HeaderMap, state: &AppState) -> Result<()> {
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok());
    if origin.is_none() || origin != state.config.request_origin(headers) {
        return Err(Problem::forbidden("The request didn't come from Tandem."));
    }
    Ok(())
}
