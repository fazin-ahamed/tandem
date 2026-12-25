// SPDX-License-Identifier: AGPL-3.0-only
//! Signed webhooks for developer apps (PRD §16.4). Bodies carry IDs, revisions and a policy, never evidence; the app
//! reads the data it was granted. Each request is signed `v1=HMAC-SHA256(secret, timestamp + "." + body)`.
//!
//! Sending to a URL a stranger chose must not reach private networks: https only, every resolved address public,
//! the connection pinned to the addresses that were checked (so DNS can't change between check and use), no
//! redirects, no proxy, short timeouts and the response body never read.

use crate::AppState;
use crate::auth::Caller;
use crate::error::{Problem, Result};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, SecondsFormat, Utc};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::Sha256;
use sqlx::postgres::PgRow;
use sqlx::{PgPool, Postgres, Row, Transaction};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;
use url::{Host, Url};
use utoipa::ToSchema;
use uuid::Uuid;

/// Waits after each failed attempt, about 24 hours in all. Then the delivery is dead and can be resent by hand.
const BACKOFF_SECONDS: [i64; 7] = [60, 300, 1800, 7200, 18_000, 28_800, 28_800];
const PER_APP: i64 = 5;
const TIMEOUT: Duration = Duration::from_secs(10);

/// Whether an address is on the public internet.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => public_v4(ip),
        IpAddr::V6(ip) => public_v6(ip),
    }
}

fn public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_multicast()
        || a == 0
        || a >= 240
        || (a == 100 && (64..128).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 192 && b == 88 && c == 99)
        || (a == 198 && (b == 18 || b == 19)))
}

fn public_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return public_v4(v4);
    }
    let s = ip.segments();
    let embedded = |hi: u16, lo: u16| {
        let [a, b] = hi.to_be_bytes();
        let [c, d] = lo.to_be_bytes();
        public_v4(Ipv4Addr::new(a, b, c, d))
    };
    // NAT64 reaches the IPv4 address in the last 32 bits.
    if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        return embedded(s[6], s[7]);
    }
    // 6to4 reaches the IPv4 address after the prefix.
    if s[0] == 0x2002 {
        return embedded(s[1], s[2]);
    }
    // Otherwise only global unicast (2000::/3), without Teredo, benchmarking and documentation blocks.
    (s[0] & 0xe000) == 0x2000
        && !(s[0] == 0x2001 && s[1] < 0x0200)
        && !(s[0] == 0x2001 && s[1] == 0x0db8)
        && !(s[0] == 0x3fff && s[1] < 0x1000)
}

fn check_url(url: &str, allow_local: bool) -> std::result::Result<Url, &'static str> {
    let parsed = Url::parse(url).map_err(|_| "That isn't a URL.")?;
    let scheme_ok = parsed.scheme() == "https" || (allow_local && parsed.scheme() == "http");
    if !scheme_ok
        || url.len() > 500
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.fragment().is_some()
    {
        return Err("Use an https URL without a password or fragment.");
    }
    let literal = match parsed.host() {
        Some(Host::Ipv4(ip)) => Some(IpAddr::V4(ip)),
        Some(Host::Ipv6(ip)) => Some(IpAddr::V6(ip)),
        Some(Host::Domain(name)) if !name.eq_ignore_ascii_case("localhost") => None,
        _ if allow_local => None,
        _ => return Err("Use a public address."),
    };
    if !allow_local && literal.is_some_and(|ip| !is_public(ip)) {
        return Err("Use a public address.");
    }
    Ok(parsed)
}

pub fn signature(secret: &[u8], timestamp: i64, body: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret).expect("HMAC takes any key length");
    mac.update(format!("{timestamp}.{body}").as_bytes());
    let hex: String = mac
        .finalize()
        .into_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("v1={hex}")
}

/// Sends one request and returns the status code, or why it wasn't sent.
async fn send(
    allow_local: bool,
    url: &str,
    secret: &[u8],
    delivery: Uuid,
    body: &str,
) -> std::result::Result<u16, String> {
    let parsed = check_url(url, allow_local).map_err(str::to_owned)?;
    let host = parsed.host_str().ok_or("no host")?.to_owned();
    let port = parsed.port_or_known_default().ok_or("no port")?;
    let addresses: Vec<SocketAddr> = tokio::time::timeout(
        TIMEOUT,
        tokio::net::lookup_host((host.trim_matches(['[', ']']), port)),
    )
    .await
    .map_err(|_| "DNS lookup timed out")?
    .map_err(|_| "DNS lookup failed")?
    .collect();
    if addresses.is_empty() || (!allow_local && !addresses.iter().all(|a| is_public(a.ip()))) {
        return Err("the address isn't public".into());
    }
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(TIMEOUT)
        .no_proxy()
        .https_only(!allow_local)
        .resolve_to_addrs(&host, &addresses)
        .build()
        .map_err(|_| "could not build the client")?;
    let timestamp = Utc::now().timestamp();
    let response = client
        .post(parsed)
        .header("content-type", "application/json")
        .header("user-agent", "Tandem-Webhooks/1")
        .header("tandem-delivery", delivery.to_string())
        .header("tandem-timestamp", timestamp.to_string())
        .header("tandem-signature", signature(secret, timestamp, body))
        .body(body.to_owned())
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                "timed out"
            } else {
                "could not connect"
            }
        })?;
    Ok(response.status().as_u16())
}

/// At most this many simultaneous sends per worker, including on a busy queue.
const CONCURRENCY: i64 = 8;

/// Lease only the rows we can send immediately. One indexed claim also covers the empty queue.
async fn claim_due(db: &PgPool, limit: i64) -> sqlx::Result<Vec<PgRow>> {
    // A fixed array of picked IDs keeps the primary-key lookup cheap even on a generic prepared plan.
    sqlx::query(
        "UPDATE deliveries d SET attempts = d.attempts + 1, next_attempt_at = now() + interval '5 minutes'
         FROM webhooks w WHERE w.id = d.webhook_id AND d.id = ANY(ARRAY(
           SELECT id FROM deliveries WHERE delivered_at IS NULL AND dead_at IS NULL AND next_attempt_at <= now()
           ORDER BY next_attempt_at FOR UPDATE SKIP LOCKED LIMIT $1))
         RETURNING d.id, d.event_type, d.body, d.attempts, d.created_at, w.url, w.secret",
    )
    .bind(limit)
    .fetch_all(db)
    .await
}

/// Takes one due delivery and attempts it. Safe to run from several workers.
pub async fn run_one(state: &AppState) -> anyhow::Result<bool> {
    let Some(row) = claim_due(&state.db, 1).await?.pop() else {
        return Ok(false);
    };
    deliver(state, row).await?;
    Ok(true)
}

async fn deliver(state: &AppState, row: PgRow) -> sqlx::Result<()> {
    let id: Uuid = row.get("id");
    let created: DateTime<Utc> = row.get("created_at");
    let body = json!({
        "id": id,
        "type": row.get::<String, _>("event_type"),
        "created_at": created.to_rfc3339_opts(SecondsFormat::Secs, true),
        "data": row.get::<Value, _>("body"),
    })
    .to_string();
    let outcome = send(
        state.config.webhooks_allow_local,
        row.get("url"),
        row.get("secret"),
        id,
        &body,
    )
    .await;
    let (status, error) = match outcome {
        Ok(code) => (Some(i32::from(code)), None),
        Err(why) => (None, Some(why)),
    };
    let delivered = status.is_some_and(|s| (200..300).contains(&s));
    let attempts: i32 = row.get("attempts");
    let wait = BACKOFF_SECONDS.get((attempts - 1).max(0) as usize);
    sqlx::query(
        "UPDATE deliveries SET last_status = $2, last_error = $3,
           delivered_at = CASE WHEN $4 THEN now() END,
           dead_at = CASE WHEN NOT $4 AND $5::bigint IS NULL THEN now() END,
           next_attempt_at = now() + coalesce($5, 0) * interval '1 second'
         WHERE id = $1",
    )
    .bind(id)
    .bind(status)
    .bind(error)
    .bind(delivered)
    .bind(wait.copied())
    .execute(&state.db)
    .await?;
    Ok(())
}

/// Lease only enough deliveries to fill free slots. Never cancel other sends on a claim error.
async fn refill(
    state: &AppState,
    sending: &mut tokio::task::JoinSet<sqlx::Result<()>>,
) -> sqlx::Result<()> {
    let free = CONCURRENCY - sending.len() as i64;
    for row in claim_due(&state.db, free).await? {
        let state = state.clone();
        sending.spawn(async move { deliver(&state, row).await });
    }
    Ok(())
}

pub async fn work(state: AppState) {
    let mut sending = tokio::task::JoinSet::new();
    loop {
        if let Err(error) = refill(&state, &mut sending).await {
            tracing::error!(%error, "webhook claim failed");
            tokio::time::sleep(Duration::from_secs(1)).await;
            continue;
        }
        // Poll for new work even when the only outstanding delivery is slow.
        tokio::select! {
            Some(first) = sending.join_next() => {
                // Batch all slots that finished together, without waiting for the rest.
                let mut finished = Some(first);
                while let Some(done) = finished {
                    match done {
                        Ok(Ok(())) => {}
                        Ok(Err(error)) => tracing::error!(%error, "webhook delivery failed"),
                        Err(error) => tracing::error!(%error, "webhook task failed"),
                    }
                    finished = sending.try_join_next();
                }
            }
            _ = tokio::time::sleep(Duration::from_secs(1)), if sending.len() < CONCURRENCY as usize => {}
        }
    }
}

/// Grants an app may still use: not revoked, with a token that hasn't expired. Updates go only to these, so an app
/// that stopped using its access doesn't keep learning when someone works.
const LIVE: &str = "g.revoked_at IS NULL AND EXISTS (SELECT 1 FROM tokens t WHERE t.grant_id = g.id AND t.expires_at > now())";

/// Tells apps with `time:read` which of their projects changed in the published ledger.
pub(crate) async fn time_updated(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    previous: &str,
    policy: &str,
    revision: i64,
) -> sqlx::Result<()> {
    // Compare the exact public intervals on each side of this revision boundary.
    // Unchanged chunks never participate. A policy switch compares the predecessor
    // against the whole first published revision. Older pinned chunks stay out.
    let sql = format!(
        "WITH eligible AS MATERIALIZED (
           SELECT g.id AS grant_id, w.id AS webhook_id, g.project_ids
           FROM grants g JOIN webhooks w ON w.app_id = g.app_id
           WHERE g.user_id = $1 AND 'time:read' = ANY(g.scopes) AND {LIVE}
         ), sides AS (
           SELECT s.project_id,s.span,s.weight_ppm,s.kind
           FROM credit_chunks c JOIN credit_chunk_spans s USING(user_id,policy_id,day,from_revision)
           WHERE c.user_id=$1 AND c.policy_id=$3 AND (c.from_revision=$4 OR c.to_revision=$4)
           UNION ALL
           SELECT s.project_id,s.span,s.weight_ppm,s.kind FROM credit_spans s
           JOIN current_ledgers l USING(user_id,policy_id,revision)
           WHERE $2<>$3 AND s.user_id=$1 AND s.policy_id=$2
         ), changed AS MATERIALIZED (
           SELECT DISTINCT project_id FROM sides WHERE EXISTS (SELECT FROM eligible)
           GROUP BY project_id,span,weight_ppm,kind HAVING count(*) = 1
         )
         INSERT INTO deliveries (id, webhook_id, user_id, event_type, body)
         SELECT gen_random_uuid(), e.webhook_id, $1, 'project.time.updated',
           jsonb_build_object('grant_id', e.grant_id, 'project_ids', array_agg(c.project_id ORDER BY c.project_id), 'policy_id', $3::text, 'revision', 'rev_' || $4::bigint)
         FROM eligible e JOIN changed c ON e.project_ids IS NULL OR c.project_id = ANY(e.project_ids)
         GROUP BY e.webhook_id,e.grant_id"
    );
    sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(user)
        .bind(previous)
        .bind(policy)
        .bind(revision)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Tells each app that one of its saved measurements now has a newer revision behind it. Sent once per measurement.
pub(crate) async fn measurements_superseded(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    policy: &str,
    revision: i64,
) -> sqlx::Result<()> {
    sqlx::query(
        "WITH old AS (
           UPDATE measurements SET superseded_notified = true
           WHERE user_id = $1 AND policy_id = $2 AND revision < $3 AND NOT superseded_notified
             AND grant_id IS NOT NULL AND expires_at > now()
           RETURNING id, grant_id)
         INSERT INTO deliveries (id, webhook_id, user_id, event_type, body)
         SELECT gen_random_uuid(), w.id, g.user_id, 'measurement.superseded',
           jsonb_build_object('grant_id', g.id, 'measurement_id', old.id, 'revision', 'rev_' || $3::bigint)
         FROM old JOIN grants g ON g.id = old.grant_id AND g.revoked_at IS NULL JOIN webhooks w ON w.app_id = g.app_id",
    )
    .bind(user)
    .bind(policy)
    .bind(revision)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// A project's name or repository link changed.
pub(crate) async fn mapping_updated(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    project: Uuid,
) -> sqlx::Result<()> {
    let sql = format!(
        "INSERT INTO deliveries (id, webhook_id, user_id, event_type, body)
         SELECT gen_random_uuid(), w.id, g.user_id, 'project.mapping.updated', jsonb_build_object('grant_id', g.id, 'project_id', $2::uuid)
         FROM grants g JOIN webhooks w ON w.app_id = g.app_id
         WHERE g.user_id = $1 AND 'projects:read' = ANY(g.scopes) AND (g.project_ids IS NULL OR $2 = ANY(g.project_ids)) AND {LIVE}"
    );
    // Only the constant LIVE is put into the text; every value is bound.
    sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(user)
        .bind(project)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Revokes grants that aren't revoked yet and tells their apps. Returns how many it revoked.
pub(crate) async fn revoke_grants(
    tx: &mut Transaction<'_, Postgres>,
    grants: &[Uuid],
) -> sqlx::Result<u64> {
    let revoked: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE grants SET revoked_at = now() WHERE id = ANY($1) AND revoked_at IS NULL RETURNING id",
    )
    .bind(grants)
    .fetch_all(&mut **tx)
    .await?;
    sqlx::query(
        "INSERT INTO deliveries (id, webhook_id, user_id, event_type, body)
         SELECT gen_random_uuid(), w.id, g.user_id, 'grant.revoked', jsonb_build_object('grant_id', g.id)
         FROM grants g JOIN webhooks w ON w.app_id = g.app_id WHERE g.id = ANY($1)",
    )
    .bind(&revoked)
    .execute(&mut **tx)
    .await?;
    Ok(revoked.len() as u64)
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewWebhook {
    pub url: String,
}

#[derive(Serialize, ToSchema)]
pub struct Webhook {
    pub id: Uuid,
    pub url: String,
    pub created_at: DateTime<Utc>,
    /// Shown once. Check `Tandem-Signature` with it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
}

async fn own_app(state: &AppState, owner: Uuid, app: Uuid) -> Result<()> {
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM oauth_apps WHERE id = $1 AND owner_id = $2)",
    )
    .bind(app)
    .bind(owner)
    .fetch_one(&state.db)
    .await?;
    exists.then_some(()).ok_or_else(Problem::not_found)
}

async fn own_webhook(state: &AppState, owner: Uuid, webhook: Uuid) -> Result<()> {
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM webhooks w JOIN oauth_apps a ON a.id = w.app_id WHERE w.id = $1 AND a.owner_id = $2)",
    )
    .bind(webhook)
    .bind(owner)
    .fetch_one(&state.db)
    .await?;
    exists.then_some(()).ok_or_else(Problem::not_found)
}

async fn enqueue_ping(state: &AppState, webhook: Uuid) -> Result<()> {
    sqlx::query(
        "INSERT INTO deliveries (id, webhook_id, event_type, body) VALUES ($1, $2, 'ping', '{}')",
    )
    .bind(Uuid::new_v4())
    .bind(webhook)
    .execute(&state.db)
    .await?;
    Ok(())
}

#[utoipa::path(post, path = "/api/v1/apps/{id}/webhooks", tag = "developers", params(("id" = Uuid, Path)), request_body = NewWebhook,
    responses((status = 201, body = Webhook)), security(("session" = [])))]
pub async fn create(
    State(state): State<AppState>,
    caller: Caller,
    Path(app): Path<Uuid>,
    Json(new): Json<NewWebhook>,
) -> Result<(StatusCode, Json<Webhook>)> {
    let owner = caller.member()?;
    own_app(&state, owner, app).await?;
    check_url(&new.url, state.config.webhooks_allow_local).map_err(Problem::bad_request)?;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM webhooks WHERE app_id = $1")
        .bind(app)
        .fetch_one(&state.db)
        .await?;
    if count >= PER_APP {
        return Err(Problem::conflict(
            "webhook_limit",
            "An app holds at most 5 webhooks.",
        ));
    }
    let secret: [u8; 32] = rand::random();
    let secret = format!("whsec_{}", URL_SAFE_NO_PAD.encode(secret));
    let id = Uuid::new_v4();
    // The secret must be kept to sign with, unlike sign-in keys, which are stored only as digests.
    let created: DateTime<Utc> = sqlx::query_scalar(
        "INSERT INTO webhooks (id, app_id, url, secret) VALUES ($1, $2, $3, $4) RETURNING created_at",
    )
    .bind(id)
    .bind(app)
    .bind(&new.url)
    .bind(secret.as_bytes())
    .fetch_one(&state.db)
    .await?;
    enqueue_ping(&state, id).await?;
    Ok((
        StatusCode::CREATED,
        Json(Webhook {
            id,
            url: new.url,
            created_at: created,
            secret: Some(secret),
        }),
    ))
}

#[utoipa::path(get, path = "/api/v1/apps/{id}/webhooks", tag = "developers", params(("id" = Uuid, Path)),
    responses((status = 200, body = Vec<Webhook>)), security(("session" = [])))]
pub async fn list(
    State(state): State<AppState>,
    caller: Caller,
    Path(app): Path<Uuid>,
) -> Result<Json<Vec<Webhook>>> {
    own_app(&state, caller.member()?, app).await?;
    let rows = sqlx::query(
        "SELECT id, url, created_at FROM webhooks WHERE app_id = $1 ORDER BY created_at",
    )
    .bind(app)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(
        rows.iter()
            .map(|r| Webhook {
                id: r.get("id"),
                url: r.get("url"),
                created_at: r.get("created_at"),
                secret: None,
            })
            .collect(),
    ))
}

#[utoipa::path(delete, path = "/api/v1/webhooks/{id}", tag = "developers", params(("id" = Uuid, Path)),
    responses((status = 204)), security(("session" = [])))]
pub async fn remove(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
) -> Result<StatusCode> {
    own_webhook(&state, caller.member()?, id).await?;
    sqlx::query("DELETE FROM webhooks WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize, ToSchema)]
pub struct Delivery {
    pub id: Uuid,
    pub event_type: String,
    pub attempts: i32,
    pub created_at: DateTime<Utc>,
    pub delivered_at: Option<DateTime<Utc>>,
    /// Set when every retry failed. It can be resent.
    pub dead_at: Option<DateTime<Utc>>,
    pub last_status: Option<i32>,
    pub last_error: Option<String>,
}

#[utoipa::path(get, path = "/api/v1/webhooks/{id}/deliveries", tag = "developers", params(("id" = Uuid, Path)),
    responses((status = 200, body = Vec<Delivery>)), security(("session" = [])))]
pub async fn deliveries(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
) -> Result<Json<Vec<Delivery>>> {
    own_webhook(&state, caller.member()?, id).await?;
    // Bodies hold member IDs, so the list shows only what happened to each send.
    let rows = sqlx::query(
        "SELECT id, event_type, attempts, created_at, delivered_at, dead_at, last_status, last_error
         FROM deliveries WHERE webhook_id = $1 ORDER BY created_at DESC LIMIT 50",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(
        rows.iter()
            .map(|r| Delivery {
                id: r.get("id"),
                event_type: r.get("event_type"),
                attempts: r.get("attempts"),
                created_at: r.get("created_at"),
                delivered_at: r.get("delivered_at"),
                dead_at: r.get("dead_at"),
                last_status: r.get("last_status"),
                last_error: r.get("last_error"),
            })
            .collect(),
    ))
}

#[utoipa::path(post, path = "/api/v1/webhooks/{id}/ping", tag = "developers", params(("id" = Uuid, Path)),
    responses((status = 202)), security(("session" = [])))]
pub async fn ping(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
) -> Result<StatusCode> {
    own_webhook(&state, caller.member()?, id).await?;
    enqueue_ping(&state, id).await?;
    Ok(StatusCode::ACCEPTED)
}

#[utoipa::path(post, path = "/api/v1/webhooks/{id}/deliveries/{delivery}/resend", tag = "developers",
    params(("id" = Uuid, Path), ("delivery" = Uuid, Path)), responses((status = 202)), security(("session" = [])))]
pub async fn resend(
    State(state): State<AppState>,
    caller: Caller,
    Path((id, delivery)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode> {
    own_webhook(&state, caller.member()?, id).await?;
    let done = sqlx::query(
        "UPDATE deliveries SET attempts = 0, delivered_at = NULL, dead_at = NULL, next_attempt_at = now()
         WHERE id = $1 AND webhook_id = $2",
    )
    .bind(delivery)
    .bind(id)
    .execute(&state.db)
    .await?;
    if done.rows_affected() == 0 {
        return Err(Problem::not_found());
    }
    Ok(StatusCode::ACCEPTED)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn an_idle_worker_uses_one_claim(db: PgPool) -> sqlx::Result<()> {
        // A statement-level trigger fires even when no rows qualify. Count DB work, not wall-clock sleeps.
        sqlx::raw_sql(
            "CREATE TABLE claim_calls (n integer);
             CREATE FUNCTION count_claims() RETURNS trigger LANGUAGE plpgsql AS $$
             BEGIN INSERT INTO claim_calls VALUES (1); RETURN NULL; END $$;
             CREATE TRIGGER count_claims AFTER UPDATE ON deliveries FOR EACH STATEMENT EXECUTE FUNCTION count_claims();",
        )
        .execute(&db)
        .await?;
        let config =
            crate::Config::new("https://example.invalid", tandem_engine::Policy::strict()).unwrap();
        let state = AppState::new(db.clone(), config);
        let mut sending = tokio::task::JoinSet::new();
        refill(&state, &mut sending).await?;
        assert!(sending.is_empty());
        let calls: i64 = sqlx::query_scalar("SELECT count(*) FROM claim_calls")
            .fetch_one(&db)
            .await?;
        assert_eq!(calls, 1);
        Ok(())
    }

    async fn test_hook(db: &PgPool, url: &str) -> sqlx::Result<Uuid> {
        sqlx::query_scalar(
            "WITH u AS (INSERT INTO users (id, handle) VALUES (gen_random_uuid(), 'queue-test') RETURNING id),
             a AS (INSERT INTO oauth_apps (id, owner_id, name, redirect_uris)
                   SELECT gen_random_uuid(), id, 'fixture', ARRAY['https://example.invalid'] FROM u RETURNING id)
             INSERT INTO webhooks (id, app_id, url, secret)
             SELECT gen_random_uuid(), id, $1, 'fixture' FROM a RETURNING id",
        )
        .bind(url)
        .fetch_one(db)
        .await
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn a_slow_delivery_does_not_block_the_next_claim(db: PgPool) -> anyhow::Result<()> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let hook = test_hook(&db, &format!("http://{}/", listener.local_addr()?)).await?;
        sqlx::query(
            "INSERT INTO deliveries (id, webhook_id, event_type, body, next_attempt_at)
             SELECT gen_random_uuid(), $1, 'ping', to_jsonb(n), now() - n * interval '1 second'
             FROM generate_series(1, $2::int) n",
        )
        .bind(hook)
        .bind(CONCURRENCY as i32 + 1)
        .execute(&db)
        .await?;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let app = axum::Router::new().route(
            "/",
            axum::routing::post(move |Json(body): Json<Value>| async move {
                let n = body["data"].as_i64().unwrap();
                tx.send(n).unwrap();
                if n == CONCURRENCY + 1 {
                    // The oldest item stays in flight until the test ends.
                    std::future::pending::<()>().await;
                }
                StatusCode::OK
            }),
        );
        let mut config = crate::Config::new(
            "https://example.invalid",
            tandem_engine::Policy::published_strict(),
        )?;
        config.webhooks_allow_local = true;
        let state = AppState::new(db, config);
        tokio::select! {
            _ = axum::serve(listener, app) => panic!("receiver stopped"),
            _ = work(state) => panic!("worker stopped"),
            _ = tokio::time::sleep(TIMEOUT / 2) => panic!("delivery waited for the slow receiver"),
            _ = async {
                let mut received = Vec::new();
                for _ in 0..=CONCURRENCY {
                    received.push(rx.recv().await.unwrap());
                }
                received.sort_unstable();
                assert_eq!(received, (1..=CONCURRENCY + 1).collect::<Vec<_>>());
            } => {}
        }
        Ok(())
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn batch_claims_skip_locked_and_ineligible_rows(db: PgPool) -> sqlx::Result<()> {
        let hook = test_hook(&db, "https://example.invalid").await?;
        sqlx::query(
            "INSERT INTO deliveries (id, webhook_id, event_type, body, next_attempt_at, delivered_at, dead_at)
             SELECT gen_random_uuid(), $1, 'ping', to_jsonb(n),
                 now() + CASE WHEN n = 22 THEN interval '1 hour' ELSE (n - 30) * interval '1 minute' END,
                 CASE WHEN n = 20 THEN now() END, CASE WHEN n = 21 THEN now() END
             FROM generate_series(1, 22) AS n",
        )
        .bind(hook)
        .execute(&db)
        .await?;

        // A third worker holds the oldest due row. Two workers can claim separate full waves without it.
        let mut held = db.begin().await?;
        sqlx::query("SELECT id FROM deliveries WHERE body = '1'::jsonb FOR UPDATE")
            .fetch_one(&mut *held)
            .await?;
        let (a, b) = tokio::try_join!(claim_due(&db, CONCURRENCY), claim_due(&db, CONCURRENCY))?;
        assert_eq!((a.len(), b.len()), (8, 8));
        let ordinals = |rows: Vec<PgRow>| {
            let mut ids: Vec<_> = rows
                .iter()
                .map(|r| r.get::<Value, _>("body").as_i64().unwrap())
                .collect();
            ids.sort_unstable();
            ids
        };
        assert_eq!(
            ordinals(a.into_iter().chain(b).collect()),
            (2..=17).collect::<Vec<_>>()
        );
        held.rollback().await?;
        assert_eq!(ordinals(claim_due(&db, CONCURRENCY).await?), [1, 18, 19]);
        assert!(claim_due(&db, CONCURRENCY).await?.is_empty());

        // A claim increments attempts once and leaves a five-minute lease; excluded rows weren't touched.
        let (leased, untouched): (i64, i64) = sqlx::query_as(
            "SELECT count(*) FILTER (WHERE attempts = 1 AND next_attempt_at > now()
                          AND next_attempt_at <= now() + interval '5 minutes'),
                    count(*) FILTER (WHERE attempts = 0) FROM deliveries",
        )
        .fetch_one(&db)
        .await?;
        assert_eq!((leased, untouched), (19, 3));
        Ok(())
    }

    #[test]
    fn only_public_addresses_are_reachable() {
        for private in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.100.100.100",
            "0.0.0.0",
            "198.18.0.1",
            "224.0.0.1",
            "255.255.255.255",
            "::1",
            "::",
            "fe80::1",
            "fc00::1",
            "fd00:ec2::254",
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
            "64:ff9b::a9fe:a9fe",
            "2002:7f00:1::1",
            "2001::1",
            "2001:db8::1",
            "ff02::1",
            "100::1",
        ] {
            assert!(!is_public(private.parse().unwrap()), "{private}");
        }
        for public in [
            "1.1.1.1",
            "93.184.215.14",
            "2606:4700:4700::1111",
            "64:ff9b::101:101",
        ] {
            assert!(is_public(public.parse().unwrap()), "{public}");
        }
        for url in [
            "http://example.com/hook",
            "https://127.0.0.1/hook",
            "https://[::1]/",
            "https://localhost/",
            "https://user:pw@example.com/",
            "ftp://example.com/",
            "https://169.254.169.254/latest",
        ] {
            assert!(check_url(url, false).is_err(), "{url}");
        }
        assert!(check_url("https://example.com/hook", false).is_ok());
    }
}
