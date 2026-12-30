// SPDX-License-Identifier: AGPL-3.0-only
//! Everyone's counted hours together, for TrackerTracker (https://trackertracker.getclack.club/llms.txt), the public
//! board of Hack Club's AI time trackers. Totals over complete UTC days only, and nothing about any one member.

use crate::AppState;
use crate::error::Result;
use axum::Json;
use axum::extract::State;
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Serialize;
use sqlx::Row;
use std::time::{Duration, Instant};
use tandem_engine::DAY_MS;
use tokio::sync::Mutex;

pub const PATH: &str = "/.well-known/trackertracker.json";

/// The board asks every ten minutes, and anyone else may ask as often as they like.
const KEPT: Duration = Duration::from_secs(600);

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Totals {
    /// The version of the board's format.
    pub trackertracker: u8,
    /// Counted under the published policy: members' own time, with or without an agent, never an agent alone.
    pub hours_total: f64,
    /// The same over the last seven complete UTC days.
    pub hours_week: f64,
    /// Members with counted time.
    pub users: i64,
    pub updated_at: String,
}

/// The last answer and when it was worked out.
pub type Kept = Mutex<Option<(Instant, Totals)>>;

pub async fn show(State(state): State<AppState>) -> Result<Json<Totals>> {
    // Held while counting, so a burst of requests counts once.
    let mut kept = state.tracker_board.lock().await;
    if let Some((at, totals)) = &*kept
        && at.elapsed() < KEPT
    {
        return Ok(Json(totals.clone()));
    }
    let totals = totals(&state, Utc::now()).await?;
    *kept = Some((Instant::now(), totals.clone()));
    Ok(Json(totals))
}

/// The totals as they stand at `now`. Tests pass other days.
pub async fn totals(state: &AppState, now: DateTime<Utc>) -> Result<Totals> {
    let today = now.timestamp_millis().div_euclid(DAY_MS) * DAY_MS;
    let row = sqlx::query(
        "SELECT COALESCE(sum(total), 0)::bigint AS total, COALESCE(sum(week), 0)::bigint AS week, count(*) AS users FROM (
             SELECT sum(credit_ms(s.span, s.weight_ppm, int8range(NULL, $3))) AS total,
                    sum(credit_ms(s.span, s.weight_ppm, int8range($2, $3))) AS week
             FROM current_ledgers c
             JOIN credit_spans s ON s.user_id = c.user_id AND s.policy_id = c.policy_id AND s.revision = c.revision
             WHERE c.policy_id = $1 AND s.span && int8range(NULL, $3)
             GROUP BY c.user_id
         ) member WHERE total > 0",
    )
    .bind(&state.config.policy.id)
    .bind(today - 7 * DAY_MS)
    .bind(today)
    .fetch_one(&state.db)
    .await?;
    let hours = |name| (row.get::<i64, _>(name) as f64 / 360_000.0).round() / 10.0;
    Ok(Totals {
        trackertracker: 1,
        hours_total: hours("total"),
        hours_week: hours("week"),
        users: row.get("users"),
        updated_at: now.to_rfc3339_opts(SecondsFormat::Secs, true),
    })
}
