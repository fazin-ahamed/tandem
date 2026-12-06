// SPDX-License-Identifier: AGPL-3.0-only
//! Which app read what, and when (PRD P13). Only the member sees it, newest first. Each line names the app and the kind
//! of read, never the content: the log is written by `time::log_access` and holds no hours, names of activity or events.

use crate::AppState;
use crate::auth::Caller;
use crate::error::{Problem, Result};
use axum::Json;
use axum::extract::{Query, State};
use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

const DEFAULT_LIMIT: i64 = 50;
const MAX_LIMIT: i64 = 100;

#[derive(Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct Page {
    /// The `next` of the previous page. Leave out for the newest reads.
    pub before: Option<i64>,
    /// 1 to 100. Defaults to 50.
    pub limit: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct Read {
    pub id: i64,
    /// The app's name when it read. Kept after its access is revoked or the app is deleted. Null for older reads.
    pub app_name: Option<String>,
    /// What was read: profile.read, projects.read, project.read, time.read, days.read, evidence.read,
    /// evidence.request, analytics.read, measurement.create or measurement.read.
    pub action: String,
    pub project_id: Option<Uuid>,
    /// The project's name, while the project exists.
    pub project_name: Option<String>,
    pub at: String,
}

#[derive(Serialize, ToSchema)]
pub struct AccessLog {
    pub reads: Vec<Read>,
    /// Pass as `before` to get the next, older page. Null on the last page.
    pub next: Option<i64>,
}

#[utoipa::path(get, path = "/api/v1/access-log", tag = "account", params(Page),
    responses((status = 200, body = AccessLog), (status = 400, description = "limit is 1 to 100.")),
    security(("session" = [])))]
pub async fn access_log(
    State(state): State<AppState>,
    caller: Caller,
    Query(page): Query<Page>,
) -> Result<Json<AccessLog>> {
    let user = caller.member()?;
    let limit = page.limit.unwrap_or(DEFAULT_LIMIT);
    if !(1..=MAX_LIMIT).contains(&limit) {
        return Err(Problem::bad_request("limit is 1 to 100."));
    }
    let rows = sqlx::query(
        "SELECT l.id, l.app_name, l.action, l.project_id, p.name AS project_name, l.at
         FROM access_log l LEFT JOIN projects p ON p.id = l.project_id AND p.user_id = l.user_id
         WHERE l.user_id = $1 AND ($2::bigint IS NULL OR l.id < $2)
         ORDER BY l.id DESC LIMIT $3",
    )
    .bind(user)
    .bind(page.before)
    .bind(limit + 1)
    .fetch_all(&state.db)
    .await?;
    let mut reads: Vec<Read> = rows
        .iter()
        .map(|row| Read {
            id: row.get("id"),
            app_name: row.get("app_name"),
            action: row.get("action"),
            project_id: row.get("project_id"),
            project_name: row.get("project_name"),
            at: row
                .get::<chrono::DateTime<Utc>, _>("at")
                .to_rfc3339_opts(SecondsFormat::Secs, true),
        })
        .collect();
    let next = (reads.len() as i64 > limit).then(|| reads[limit as usize - 1].id);
    reads.truncate(limit as usize);
    Ok(Json(AccessLog { reads, next }))
}
