// SPDX-License-Identifier: AGPL-3.0-only
//! The opt-in leaderboard. Members who join are ranked by the published policy's counted time, over complete UTC
//! days only, for signed-in members only. Shadow policies never appear here, and nothing shows what is happening today.

use crate::AppState;
use crate::auth::Caller;
use crate::error::Result;
use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use chrono::{DateTime, Datelike, Utc};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use tandem_engine::{DAY_MS, Span};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

/// How many ranked members the board lists. The viewer's own place is added even below this.
const TOP: i64 = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Period {
    /// This Monday 00:00 UTC up to today 00:00 UTC. On a Monday it is empty.
    Week,
    /// The 30 complete UTC days before today.
    Month,
}

/// The counted window. Both ends are UTC midnights and the end is before today, so today's activity never shows.
pub fn window(period: Period, now: DateTime<Utc>) -> Span {
    let today = now.timestamp_millis().div_euclid(DAY_MS) * DAY_MS;
    let start = match period {
        Period::Week => today - i64::from(now.weekday().num_days_from_monday()) * DAY_MS,
        Period::Month => today - 30 * DAY_MS,
    };
    Span::new(start, today)
}

#[derive(Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct Params {
    pub period: Period,
}

#[derive(Serialize, ToSchema)]
pub struct Entry {
    pub rank: i64,
    pub handle: String,
    /// The name to show: the member's Slack or Hack Club name, or the handle when there is none.
    pub display_name: String,
    /// The member's Slack picture, left out when there is none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar_url: Option<String>,
    /// True when the member made their public profile public, so the handle can link to it.
    pub public: bool,
    pub seconds: i64,
}

#[derive(Serialize, ToSchema)]
pub struct Standing {
    /// Null when the member has no counted time in the period. Members with none aren't ranked.
    pub rank: Option<i64>,
    pub seconds: i64,
}

#[derive(Serialize, ToSchema)]
pub struct Board {
    pub period: Period,
    /// The viewer's own standing. Null unless the viewer has joined.
    pub me: Option<Standing>,
    /// The top 100 by counted time, best first. Equal totals share a rank and are ordered by handle.
    pub entries: Vec<Entry>,
}

#[utoipa::path(get, path = "/api/v1/leaderboard", tag = "leaderboard", params(Params), responses((status = 200, body = Board)),
    security(("session" = []), ("device" = [])))]
pub async fn board(
    State(state): State<AppState>,
    caller: Caller,
    Query(params): Query<Params>,
) -> Result<Json<Board>> {
    let viewer = caller.member_or_computer()?;
    Ok(Json(
        ranked(&state, viewer, params.period, Utc::now()).await?,
    ))
}

/// The board as it stands at `now`, for `viewer`. Tests pass other days to check the window edges.
pub async fn ranked(
    state: &AppState,
    viewer: Uuid,
    period: Period,
    now: DateTime<Utc>,
) -> Result<Board> {
    let joined: bool = sqlx::query_scalar("SELECT leaderboard FROM users WHERE id = $1")
        .bind(viewer)
        .fetch_one(&state.db)
        .await?;
    let window = window(period, now);
    // Whole seconds are ranked, so the rank always agrees with the seconds shown. Only the current revision counts:
    // retention carries every older moment forward into it, so no span is counted twice.
    let rows = sqlx::query(
        "WITH totals AS (
             SELECT u.id, u.handle, COALESCE(u.display_name, u.handle) AS display_name, u.avatar_url, u.public,
                    sum(credit_ms(s.span, s.weight_ppm, w.span))::bigint / 1000 AS seconds
             FROM users u
             JOIN current_ledgers c ON c.user_id = u.id AND c.policy_id = $1
             JOIN credit_spans s ON s.user_id = c.user_id AND s.policy_id = c.policy_id AND s.revision = c.revision
             CROSS JOIN (SELECT int8range($2, $3) AS span) w
             WHERE u.leaderboard AND s.span && w.span
             GROUP BY u.id
         ), ranked AS (
             SELECT handle, display_name, avatar_url, public, seconds, id = $4 AS me,
                    RANK() OVER (ORDER BY seconds DESC) AS rank,
                    ROW_NUMBER() OVER (ORDER BY seconds DESC, handle) AS place
             FROM totals
             WHERE seconds > 0
         )
         SELECT rank, handle, display_name, avatar_url, public, seconds, me, place FROM ranked WHERE place <= $5 OR me ORDER BY place",
    )
    .bind(&state.config.policy.id)
    .bind(window.start)
    .bind(window.end)
    .bind(viewer)
    .bind(TOP)
    .fetch_all(&state.db)
    .await?;
    let mut me = Standing {
        rank: None,
        seconds: 0,
    };
    let mut entries = Vec::new();
    for row in &rows {
        let seconds: i64 = row.get("seconds");
        if row.get("me") {
            me = Standing {
                rank: Some(row.get("rank")),
                seconds,
            };
        }
        if row.get::<i64, _>("place") <= TOP {
            entries.push(Entry {
                rank: row.get("rank"),
                handle: row.get("handle"),
                display_name: row.get("display_name"),
                avatar_url: row.get("avatar_url"),
                public: row.get("public"),
                seconds,
            });
        }
    }
    Ok(Board {
        period,
        me: joined.then_some(me),
        entries,
    })
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Join {
    pub joined: bool,
}

/// Joins or leaves the leaderboard. Leaving removes the member from every board at once.
#[utoipa::path(put, path = "/api/v1/me/leaderboard", tag = "leaderboard", request_body = Join, responses((status = 204)),
    security(("session" = [])))]
pub async fn join(
    State(state): State<AppState>,
    caller: Caller,
    Json(join): Json<Join>,
) -> Result<StatusCode> {
    sqlx::query("UPDATE users SET leaderboard = $2 WHERE id = $1")
        .bind(caller.member()?)
        .bind(join.joined)
        .execute(&state.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
