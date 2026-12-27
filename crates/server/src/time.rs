// SPDX-License-Identifier: AGPL-3.0-only
//! The hours API (PRD §16): one total under the published policy, plus evidence on request. Shadow policy figures
//! go only to the member who owns them, in their own analytics, and never to an app.

use crate::AppState;
use crate::auth::{Caller, Credential};
use crate::error::{Problem, Result};
use crate::reconcile;
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, SecondsFormat, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgExecutor, Row};
use std::collections::BTreeMap;
use tandem_engine::{Policy, Reason, Run, Span, Status};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

pub(crate) const MAX_WINDOW_MS: i64 = 400 * 86_400_000;
const MEASUREMENT_DAYS: i64 = 90;

#[derive(Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct Window {
    /// RFC 3339, included.
    pub from: DateTime<Utc>,
    /// RFC 3339, excluded.
    pub to: DateTime<Utc>,
}

impl Window {
    pub fn span(&self) -> Result<Span> {
        let span = Span::new(self.from.timestamp_millis(), self.to.timestamp_millis());
        if span.is_empty() || span.len() > MAX_WINDOW_MS {
            return Err(Problem::bad_request(
                "`to` must be after `from`, at most 400 days later.",
            ));
        }
        Ok(span)
    }
}

#[derive(Serialize, Deserialize, ToSchema, Clone)]
pub struct TimeResult {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Uuid>,
    pub from: String,
    pub to: String,
    /// Null when there are no usable records. Zero is a real zero.
    pub total_seconds: Option<i64>,
    /// The same figure before it is floored, in milliseconds. Seconds are a display value: two halves of a
    /// range can each round down and sum to one second less than the whole, and milliseconds cannot. Add these.
    pub total_milliseconds: i64,
    pub metric_definition: String,
    pub policy_id: String,
    pub policy_digest: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub estimator_version: Option<String>,
    /// Account-wide input identity of this frozen revision, not a retained event archive or the latest intake.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_digest: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_cutoff_ms: Option<i64>,
    pub revision: String,
    /// supported, limited, inconsistent or unavailable. Coverage, never a verdict about a person.
    pub status: String,
    /// New activity is waiting to be processed.
    pub provisional: bool,
    pub as_of: String,
}

/// The published ledger a member's reads come from.
pub struct Current {
    pub policy_id: String,
    pub policy_digest: String,
    pub revision: i64,
    pub estimator_version: String,
    pub input_digest: Option<String>,
    pub input_cutoff_ms: i64,
    pub as_of: DateTime<Utc>,
    pub detail: Value,
}

impl Current {
    pub fn evidence(&self, project: Uuid) -> (Status, Vec<Reason>) {
        let entry = &self.detail["projects"][project.to_string()];
        let status = serde_json::from_value(entry["status"].clone()).unwrap_or(Status::Unavailable);
        (
            status,
            serde_json::from_value(entry["reasons"].clone()).unwrap_or_default(),
        )
    }

    pub fn runs(&self) -> Vec<Run> {
        Vec::<Run>::deserialize(&self.detail["runs"]).unwrap_or_default()
    }
}

pub(crate) fn internal(error: anyhow::Error) -> Problem {
    tracing::error!(%error, "ledger error");
    Problem::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "unavailable",
        "Try again shortly.",
    )
}

// Keep the revision, spans and queue status on the same snapshot. A concurrent
// publisher can prune unpinned revisions immediately. Finish before logging access
// or computing derived views so a read never needs a second pool connection.
pub(crate) async fn snapshot(
    state: &AppState,
    user: Uuid,
) -> Result<(sqlx::Transaction<'static, sqlx::Postgres>, Current)> {
    snapshot_for(state, user, &state.config.policy.id, None).await
}

async fn snapshot_for(
    state: &AppState,
    user: Uuid,
    policy: &str,
    revision: Option<i64>,
) -> Result<(sqlx::Transaction<'static, sqlx::Postgres>, Current)> {
    prepare(state, user, revision).await?;
    let mut tx = state.db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let ledger = read_ledger(&mut *tx, user, policy, revision).await?;
    Ok((tx, ledger))
}

/// Finish any writes before taking a short, consistent read snapshot.
pub(crate) async fn prepare(state: &AppState, user: Uuid, revision: Option<i64>) -> Result<()> {
    reconcile::ensure_ledger(state, user)
        .await
        .map_err(internal)?;
    // A pinned revision is read as it was.
    if state.config.recompute_on_read && revision.is_none() {
        reconcile::catch_up(state, user).await.map_err(internal)?;
    } else if revision.is_none() {
        reconcile::hurry(state, user).await?;
    }
    Ok(())
}

/// A request for an existing pin already holds the grant lock and a connection.
pub(crate) async fn read_ledger(
    db: impl PgExecutor<'_>,
    user: Uuid,
    policy: &str,
    revision: Option<i64>,
) -> Result<Current> {
    let row = sqlx::query(
        "SELECT l.policy_id, l.policy_digest, l.revision, l.detail, l.engine_version, l.input_digest, l.cutoff_ms, coalesce(c.as_of, l.created_at) AS as_of
         FROM ledgers l LEFT JOIN current_ledgers c ON (c.user_id, c.policy_id, c.revision) = (l.user_id, l.policy_id, l.revision)
         WHERE l.user_id = $1 AND l.policy_id = $2 AND l.revision = coalesce($3,
             (SELECT revision FROM current_ledgers WHERE user_id = $1 AND policy_id = $2))",
    )
    .bind(user)
    .bind(policy)
    .bind(revision)
    .fetch_optional(db)
    .await?
    .ok_or_else(Problem::not_found)?;
    Ok(Current {
        policy_id: row.get("policy_id"),
        policy_digest: row.get("policy_digest"),
        revision: row.get("revision"),
        estimator_version: row.get("engine_version"),
        input_digest: row.get("input_digest"),
        input_cutoff_ms: row.get("cutoff_ms"),
        as_of: row.get("as_of"),
        detail: row.get("detail"),
    })
}

/// Credited milliseconds per kind inside the window, for one project or all the listed ones.
pub async fn credit(
    db: &mut PgConnection,
    user: Uuid,
    ledger: &Current,
    projects: Option<&[Uuid]>,
    window: Span,
) -> Result<BTreeMap<String, i64>> {
    let rows = sqlx::query(
        "SELECT kind, sum(credit_ms(span, weight_ppm, int8range($5, $6)))::bigint AS ms
         FROM credit_spans WHERE user_id = $1 AND policy_id = $2 AND revision = $3
           AND ($4::uuid[] IS NULL OR project_id = ANY($4)) AND span && int8range($5, $6)
         GROUP BY kind",
    )
    .bind(user)
    .bind(&ledger.policy_id)
    .bind(ledger.revision)
    .bind(projects)
    .bind(window.start)
    .bind(window.end)
    .fetch_all(&mut *db)
    .await?;
    Ok(rows.iter().map(|r| (r.get("kind"), r.get("ms"))).collect())
}

/// One credited stretch of one revision, clipped to the range it was read with.
#[derive(Serialize, ToSchema, Clone, Debug, PartialEq, Eq)]
pub struct Interval {
    pub project_id: Uuid,
    /// RFC 3339, included.
    pub start: String,
    /// RFC 3339, excluded.
    pub end: String,
    /// direct or inferred.
    pub kind: String,
    pub reason: String,
    /// Seconds counted, which is less than the interval is long when only part of it counts.
    pub seconds: i64,
    /// Exact credited share after clipping at the original weight origin. Add these before rounding.
    pub credited_ms: i64,
    /// The share of the interval that counts, in parts per million.
    pub weight_ppm: i32,
}

/// The credited intervals of `ledger` inside `window`, in an order that only depends on the ledger: earliest first,
/// then project, kind and reason. A sample drawn from this list is the same sample every time.
pub async fn intervals(
    db: impl PgExecutor<'_>,
    user: Uuid,
    ledger: &Current,
    project: Option<Uuid>,
    window: Span,
    precise: bool,
) -> Result<Vec<Interval>> {
    let rows = sqlx::query(
        "SELECT project_id, lower(span * int8range($5, $6)) AS a, upper(span * int8range($5, $6)) AS b, kind, reason,
           weight_ppm, credit_ms(span, weight_ppm, int8range($5, $6)) AS ms
         FROM credit_spans WHERE user_id = $1 AND policy_id = $2 AND revision = $3
           AND ($4::uuid IS NULL OR project_id = $4) AND span && int8range($5, $6)
         ORDER BY a, project_id, kind, reason",
    )
    .bind(user)
    .bind(&ledger.policy_id)
    .bind(ledger.revision)
    .bind(project)
    .bind(window.start)
    .bind(window.end)
    .fetch_all(db)
    .await?;
    Ok(rows
        .iter()
        .map(|r| Interval {
            project_id: r.get("project_id"),
            start: interval_time(r.get("a"), precise),
            end: interval_time(r.get("b"), precise),
            kind: r.get("kind"),
            reason: r.get("reason"),
            seconds: r.get::<i64, _>("ms") / 1000,
            credited_ms: r.get("ms"),
            weight_ppm: r.get("weight_ppm"),
        })
        .collect())
}

async fn provisional(db: impl PgExecutor<'_>, user: Uuid) -> Result<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM dirty_users WHERE user_id = $1)")
            .bind(user)
            .fetch_one(db)
            .await?,
    )
}

pub(crate) fn rfc3339(ms: i64) -> String {
    interval_time(ms, false)
}

pub(crate) fn interval_time(ms: i64, precise: bool) -> String {
    let precision = if precise {
        SecondsFormat::AutoSi
    } else {
        SecondsFormat::Secs
    };
    Utc.timestamp_millis_opt(ms)
        .single()
        .map(|t| t.to_rfc3339_opts(precision, true))
        .unwrap_or_default()
}

/// The worst status wins when several projects are summed.
fn worst(statuses: impl Iterator<Item = Status>) -> Status {
    statuses
        .max_by_key(|s| crate::retention::rank(*s))
        .unwrap_or(Status::Unavailable)
}

pub async fn time_result(
    db: &mut PgConnection,
    user: Uuid,
    project: Option<Uuid>,
    visible: &[Uuid],
    window: Span,
    ledger: &Current,
) -> Result<TimeResult> {
    let projects: Vec<Uuid> = match project {
        Some(p) => vec![p],
        None => visible.to_vec(),
    };
    check_boundary(&mut *db, &ledger.policy_id, window).await?;
    let status = worst(projects.iter().map(|p| ledger.evidence(*p).0));
    let ms: i64 = credit(db, user, ledger, Some(&projects), window)
        .await?
        .values()
        .sum();
    let status_text = serde_json::to_value(status)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default();
    Ok(TimeResult {
        project_id: project,
        from: rfc3339(window.start),
        to: rfc3339(window.end),
        total_seconds: (status != Status::Unavailable).then_some(ms / 1000),
        total_milliseconds: ms,
        metric_definition: ledger.detail["metric_definition"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        policy_id: ledger.policy_id.clone(),
        policy_digest: ledger.policy_digest.clone(),
        estimator_version: Some(ledger.estimator_version.clone()),
        input_digest: ledger.input_digest.clone(),
        input_cutoff_ms: ledger.input_digest.as_ref().map(|_| ledger.input_cutoff_ms),
        revision: format!("rev_{}", ledger.revision),
        status: status_text,
        provisional: provisional(&mut *db, user).await?,
        as_of: ledger.as_of.to_rfc3339_opts(SecondsFormat::Secs, true),
    })
}

/// The member's projects the caller is allowed to see.
pub async fn visible_projects(state: &AppState, caller: &Caller, user: Uuid) -> Result<Vec<Uuid>> {
    let all: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM projects WHERE user_id = $1")
        .bind(user)
        .fetch_all(&state.db)
        .await?;
    Ok(all.into_iter().filter(|p| caller.sees(*p)).collect())
}

pub async fn owned_project(
    state: &AppState,
    caller: &Caller,
    user: Uuid,
    project: Uuid,
) -> Result<()> {
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM projects WHERE id = $1 AND user_id = $2)")
            .bind(project)
            .bind(user)
            .fetch_one(&state.db)
            .await?;
    if !exists || !caller.sees(project) {
        return Err(Problem::not_found());
    }
    Ok(())
}

/// Records that an app read something of the member's. Only app reads are logged: the member's own reads aren't.
/// The app's name is stored with the entry, so the log still names the app after its grant or app is removed.
pub async fn log_access(
    state: &AppState,
    caller: &Caller,
    action: &str,
    project: Option<Uuid>,
) -> Result<()> {
    if let Some(grant) = caller.grant() {
        sqlx::query(
            "INSERT INTO access_log (user_id, grant_id, app_name, action, project_id)
             VALUES ($1, $2, (SELECT a.name FROM grants g JOIN oauth_apps a ON a.id = g.app_id WHERE g.id = $2), $3, $4)",
        )
        .bind(caller.user)
        .bind(grant)
        .bind(action)
        .bind(project)
        .execute(&state.db)
        .await?;
    }
    Ok(())
}

#[utoipa::path(get, path = "/api/v1/projects/{id}/time", tag = "hours", params(("id" = Uuid, Path), Window),
    responses((status = 200, body = TimeResult)), security(("session" = []), ("oauth" = ["time:read"])))]
pub async fn project_time(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
    Query(window): Query<Window>,
) -> Result<Json<TimeResult>> {
    let user = caller.reader("time:read")?;
    owned_project(&state, &caller, user, id).await?;
    let (mut tx, ledger) = snapshot(&state, user).await?;
    let result = time_result(&mut tx, user, Some(id), &[id], window.span()?, &ledger).await?;
    tx.commit().await?;
    log_access(&state, &caller, "time.read", Some(id)).await?;
    Ok(Json(result))
}

#[utoipa::path(get, path = "/api/v1/time", tag = "hours", params(Window),
    responses((status = 200, body = TimeResult)), security(("session" = []), ("oauth" = ["time:read"])))]
pub async fn all_time(
    State(state): State<AppState>,
    caller: Caller,
    Query(window): Query<Window>,
) -> Result<Json<TimeResult>> {
    let user = caller.reader("time:read")?;
    let visible = visible_projects(&state, &caller, user).await?;
    let (mut tx, ledger) = snapshot(&state, user).await?;
    let result = time_result(&mut tx, user, None, &visible, window.span()?, &ledger).await?;
    tx.commit().await?;
    log_access(&state, &caller, "time.read", None).await?;
    Ok(Json(result))
}

#[derive(Serialize, Clone, ToSchema)]
pub struct Day {
    /// UTC date.
    pub date: String,
    pub project_id: Uuid,
    pub total_seconds: i64,
    /// The day before it is floored. A day is one clip of the ledger, not a second rounding decision.
    pub total_milliseconds: i64,
    pub direct_seconds: i64,
    pub inferred_seconds: i64,
}

#[derive(Serialize, ToSchema)]
pub struct Days {
    pub policy_id: String,
    pub policy_digest: String,
    pub metric_definition: String,
    pub revision: String,
    /// The worst status among the projects the days cover. Coverage, never a verdict about a person.
    pub status: String,
    /// New activity is waiting to be processed.
    pub provisional: bool,
    /// When the revision these days were read from was computed.
    pub as_of: String,
    /// Exact total across the window before flooring; add these instead of summing the floored days.
    pub total_milliseconds: i64,
    pub days: Vec<Day>,
}

/// Per UTC day and project. Each day is floored on its own, so days can add up to a few seconds less than the total.
pub async fn daily(
    db: &mut PgConnection,
    user: Uuid,
    ledger: &Current,
    projects: &[Uuid],
    window: Span,
) -> Result<Vec<Day>> {
    check_boundary(&mut *db, &ledger.policy_id, window).await?;
    let rows = sqlx::query(
        "WITH days AS (SELECT d AS day FROM generate_series($5 / 86400000, ($6 - 1) / 86400000) AS d),
         parts AS (
           SELECT days.day, s.project_id, s.kind,
             credit_ms(s.span, s.weight_ppm, int8range(greatest(days.day * 86400000, $5), least((days.day + 1) * 86400000, $6))) AS ms
           FROM days JOIN credit_spans s ON s.span && int8range(greatest(days.day * 86400000, $5), least((days.day + 1) * 86400000, $6))
           WHERE s.user_id = $1 AND s.policy_id = $2 AND s.revision = $3 AND s.project_id = ANY($4))
         SELECT day, project_id,
           sum(ms)::bigint AS total,
           coalesce(sum(ms) FILTER (WHERE kind = 'direct'), 0)::bigint AS direct,
           coalesce(sum(ms) FILTER (WHERE kind = 'inferred'), 0)::bigint AS inferred
         FROM parts GROUP BY day, project_id ORDER BY day, project_id",
    )
    .bind(user)
    .bind(&ledger.policy_id)
    .bind(ledger.revision)
    .bind(projects)
    .bind(window.start)
    .bind(window.end)
    .fetch_all(&mut *db)
    .await?;
    Ok(rows
        .iter()
        .map(|r| Day {
            date: rfc3339(r.get::<i64, _>("day") * 86_400_000)[..10].to_owned(),
            project_id: r.get("project_id"),
            total_seconds: r.get::<i64, _>("total") / 1000,
            total_milliseconds: r.get::<i64, _>("total"),
            direct_seconds: r.get::<i64, _>("direct") / 1000,
            inferred_seconds: r.get::<i64, _>("inferred") / 1000,
        })
        .collect())
}

#[utoipa::path(get, path = "/api/v1/projects/{id}/days", tag = "hours", params(("id" = Uuid, Path), Window),
    responses((status = 200, body = Days)), security(("session" = []), ("oauth" = ["time:read"])))]
pub async fn project_days(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
    Query(window): Query<Window>,
) -> Result<Json<Days>> {
    let user = caller.reader("time:read")?;
    owned_project(&state, &caller, user, id).await?;
    let (mut tx, ledger) = snapshot(&state, user).await?;
    let days = daily(&mut tx, user, &ledger, &[id], window.span()?).await?;
    let result = days_envelope(&mut tx, user, &ledger, &[id], &days).await?;
    tx.commit().await?;
    log_access(&state, &caller, "days.read", Some(id)).await?;
    Ok(Json(result))
}

/// Wraps one read's days with the same identity fields a time response carries, so `metric_definition` and
/// `policy_digest` name the unit of every number in the page.
async fn days_envelope(
    db: &mut PgConnection,
    user: Uuid,
    ledger: &Current,
    projects: &[Uuid],
    days: &[Day],
) -> Result<Days> {
    let status = worst(projects.iter().map(|p| ledger.evidence(*p).0));
    Ok(Days {
        metric_definition: ledger.detail["metric_definition"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        status: serde_json::to_value(status)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default(),
        provisional: provisional(&mut *db, user).await?,
        as_of: ledger.as_of.to_rfc3339_opts(SecondsFormat::Secs, true),
        total_milliseconds: days.iter().map(|d| d.total_milliseconds).sum(),
        policy_id: ledger.policy_id.clone(),
        policy_digest: ledger.policy_digest.clone(),
        revision: format!("rev_{}", ledger.revision),
        days: days.to_vec(),
    })
}

/// Refuses a range that straddles an approved change of metric definition (PRD v4 7.1, acceptance M46).
///
/// `policy_epochs` is empty on a fresh database and the published policy has one open-ended definition, so this
/// answers nothing today. A row is what makes a boundary real, and it is the only way a range can start refusing
/// instead of silently adding two different units of time together.
pub async fn check_metric_boundary(state: &AppState, policy_id: &str, window: Span) -> Result<()> {
    check_boundary(&state.db, policy_id, window).await
}

async fn check_boundary(db: impl PgExecutor<'_>, policy_id: &str, window: Span) -> Result<()> {
    let rows: Vec<(String, bool)> = sqlx::query_as(
        "SELECT DISTINCT metric_definition, aggregable FROM policy_epochs
         WHERE policy_id = $1 AND valid_from_ms < $2 AND coalesce(valid_to_ms, 9223372036854775807) > $3",
    )
    .bind(policy_id)
    .bind(window.end)
    .bind(window.start)
    .fetch_all(db)
    .await?;
    let mut names: Vec<String> = rows.iter().map(|(name, _)| name.clone()).collect();
    names.sort();
    names.dedup();
    if names.len() < 2 {
        return Ok(());
    }
    // An explicit negotiation is the only thing that lets a sum cross a boundary, and it has to cover every
    // definition the range touches.
    if rows.iter().all(|(_, aggregable)| *aggregable) {
        return Ok(());
    }
    Err(Problem::metric_boundary(format!(
        "{} and {} measure different things, so this range has one number neither. Query each side on its own.",
        names[0], names[1]
    )))
}

/// The member's own overview: every project, day by day.
#[utoipa::path(get, path = "/api/v1/days", tag = "hours", params(Window),
    responses((status = 200, body = Days)), security(("session" = []), ("oauth" = ["time:read"])))]
pub async fn all_days(
    State(state): State<AppState>,
    caller: Caller,
    Query(window): Query<Window>,
) -> Result<Json<Days>> {
    let user = caller.reader("time:read")?;
    let visible = visible_projects(&state, &caller, user).await?;
    let (mut tx, ledger) = snapshot(&state, user).await?;
    let days = daily(&mut tx, user, &ledger, &visible, window.span()?).await?;
    let result = days_envelope(&mut tx, user, &ledger, &visible, &days).await?;
    tx.commit().await?;
    log_access(&state, &caller, "days.read", None).await?;
    Ok(Json(result))
}

#[derive(Serialize, ToSchema)]
pub struct ReasonCount {
    pub code: String,
    pub explanation: String,
    pub seconds: i64,
    /// The same amount before it is floored. Each reason is floored on its own, so adding these, unlike adding
    /// `seconds`, gives back `total_milliseconds`.
    pub milliseconds: i64,
}

#[derive(Serialize, ToSchema)]
pub struct Evidence {
    pub status: String,
    /// Which definition produced these seconds, so an evidence view cannot be read as a different metric.
    pub metric_definition: String,
    /// Every credited millisecond in the window, before any reason was floored on its own.
    pub total_milliseconds: i64,
    pub policy_digest: String,
    /// New activity is waiting to be processed.
    pub provisional: bool,
    /// At most three, the most important first.
    pub reasons: Vec<ReasonCount>,
    /// Where the credited seconds in the window came from.
    pub credit: Vec<ReasonCount>,
    pub sources: Vec<String>,
    /// Whether the detailed records behind this window are still present (`available`) or were removed by
    /// retention (`expired`). Read from the current boundary, so a pinned revision reports today's expiry.
    pub source_availability: String,
    /// The frozen revision this evidence was read from, unchanged by later retention.
    pub revision: String,
    pub policy_id: String,
    pub from: String,
    pub to: String,
    /// When the revision this evidence was read from was computed, from its stored cutoff.
    pub evaluated_at: String,
    /// When the revision itself was computed. The evidence may be read later, but the numbers refer to this moment.
    pub as_of: String,
}

pub(crate) async fn evidence_for(
    db: &mut PgConnection,
    user: Uuid,
    ledger: &Current,
    project: Uuid,
    window: Span,
) -> Result<Evidence> {
    // Evidence is a sum over the window too, so it refuses a range holding two units of time rather than
    // describing each reason in a unit that means neither.
    check_boundary(&mut *db, &ledger.policy_id, window).await?;
    let (status, reasons) = ledger.evidence(project);
    let rows = sqlx::query(
        "SELECT reason, sum(credit_ms(span, weight_ppm, int8range($5, $6)))::bigint AS ms
         FROM credit_spans WHERE user_id = $1 AND policy_id = $2 AND revision = $3 AND project_id = $4 AND span && int8range($5, $6)
         GROUP BY reason ORDER BY ms DESC",
    )
    .bind(user)
    .bind(&ledger.policy_id)
    .bind(ledger.revision)
    .bind(project)
    .bind(window.start)
    .bind(window.end)
    .fetch_all(&mut *db)
    .await?;
    let described = |code: String, ms: i64| {
        let reason: Option<Reason> = serde_json::from_value(Value::String(code.clone())).ok();
        ReasonCount {
            explanation: reason.map_or_else(String::new, |r| r.explain().to_owned()),
            code,
            seconds: ms / 1000,
            milliseconds: ms,
        }
    };
    let credited_ms: i64 = rows.iter().map(|r| r.get::<i64, _>("ms")).sum();
    // A pinned revision's detail predates any later retention, so expiry must be read from the current
    // boundary in `retention`, not only from that immutable detail. The ledger's own boundary is kept as
    // a floor for revisions read before `retention` was ever updated.
    let frozen_in_ledger = ledger.detail["frozen_before_ms"].as_i64().unwrap_or(0);
    let frozen_now: i64 =
        sqlx::query_scalar("SELECT frozen_before_ms FROM retention WHERE user_id = $1")
            .bind(user)
            .fetch_optional(&mut *db)
            .await?
            .unwrap_or(0);
    let expired = window.start < frozen_in_ledger.max(frozen_now);
    let reasons = expired
        .then_some(Reason::RetentionExpired)
        .into_iter()
        .chain(reasons);
    let sources: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT source_id FROM events WHERE user_id = $1 AND project_id = $2 AND occurred_at_ms >= $3 AND occurred_at_ms < $4 ORDER BY 1",
    )
    .bind(user)
    .bind(project)
    .bind(window.start)
    .bind(window.end)
    .fetch_all(&mut *db)
    .await?;
    Ok(Evidence {
        status: serde_json::to_value(status)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default(),
        metric_definition: ledger.detail["metric_definition"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        policy_digest: ledger.policy_digest.clone(),
        total_milliseconds: credited_ms,
        provisional: provisional(&mut *db, user).await?,
        reasons: reasons
            .take(3)
            .map(|r| described(r.code().to_owned(), 0))
            .collect(),
        credit: rows
            .iter()
            .map(|r| described(r.get("reason"), r.get::<i64, _>("ms")))
            .collect(),
        sources,
        source_availability: if expired { "expired" } else { "available" }.to_owned(),
        revision: format!("rev_{}", ledger.revision),
        policy_id: ledger.policy_id.clone(),
        from: rfc3339(window.start),
        to: rfc3339(window.end),
        evaluated_at: rfc3339(ledger.input_cutoff_ms),
        as_of: ledger.as_of.to_rfc3339_opts(SecondsFormat::Secs, true),
    })
}

#[utoipa::path(get, path = "/api/v1/projects/{id}/evidence", tag = "evidence", params(("id" = Uuid, Path), Window),
    responses((status = 200, body = Evidence)), security(("session" = []), ("oauth" = ["evidence:read"])))]
pub async fn project_evidence(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
    Query(window): Query<Window>,
) -> Result<Json<Evidence>> {
    let user = caller.reader("evidence:read")?;
    owned_project(&state, &caller, user, id).await?;
    let (mut tx, ledger) = snapshot(&state, user).await?;
    let result = evidence_for(&mut tx, user, &ledger, id, window.span()?).await?;
    tx.commit().await?;
    log_access(&state, &caller, "evidence.read", Some(id)).await?;
    Ok(Json(result))
}

#[derive(Serialize, ToSchema)]
pub struct HarnessRuntime {
    pub harness: String,
    pub model: Option<String>,
    pub runs: usize,
    pub seconds: i64,
}

#[derive(Serialize, ToSchema)]
pub struct Proposal {
    pub policy_id: String,
    pub approval: String,
    pub total_seconds: i64,
    pub delegated_seconds: i64,
    /// Legacy policies only. Automatic delegation never queues a review.
    pub pending_runs: usize,
}

#[derive(Serialize, ToSchema)]
pub struct Analytics {
    /// Agent execution, overlapping runs counted once. It overlaps your time; never add the two.
    pub agent_wall_seconds: i64,
    /// Your counted time while an agent was also running on the project.
    pub alongside_agent_seconds: i64,
    pub harnesses: Vec<HarnessRuntime>,
    /// What the proposed delegation policy would count. Only you see it; programs never get it until approved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proposal: Option<Proposal>,
}

#[utoipa::path(get, path = "/api/v1/projects/{id}/analytics", tag = "evidence", params(("id" = Uuid, Path), Window),
    responses((status = 200, body = Analytics)), security(("session" = []), ("oauth" = ["analytics:read"])))]
pub async fn project_analytics(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
    Query(window): Query<Window>,
) -> Result<Json<Analytics>> {
    let user = caller.reader("analytics:read")?;
    owned_project(&state, &caller, user, id).await?;
    let window = window.span()?;
    let (mut tx, ledger) = snapshot(&state, user).await?;
    let wall: Vec<Span> =
        serde_json::from_value(ledger.detail["agent_wall"][id.to_string()].clone())
            .unwrap_or_default();
    let wall_ms: i64 = wall
        .iter()
        .filter_map(|s| s.clip(window))
        .map(|s| s.len())
        .sum();
    let alongside: i64 = sqlx::query_scalar(
        "SELECT coalesce(sum(credit_ms(s.span, s.weight_ppm, w.span)), 0)::bigint
         FROM credit_spans s JOIN (SELECT int8range(a, b) * int8range($5, $6) AS span FROM unnest($7::bigint[], $8::bigint[]) AS t(a, b)) w
           ON s.span && w.span
         WHERE s.user_id = $1 AND s.policy_id = $2 AND s.revision = $3 AND s.project_id = $4 AND s.kind IN ('direct', 'inferred')",
    )
    .bind(user)
    .bind(&ledger.policy_id)
    .bind(ledger.revision)
    .bind(id)
    .bind(window.start)
    .bind(window.end)
    .bind(wall.iter().map(|s| s.start).collect::<Vec<_>>())
    .bind(wall.iter().map(|s| s.end).collect::<Vec<_>>())
    .fetch_one(&mut *tx)
    .await?;
    let runs = ledger.runs();
    let proposal = if !matches!(caller.credential, Credential::Session) {
        tx.commit().await?;
        None
    } else if matches!(ledger.policy_id.as_str(), "strict-v4" | "strict-v5") {
        Some(crate::delegation::proposal(tx, user, &ledger, &runs, id, window).await?)
    } else {
        let shadow = Policy::diminishing();
        let ledger = read_ledger(&mut *tx, user, &shadow.id, None).await?;
        let kinds = credit(&mut tx, user, &ledger, Some(&[id]), window).await?;
        tx.commit().await?;
        let findings: Vec<tandem_engine::Finding> =
            serde_json::from_value(ledger.detail["findings"].clone()).unwrap_or_default();
        Some(Proposal {
            policy_id: shadow.id,
            approval: "shadow".to_owned(),
            total_seconds: kinds.values().sum::<i64>() / 1000,
            delegated_seconds: kinds.get("delegation_allowance").copied().unwrap_or(0) / 1000,
            pending_runs: findings
                .iter()
                .filter(|f| {
                    f.reason == Reason::TaskPendingEval
                        && f.project == Some(id)
                        && f.span.is_some_and(|s| s.clip(window).is_some())
                })
                .count(),
        })
    };
    let mut harnesses: BTreeMap<(String, Option<String>), (usize, i64)> = BTreeMap::new();
    for run in runs.iter().filter(|r| r.project == id) {
        let ms: i64 = run
            .active
            .iter()
            .filter_map(|s| s.clip(window))
            .map(|s| s.len())
            .sum();
        if ms > 0 {
            let entry = harnesses
                .entry((run.harness.clone(), run.model.clone()))
                .or_default();
            entry.0 += 1;
            entry.1 += ms;
        }
    }
    log_access(&state, &caller, "analytics.read", Some(id)).await?;
    Ok(Json(Analytics {
        agent_wall_seconds: wall_ms / 1000,
        alongside_agent_seconds: alongside / 1000,
        harnesses: harnesses
            .into_iter()
            .map(|((harness, model), (runs, ms))| HarnessRuntime {
                harness,
                model,
                runs,
                seconds: ms / 1000,
            })
            .collect(),
        proposal,
    }))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct MeasurementRequest {
    pub project_id: Uuid,
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    /// Refuse to pin if the figure has changed since you read it.
    pub expected_revision: Option<String>,
}

#[derive(Serialize, Deserialize, ToSchema)]
pub struct Measurement {
    pub id: Uuid,
    pub expires_at: String,
    /// Exact inclusive start of the stored pin, in Unix milliseconds.
    pub from_ms: i64,
    /// Exact exclusive end of the stored pin, in Unix milliseconds.
    pub to_ms: i64,
    /// A newer revision of the ledger exists. This record keeps the figure it pinned.
    pub superseded: bool,
    #[serde(flatten)]
    pub result: TimeResult,
}

#[derive(Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct MeasurementPage {
    pub before: Option<Uuid>,
    /// 1 to 100. Defaults to 50.
    pub limit: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct MeasurementHistory {
    pub measurements: Vec<Measurement>,
    pub next: Option<Uuid>,
}

#[utoipa::path(get, path = "/api/v1/measurements", tag = "measurements", params(MeasurementPage),
    responses((status = 200, body = MeasurementHistory)), security(("session" = [])))]
pub async fn list_measurements(
    State(state): State<AppState>,
    caller: Caller,
    Query(page): Query<MeasurementPage>,
) -> Result<Json<MeasurementHistory>> {
    let user = caller.member()?;
    let limit = page.limit.unwrap_or(50);
    if !(1..=100).contains(&limit) {
        return Err(Problem::bad_request("limit is 1 to 100."));
    }
    let before: Option<DateTime<Utc>> = if let Some(id) = page.before {
        Some(sqlx::query_scalar("SELECT created_at FROM measurements WHERE id = $1 AND user_id = $2 AND expires_at > now()")
            .bind(id).bind(user).fetch_optional(&state.db).await?.ok_or_else(Problem::not_found)?)
    } else {
        None
    };
    let mut rows = sqlx::query(
        "SELECT m.id, m.response, m.expires_at, m.from_ms, m.to_ms, m.revision < c.revision AS superseded
         FROM measurements m LEFT JOIN current_ledgers c ON c.user_id = m.user_id AND c.policy_id = m.policy_id
         WHERE m.user_id = $1 AND m.expires_at > now()
           AND ($2::timestamptz IS NULL OR (m.created_at, m.id) < ($2, $3::uuid))
         ORDER BY m.created_at DESC, m.id DESC LIMIT $4")
        .bind(user).bind(before).bind(page.before).bind(limit + 1).fetch_all(&state.db).await?;
    let more = rows.len() > limit as usize;
    rows.truncate(limit as usize);
    let next = more.then(|| rows.last().expect("a nonempty page has a cursor").get("id"));
    let measurements = rows
        .iter()
        .map(|row| stored_measurement(row.get("id"), row))
        .collect::<Result<Vec<_>>>()?;
    Ok(Json(MeasurementHistory { measurements, next }))
}

/// Freeze a conservative lower bound for the one approved direct-time
/// question. The published project health badge remains separate. No
/// raw activity, covered duration, or reason is returned by this question.
async fn direct_support(
    db: &mut PgConnection,
    user: Uuid,
    project: Uuid,
    window: Span,
    ledger: &Current,
) -> Result<i64> {
    use tandem_engine::{Finding, share_ms, span::subtract, union};
    let Ok(findings) = Vec::<Finding>::deserialize(&ledger.detail["findings"]) else {
        return Ok(0);
    };
    let mut excluded = Vec::new();
    for f in findings {
        if f.project.is_some_and(|p| p != project) {
            continue;
        }
        if matches!(
            f.reason,
            Reason::ClockConflict
                | Reason::ConflictingEventPayload
                | Reason::SourceExpired
                | Reason::CrossProjectConflict
        ) {
            let Some(span) = f.span else { return Ok(0) };
            excluded.push(span);
        }
    }
    let excluded = union(excluded);
    // Resolve positive foreground evidence on the originating device.
    // An older focus outside the claim cannot qualify it. A loss of
    // coverage, change of boot/focus or activity elsewhere cuts support.
    let observed=sqlx::query(
        "SELECT device_id,project_id,occurred_at_ms AS at,event_type,
            envelope->>'boot_id' AS boot, envelope->>'actor' AS actor,
            envelope->>'actor_basis' AS basis, envelope#>>'{payload,focused}' AS focused,
            (envelope->>'duration_ms')::bigint AS duration
         FROM events WHERE user_id=$1 AND occurred_at_ms >= $2 AND occurred_at_ms < $3
           AND received_at <= $4 AND occurred_at_ms <= $5
           AND event_type IN ('focus.sample','human.activity.span','presence.change','human.prompt.submit','source.health')
         ORDER BY device_id,occurred_at_ms,(envelope->>'sequence')::numeric,event_id")
        .bind(user).bind(window.start).bind(window.end).bind(ledger.as_of).bind(ledger.input_cutoff_ms)
        .fetch_all(&mut *db).await?;
    let mut focus = None;
    let mut supported = Vec::new();
    // Finalize spans only up to the first subsequent barrier.
    let mut pending = Vec::<Span>::new();
    let mut close = |pending: &mut Vec<Span>, at: i64| {
        supported.extend(
            pending
                .drain(..)
                .filter_map(|s| s.clip(Span::new(window.start, at))),
        );
    };
    let mut device = None;
    for row in observed {
        let id: Uuid = row.get("device_id");
        let at: i64 = row.get("at");
        let boot: Option<String> = row.get("boot");
        if device != Some(id) {
            close(&mut pending, window.end);
            focus = None;
            device = Some(id);
        }
        let same = row.get::<Option<Uuid>, _>("project_id") == Some(project);
        let kind: &str = row.get("event_type");
        let positive = kind == "focus.sample"
            && same
            && row.get::<Option<&str>, _>("focused") == Some("true")
            && boot.is_some();
        if !same
            || matches!(kind, "presence.change" | "source.health")
            || (kind == "focus.sample" && !positive)
            || focus.as_ref().is_some_and(|(_, b)| b != &boot)
        {
            close(&mut pending, at);
            focus = None;
        }
        if positive {
            focus = Some((at, boot));
        } else if same
            && kind == "human.activity.span"
            && row.get::<Option<&str>, _>("actor") == Some("human")
            && row.get::<Option<&str>, _>("basis") == Some("observed_interaction")
            && let Some((since, _)) = focus.as_ref()
            && let Some(duration) = row.get::<Option<i64>, _>("duration")
        {
            let end = at
                .saturating_add(duration)
                .min(since.saturating_add(60_000));
            if end > at {
                pending.push(Span::new(at, end));
            }
        }
    }
    close(&mut pending, window.end);
    let allowed = union(supported)
        .into_iter()
        .flat_map(|s| subtract(s, &excluded))
        .collect::<Vec<_>>();
    if allowed.is_empty() {
        return Ok(0);
    }
    let credits:Vec<(i64,i64,i32)>=sqlx::query_as(
        "SELECT lower(span),upper(span),weight_ppm FROM credit_spans WHERE user_id=$1
         AND policy_id=$2 AND revision=$3 AND project_id=$4 AND kind='direct' AND span && int8range($5,$6)")
        .bind(user).bind(&ledger.policy_id).bind(ledger.revision).bind(project)
        .bind(window.start).bind(window.end).fetch_all(db).await?;
    let mut total = 0;
    for (a, b, weight) in credits {
        let i = allowed.partition_point(|s| s.end <= a);
        for s in allowed[i..].iter().take_while(|s| s.start < b) {
            total += share_ms(Span::new(a, b), weight as u32, *s);
        }
    }
    Ok(total)
}

#[utoipa::path(post, path = "/api/v1/measurements", tag = "measurements", request_body = MeasurementRequest,
    responses((status = 201, body = Measurement)), security(("session" = []), ("oauth" = ["measurements:create"])))]
pub async fn create_measurement(
    State(state): State<AppState>,
    caller: Caller,
    headers: HeaderMap,
    Json(request): Json<MeasurementRequest>,
) -> Result<(StatusCode, Json<Measurement>)> {
    let user = caller.reader("measurements:create")?;
    caller.reader("time:read")?;
    owned_project(&state, &caller, user, request.project_id).await?;
    let window = Window {
        from: request.from,
        to: request.to,
    }
    .span()?;
    let key = headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    if key.as_ref().is_some_and(|k| k.is_empty() || k.len() > 200) {
        return Err(Problem::bad_request(
            "An Idempotency-Key is 1 to 200 characters.",
        ));
    }
    let request_digest = Sha256::digest(
        json!([
            request.project_id,
            window.start,
            window.end,
            request.expected_revision
        ])
        .to_string(),
    )
    .to_vec();
    if let Some(key) = &key {
        let existing = sqlx::query(
            "SELECT id, request_digest FROM measurements WHERE user_id = $1 AND grant_id IS NOT DISTINCT FROM $2 AND idempotency_key = $3",
        )
        .bind(user)
        .bind(caller.grant())
        .bind(key)
        .fetch_optional(&state.db)
        .await?;
        if let Some(row) = existing {
            if row.get::<Vec<u8>, _>("request_digest") != request_digest {
                return Err(Problem::conflict(
                    "idempotency_mismatch",
                    "That key was used for a different request.",
                ));
            }
            // The same figure is handed over again, so it's a read like any other.
            log_access(
                &state,
                &caller,
                "measurement.create",
                Some(request.project_id),
            )
            .await?;
            return Ok((
                StatusCode::CREATED,
                Json(read_measurement(&state, &caller, user, row.get("id")).await?),
            ));
        }
    }
    // The pin and proof must commit in the same snapshot as the credit,
    // before a publisher can prune the previously current revision.
    prepare(&state, user, None).await?;
    let mut tx = state.db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *tx)
        .await?;
    let ledger = read_ledger(&mut *tx, user, &state.config.policy.id, None).await?;
    sqlx::query("SELECT revision FROM ledgers WHERE user_id=$1 AND policy_id=$2 AND revision=$3 FOR KEY SHARE")
        .bind(user).bind(&ledger.policy_id).bind(ledger.revision).fetch_one(&mut *tx).await?;
    let revision = format!("rev_{}", ledger.revision);
    if request
        .expected_revision
        .as_ref()
        .is_some_and(|r| *r != revision)
    {
        return Err(Problem::conflict(
            "revision_changed",
            format!("The figure is now at {revision}. Read it again before pinning."),
        ));
    }
    let result = time_result(
        &mut tx,
        user,
        Some(request.project_id),
        &[request.project_id],
        window,
        &ledger,
    )
    .await?;
    let support = if !state.config.scoped_review_pilot {
        None
    } else if result.provisional
        || !matches!(result.status.as_str(), "supported" | "limited")
        || result.total_milliseconds == 0
    {
        Some(0)
    } else {
        Some(direct_support(&mut tx, user, request.project_id, window, &ledger).await?)
    };
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO measurements (id, user_id, grant_id, project_id, from_ms, to_ms, policy_id, revision, response, idempotency_key, request_digest, expires_at, supported_direct_ms)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, now() + $12 * interval '1 day', $13)",
    )
    .bind(id)
    .bind(user)
    .bind(caller.grant())
    .bind(request.project_id)
    .bind(window.start)
    .bind(window.end)
    .bind(&ledger.policy_id)
    .bind(ledger.revision)
    .bind(serde_json::to_value(&result).expect("results serialize"))
    .bind(key)
    .bind(request_digest)
    .bind(MEASUREMENT_DAYS)
    .bind(support)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    log_access(
        &state,
        &caller,
        "measurement.create",
        Some(request.project_id),
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(read_measurement(&state, &caller, user, id).await?),
    ))
}

/// A measurement is visible to its member, and to the grant that created it.
async fn read_measurement(
    state: &AppState,
    caller: &Caller,
    user: Uuid,
    id: Uuid,
) -> Result<Measurement> {
    let row = sqlx::query(
        "SELECT m.response, m.expires_at, m.from_ms, m.to_ms, m.grant_id, m.project_id,
           m.revision < (SELECT revision FROM current_ledgers c WHERE c.user_id = m.user_id AND c.policy_id = m.policy_id) AS superseded
         FROM measurements m WHERE m.id = $1 AND m.user_id = $2 AND m.expires_at > now()",
    )
    .bind(id)
    .bind(user)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(Problem::not_found)?;
    let creator: Option<Uuid> = row.get("grant_id");
    if (caller.grant().is_some() && caller.grant() != creator)
        || !caller.sees(row.get("project_id"))
    {
        return Err(Problem::not_found());
    }
    stored_measurement(id, &row)
}

fn stored_measurement(id: Uuid, row: &sqlx::postgres::PgRow) -> Result<Measurement> {
    let result: TimeResult =
        serde_json::from_value(row.get("response")).map_err(|e| internal(e.into()))?;
    let expires: DateTime<Utc> = row.get("expires_at");
    Ok(Measurement {
        id,
        from_ms: row.get("from_ms"),
        to_ms: row.get("to_ms"),
        expires_at: expires.to_rfc3339_opts(SecondsFormat::Secs, true),
        superseded: row.get::<Option<bool>, _>("superseded").unwrap_or(false),
        result,
    })
}

#[utoipa::path(get, path = "/api/v1/measurements/{id}", tag = "measurements", params(("id" = Uuid, Path)),
    responses((status = 200, body = Measurement)), security(("session" = []), ("oauth" = ["time:read"])))]
pub async fn get_measurement(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
) -> Result<Json<Measurement>> {
    let user = caller.reader("time:read")?;
    let measurement = read_measurement(&state, &caller, user, id).await?;
    log_access(
        &state,
        &caller,
        "measurement.read",
        measurement.result.project_id,
    )
    .await?;
    Ok(Json(measurement))
}

#[utoipa::path(get, path = "/api/v1/measurements/{id}/evidence", tag = "measurements", params(("id" = Uuid, Path)),
    responses((status = 200, body = Evidence)), security(("session" = []), ("oauth" = ["evidence:read"])))]
pub async fn measurement_evidence(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
) -> Result<Json<Evidence>> {
    let user = caller.reader("evidence:read")?;
    let measurement = read_measurement(&state, &caller, user, id).await?;
    let project = measurement
        .result
        .project_id
        .ok_or_else(Problem::not_found)?;
    let window = Window {
        from: measurement
            .result
            .from
            .parse()
            .map_err(|_| Problem::not_found())?,
        to: measurement
            .result
            .to
            .parse()
            .map_err(|_| Problem::not_found())?,
    };
    let revision: i64 = measurement
        .result
        .revision
        .trim_start_matches("rev_")
        .parse()
        .map_err(|_| Problem::not_found())?;
    let (mut tx, ledger) =
        snapshot_for(&state, user, &measurement.result.policy_id, Some(revision)).await?;
    let result = evidence_for(&mut tx, user, &ledger, project, window.span()?).await?;
    tx.commit().await?;
    log_access(&state, &caller, "evidence.read", Some(project)).await?;
    Ok(Json(result))
}
