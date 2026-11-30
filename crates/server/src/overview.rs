// SPDX-License-Identifier: AGPL-3.0-only
//! The member's week at a glance, for the dashboard. Signed-in members only: it shows agent time beside counted
//! time, which apps read only through their own scopes.

use crate::AppState;
use crate::auth::Caller;
use crate::error::{Problem, Result};
use crate::time::{self, Current};
use axum::Json;
use axum::extract::{Query, State};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use std::collections::BTreeMap;
use tandem_engine::span::{measure, subtract};
use tandem_engine::{Span, union};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

const MAX_BUCKETS: usize = 62;

#[derive(Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct Edges {
    /// Instants in milliseconds, ascending, one more than the number of days: your local midnights, so each day is
    /// your own day, including 23 and 25 hour ones.
    pub edges: String,
}

pub(crate) fn buckets(edges: &str) -> Result<Vec<Span>> {
    let invalid = || {
        Problem::bad_request(
            "Give 2 to 63 ascending times in milliseconds, each day at most 26 hours.",
        )
    };
    let times: Vec<i64> = edges
        .split(',')
        .map(|e| e.trim().parse().map_err(|_| invalid()))
        .collect::<Result<_>>()?;
    if times.len() < 2 || times.len() > MAX_BUCKETS + 1 {
        return Err(invalid());
    }
    times
        .windows(2)
        .map(|w| {
            let span = Span::new(w[0], w[1]);
            (!span.is_empty() && span.len() <= 26 * 3_600_000)
                .then_some(span)
                .ok_or_else(invalid)
        })
        .collect()
}

#[derive(Serialize, ToSchema)]
pub struct ProjectDay {
    /// Index into the requested days.
    pub day: usize,
    pub project_id: Uuid,
    /// Counted time.
    pub seconds: i64,
    /// Counted from your own input.
    pub direct_seconds: i64,
    /// Counted from short, bounded estimates.
    pub inferred_seconds: i64,
    /// Counted time while your agent was also running on this project. Part of `seconds`.
    pub with_agent_seconds: i64,
    /// Agent runtime with nothing counted. Not part of `seconds`.
    pub agent_alone_seconds: i64,
}

#[derive(Serialize, ToSchema)]
pub struct Source {
    pub source_id: String,
    pub last_at: String,
}

#[derive(Serialize, ToSchema)]
pub struct Overview {
    pub policy_id: String,
    pub revision: String,
    pub as_of: String,
    pub provisional: bool,
    pub days: Vec<ProjectDay>,
    /// What reported during these days, newest first.
    pub sources: Vec<Source>,
    /// The newest activity ever received, if any.
    pub last_activity_at: Option<String>,
}

fn rows_for(
    ledger: &Current,
    credit: &BTreeMap<Uuid, Vec<(Span, String)>>,
    days: &[Span],
) -> Vec<ProjectDay> {
    let wall: BTreeMap<Uuid, Vec<Span>> =
        serde_json::from_value(ledger.detail["agent_wall"].clone()).unwrap_or_default();
    let projects: std::collections::BTreeSet<Uuid> =
        credit.keys().chain(wall.keys()).copied().collect();
    let empty = Vec::new();
    let mut out = Vec::new();
    for (day, window) in days.iter().enumerate() {
        for project in &projects {
            let counted: Vec<(Span, &str)> = credit
                .get(project)
                .unwrap_or(&empty)
                .iter()
                .filter_map(|(s, k)| Some((s.clip(*window)?, k.as_str())))
                .collect();
            let agent: Vec<Span> = union(
                wall.get(project)
                    .into_iter()
                    .flatten()
                    .filter_map(|s| s.clip(*window)),
            );
            if counted.is_empty() && agent.is_empty() {
                continue;
            }
            let sum = |kind: &str| -> i64 {
                counted
                    .iter()
                    .filter(|(_, k)| *k == kind)
                    .map(|(s, _)| s.len())
                    .sum()
            };
            let covered = union(counted.iter().map(|(s, _)| *s));
            let alone: i64 = agent.iter().map(|a| measure(&subtract(*a, &covered))).sum();
            let with_agent: i64 = counted
                .iter()
                .map(|(s, _)| s.len() - measure(&subtract(*s, &agent)))
                .sum();
            let total: i64 = counted.iter().map(|(s, _)| s.len()).sum();
            out.push(ProjectDay {
                day,
                project_id: *project,
                seconds: total / 1000,
                direct_seconds: sum("direct") / 1000,
                inferred_seconds: sum("inferred") / 1000,
                with_agent_seconds: with_agent / 1000,
                agent_alone_seconds: alone / 1000,
            });
        }
    }
    out
}

fn iso(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

#[utoipa::path(get, path = "/api/v1/overview", tag = "account", params(Edges),
    responses((status = 200, body = Overview)), security(("session" = [])))]
pub async fn overview(
    State(state): State<AppState>,
    caller: Caller,
    Query(query): Query<Edges>,
) -> Result<Json<Overview>> {
    let user = caller.member()?;
    let days = buckets(&query.edges)?;
    let window = Span::new(days[0].start, days[days.len() - 1].end);
    let ledger = time::current(&state, user, &state.config.policy.id, None).await?;
    let rows = sqlx::query(
        "SELECT project_id, lower(span) AS a, upper(span) AS b, kind FROM credit_spans
         WHERE user_id = $1 AND policy_id = $2 AND revision = $3 AND span && int8range($4, $5)",
    )
    .bind(user)
    .bind(&ledger.policy_id)
    .bind(ledger.revision)
    .bind(window.start)
    .bind(window.end)
    .fetch_all(&state.db)
    .await?;
    let mut credit: BTreeMap<Uuid, Vec<(Span, String)>> = BTreeMap::new();
    for row in &rows {
        credit
            .entry(row.get("project_id"))
            .or_default()
            .push((Span::new(row.get("a"), row.get("b")), row.get("kind")));
    }
    let sources = sqlx::query(
        "SELECT source_id, max(occurred_at_ms) AS last FROM events
         WHERE user_id = $1 AND occurred_at_ms >= $2 AND occurred_at_ms < $3 GROUP BY source_id ORDER BY last DESC",
    )
    .bind(user)
    .bind(window.start)
    .bind(window.end)
    .fetch_all(&state.db)
    .await?
    .iter()
    .filter_map(|r| {
        let last = DateTime::from_timestamp_millis(r.get("last"))?;
        Some(Source {
            source_id: r.get("source_id"),
            last_at: iso(last),
        })
    })
    .collect();
    let last: Option<i64> =
        sqlx::query_scalar("SELECT max(occurred_at_ms) FROM events WHERE user_id = $1")
            .bind(user)
            .fetch_one(&state.db)
            .await?;
    let provisional: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM dirty_users WHERE user_id = $1)")
            .bind(user)
            .fetch_one(&state.db)
            .await?;
    Ok(Json(Overview {
        policy_id: ledger.policy_id.clone(),
        revision: format!("rev_{}", ledger.revision),
        as_of: iso(ledger.as_of),
        provisional,
        days: rows_for(&ledger, &credit, &days),
        sources,
        last_activity_at: last.and_then(DateTime::from_timestamp_millis).map(iso),
    }))
}
