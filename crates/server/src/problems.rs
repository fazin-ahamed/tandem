// SPDX-License-Identifier: AGPL-3.0-only
//! Problem loops for the member's own dashboard. Worked out from raw events when asked, so they change no stored
//! figure, and they last only as long as those events are kept. Apps and devices can't read them.

use crate::AppState;
use crate::auth::Caller;
use crate::error::Result;
use crate::overview::{self, Edges};
use crate::time;
use axum::Json;
use axum::extract::{Query, State};
use serde::Serialize;
use serde_json::Value;
use sqlx::Row;
use std::collections::BTreeMap;
use tandem_engine::loops::{self, By};
use tandem_engine::{DAY_MS, Span};
use tandem_events::Event;
use tandem_events::payload::Outcome;
use utoipa::ToSchema;
use uuid::Uuid;

/// The newest events a request reads. Far more than a week of checks, prompts and agent runs.
const MAX_EVENTS: i64 = 50_000;
const TYPES: [&str; 6] = [
    "test.result",
    "build.result",
    "artifact.change",
    "human.prompt.submit",
    "agent.run.start",
    "agent.run.end",
];

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckOutcome {
    Pass,
    Fail,
    /// It ran, but its exit status didn't show a result.
    Ran,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RanBy {
    You,
    Agent,
    Unclear,
}

#[derive(Serialize, ToSchema)]
pub struct Run {
    pub at_ms: i64,
    pub result: CheckOutcome,
    pub by: RanBy,
    /// Your hand edits since the run before.
    pub edits: u32,
    /// Your prompts since the run before.
    pub prompts: u32,
    /// Whether your agent worked since the run before.
    pub agent: bool,
}

#[derive(Serialize, ToSchema)]
pub struct ProblemLoop {
    pub project_id: Uuid,
    pub tool: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub solved: bool,
    /// Unsolved and recent.
    pub active: bool,
    pub runs: Vec<Run>,
    pub attempts: u32,
    pub your_attempts: u32,
    pub your_ms: i64,
    pub agent_alone_ms: i64,
}

#[derive(Serialize, ToSchema)]
pub struct ProblemLoops {
    /// Oldest first. A loop that crosses the window's edge is whole.
    pub loops: Vec<ProblemLoop>,
    /// Your counted time inside the window on problems you made an attempt at. Overlaps count once. It is part
    /// of your total, not extra.
    pub your_seconds: i64,
}

fn describe(found: loops::Loop) -> ProblemLoop {
    ProblemLoop {
        project_id: found.project,
        tool: found.tool,
        start_ms: found.start_ms,
        end_ms: found.end_ms,
        solved: found.solved,
        active: found.active,
        runs: found
            .runs
            .into_iter()
            .map(|run| Run {
                at_ms: run.at_ms,
                result: match run.result {
                    Outcome::Pass => CheckOutcome::Pass,
                    Outcome::Fail => CheckOutcome::Fail,
                    Outcome::Ran => CheckOutcome::Ran,
                },
                by: match run.by {
                    By::You => RanBy::You,
                    By::Agent => RanBy::Agent,
                    By::Unclear => RanBy::Unclear,
                },
                edits: run.edits,
                prompts: run.prompts,
                agent: run.agent,
            })
            .collect(),
        attempts: found.attempts,
        your_attempts: found.your_attempts,
        your_ms: found.your_ms,
        agent_alone_ms: found.agent_alone_ms,
    }
}

#[utoipa::path(get, path = "/api/v1/problem-loops", tag = "account", params(Edges),
    responses((status = 200, body = ProblemLoops)), security(("session" = [])))]
pub async fn problem_loops(
    State(state): State<AppState>,
    caller: Caller,
    Query(query): Query<Edges>,
) -> Result<Json<ProblemLoops>> {
    let user = caller.member()?;
    let days = overview::buckets(&query.edges)?;
    let window = Span::new(days[0].start, days[days.len() - 1].end);
    // A day each side, so a loop crossing an edge keeps its beginning and end.
    let read = Span::new(window.start - DAY_MS, window.end + DAY_MS);
    let (mut tx, ledger) = time::snapshot(&state, user).await?;

    // An ID that arrived with two different contents is trusted in neither.
    let rows = sqlx::query(
        "SELECT envelope FROM events e WHERE user_id = $1 AND occurred_at_ms >= $2 AND occurred_at_ms < $3
           AND event_type = ANY($4)
           AND NOT EXISTS (SELECT 1 FROM events other WHERE other.device_id = e.device_id
                           AND other.event_id = e.event_id AND other.digest <> e.digest)
         ORDER BY occurred_at_ms DESC LIMIT $5",
    )
    .bind(user)
    .bind(read.start)
    .bind(read.end)
    .bind(TYPES.map(str::to_owned).to_vec())
    .bind(MAX_EVENTS)
    .fetch_all(&mut *tx)
    .await?;
    let events: Vec<Event> = rows
        .iter()
        .filter_map(|row| Event::parse(&row.get::<Value, _>("envelope")).ok())
        .collect();

    // Only your own time: an allowance is never time you spent on a problem.
    let credit: Vec<(Uuid, Span, u32)> = sqlx::query(
        "SELECT project_id, lower(span) AS a, upper(span) AS b, weight_ppm FROM credit_spans
         WHERE user_id = $1 AND policy_id = $2 AND revision = $3 AND span && int8range($4, $5)
           AND kind IN ('direct', 'inferred')",
    )
    .bind(user)
    .bind(&ledger.policy_id)
    .bind(ledger.revision)
    .bind(read.start)
    .bind(read.end)
    .fetch_all(&mut *tx)
    .await?
    .iter()
    .map(|row| {
        (
            row.get("project_id"),
            Span::new(row.get("a"), row.get("b")),
            row.get::<i32, _>("weight_ppm") as u32,
        )
    })
    .collect();
    tx.commit().await?;
    let wall: BTreeMap<Uuid, Vec<Span>> =
        serde_json::from_value(ledger.detail["agent_wall"].clone()).unwrap_or_default();

    let now = chrono::Utc::now().timestamp_millis();
    let mut found = loops::problem_loops(&events, &credit, &wall, now);
    found.retain(|l| l.end_ms >= window.start && l.start_ms < window.end);
    let yours: i64 = loops::struggle_ms(&found, &credit, window).values().sum();
    Ok(Json(ProblemLoops {
        loops: found.into_iter().map(describe).collect(),
        your_seconds: yours / 1000,
    }))
}
