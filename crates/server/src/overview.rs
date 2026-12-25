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
use tandem_engine::{Span, share_ms, union};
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
    /// Counted time before rounding each project and day to seconds.
    #[schema(required = false)]
    pub counted_ms: i64,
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
    /// Private estimate for delegated work, separate from every published total.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delegated_ms: Option<i64>,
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
    pub first_activity_at: Option<String>,
    /// The newest activity ever received, if any.
    pub last_activity_at: Option<String>,
}

fn rows_for(
    ledger: &Current,
    credit: &BTreeMap<Uuid, Vec<(Span, u32, String)>>,
    days: &[Span],
) -> Vec<ProjectDay> {
    let wall = agent_wall(ledger);
    let projects: std::collections::BTreeSet<Uuid> =
        credit.keys().chain(wall.keys()).copied().collect();
    let empty = Vec::new();
    let mut out = Vec::new();
    for (day, window) in days.iter().enumerate() {
        for project in &projects {
            // The part of each credited span inside the day, with the span and weight it takes its share from.
            let counted: Vec<(Span, Span, u32, &str)> = credit
                .get(project)
                .unwrap_or(&empty)
                .iter()
                .filter_map(|(s, w, k)| Some((s.clip(*window)?, *s, *w, k.as_str())))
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
                    .filter(|(_, _, _, k)| *k == kind)
                    .map(|(part, whole, weight, _)| share_ms(*whole, *weight, *part))
                    .sum()
            };
            let covered = union(counted.iter().map(|(part, ..)| *part));
            let alone: i64 = agent.iter().map(|a| measure(&subtract(*a, &covered))).sum();
            let with_agent: i64 = counted
                .iter()
                .flat_map(|(part, whole, weight, _)| {
                    agent
                        .iter()
                        .filter_map(|a| part.clip(*a))
                        .map(|shared| share_ms(*whole, *weight, shared))
                })
                .sum();
            let total: i64 = counted
                .iter()
                .map(|(part, whole, weight, _)| share_ms(*whole, *weight, *part))
                .sum();
            out.push(ProjectDay {
                day,
                project_id: *project,
                counted_ms: total,
                seconds: total / 1000,
                direct_seconds: sum("direct") / 1000,
                inferred_seconds: sum("inferred") / 1000,
                with_agent_seconds: with_agent / 1000,
                agent_alone_seconds: alone / 1000,
                delegated_ms: None,
            });
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SegmentKind {
    /// Counted, with no agent running on the project.
    You,
    /// Counted while your agent was running on the project.
    WithAgent,
    /// Agent runtime with nothing counted. Not counted.
    AgentAlone,
}

#[derive(Serialize, ToSchema)]
pub struct Segment {
    pub project_id: Uuid,
    pub kind: SegmentKind,
    pub start_ms: i64,
    pub end_ms: i64,
    /// Milliseconds of the segment that count: all of it unless only part of an interval does. For agent-alone
    /// segments it is the runtime, none of which counts.
    pub counted_ms: i64,
}

#[derive(Serialize, ToSchema)]
pub struct Timeline {
    pub revision: String,
    pub provisional: bool,
    /// Oldest first. Counted segments never overlap; agent-alone segments of different projects can.
    pub segments: Vec<Segment>,
}

/// One project's clipped credit and agent runtime, split into the three kinds, with touching pieces joined.
fn split(counted: &[Span], agent: &[Span]) -> [(SegmentKind, Vec<Span>); 3] {
    let covered = union(counted.iter().copied());
    let mut you = Vec::new();
    let mut with_agent = Vec::new();
    for span in &covered {
        let own = subtract(*span, agent);
        with_agent.extend(subtract(*span, &own));
        you.extend(own);
    }
    let alone = agent.iter().flat_map(|a| subtract(*a, &covered)).collect();
    [
        (SegmentKind::You, you),
        (SegmentKind::WithAgent, with_agent),
        (SegmentKind::AgentAlone, alone),
    ]
}

fn segments_for(
    ledger: &Current,
    credit: &BTreeMap<Uuid, Vec<(Span, u32, String)>>,
    window: Span,
) -> Vec<Segment> {
    let wall = agent_wall(ledger);
    let projects: std::collections::BTreeSet<Uuid> =
        credit.keys().chain(wall.keys()).copied().collect();
    let mut out = Vec::new();
    for project in projects {
        let counted: Vec<Span> = credit
            .get(&project)
            .into_iter()
            .flatten()
            .filter_map(|(s, ..)| s.clip(window))
            .collect();
        let spans_of = credit.get(&project).map_or(&[][..], Vec::as_slice);
        let agent = union(
            wall.get(&project)
                .into_iter()
                .flatten()
                .filter_map(|s| s.clip(window)),
        );
        for (kind, spans) in split(&counted, &agent) {
            out.extend(spans.into_iter().map(|s| {
                Segment {
                    project_id: project,
                    kind,
                    start_ms: s.start,
                    end_ms: s.end,
                    counted_ms: match kind {
                        SegmentKind::AgentAlone => s.len(),
                        _ => spans_of
                            .iter()
                            .map(|(span, weight, _)| share_ms(*span, *weight, s))
                            .sum(),
                    },
                }
            }));
        }
    }
    out.sort_by_key(|s| (s.start_ms, s.kind, s.project_id));
    out
}

fn agent_wall(ledger: &Current) -> BTreeMap<Uuid, Vec<Span>> {
    serde_json::from_value(ledger.detail["agent_wall"].clone()).unwrap_or_default()
}

async fn credit_in(
    state: &AppState,
    user: Uuid,
    ledger: &Current,
    window: Span,
) -> Result<BTreeMap<Uuid, Vec<(Span, u32, String)>>> {
    let rows = sqlx::query(
        "SELECT project_id, lower(span) AS a, upper(span) AS b, weight_ppm, kind FROM credit_spans
         WHERE user_id = $1 AND policy_id = $2 AND revision = $3 AND span && int8range($4, $5)",
    )
    .bind(user)
    .bind(&ledger.policy_id)
    .bind(ledger.revision)
    .bind(window.start)
    .bind(window.end)
    .fetch_all(&state.db)
    .await?;
    let mut credit: BTreeMap<Uuid, Vec<(Span, u32, String)>> = BTreeMap::new();
    for row in &rows {
        credit.entry(row.get("project_id")).or_default().push((
            Span::new(row.get("a"), row.get("b")),
            row.get::<i32, _>("weight_ppm") as u32,
            row.get("kind"),
        ));
    }
    Ok(credit)
}

async fn is_provisional(state: &AppState, user: Uuid) -> Result<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM dirty_users WHERE user_id = $1)")
            .bind(user)
            .fetch_one(&state.db)
            .await?,
    )
}

#[utoipa::path(get, path = "/api/v1/timeline", tag = "account", params(Edges),
    responses((status = 200, body = Timeline)), security(("session" = [])))]
pub async fn timeline(
    State(state): State<AppState>,
    caller: Caller,
    Query(query): Query<Edges>,
) -> Result<Json<Timeline>> {
    let user = caller.member()?;
    let days = buckets(&query.edges)?;
    let [window] = days[..] else {
        return Err(Problem::bad_request(
            "Give one day: its start and end in milliseconds.",
        ));
    };
    let ledger = time::current(&state, user, &state.config.policy.id, None).await?;
    let credit = credit_in(&state, user, &ledger, window).await?;
    Ok(Json(Timeline {
        revision: format!("rev_{}", ledger.revision),
        provisional: is_provisional(&state, user).await?,
        segments: segments_for(&ledger, &credit, window),
    }))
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
    let credit = credit_in(&state, user, &ledger, window).await?;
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
    let (first, last): (Option<i64>, Option<i64>) = sqlx::query_as(
        "SELECT least(min(occurred_at_ms), (
             SELECT lower(s.span) FROM credit_chunks c JOIN credit_chunk_spans s
             USING (user_id,policy_id,day,from_revision)
             WHERE c.user_id=$1 AND c.policy_id=$2 AND c.from_revision <= $3
             AND (c.to_revision IS NULL OR c.to_revision > $3)
             ORDER BY c.day,lower(s.span) LIMIT 1
         )), max(occurred_at_ms) FROM events WHERE user_id = $1",
    )
    .bind(user)
    .bind(&ledger.policy_id)
    .bind(ledger.revision)
    .fetch_one(&state.db)
    .await?;
    let provisional = is_provisional(&state, user).await?;
    let mut rows = rows_for(&ledger, &credit, &days);
    if matches!(ledger.policy_id.as_str(), "strict-v4" | "strict-v5") && !rows.is_empty() {
        let amounts =
            crate::delegation::allowances(&state, user, &ledger, &ledger.runs(), &days).await?;
        for row in &mut rows {
            row.delegated_ms = amounts.get(&(row.day, row.project_id)).copied();
        }
    }
    Ok(Json(Overview {
        policy_id: ledger.policy_id.clone(),
        revision: format!("rev_{}", ledger.revision),
        as_of: iso(ledger.as_of),
        provisional,
        days: rows,
        sources,
        first_activity_at: first.and_then(DateTime::from_timestamp_millis).map(iso),
        last_activity_at: last.and_then(DateTime::from_timestamp_millis).map(iso),
    }))
}
