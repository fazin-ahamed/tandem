// SPDX-License-Identifier: AGPL-3.0-only
//! Learn a bounded calibration of signed human-time estimates from explicit minute reviews.
use crate::{
    AppState,
    auth::Caller,
    error::{Problem, Result},
    shadow,
};
use axum::{Json, extract::State, http::StatusCode};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use tandem_engine::Span;
use utoipa::ToSchema;
use uuid::Uuid;

const WINDOW: i64 = 600_000;
const DAY: i64 = 86_400_000;

// Adjust only uncertain credit from this release. Keep all hard exclusions and full-credit spans.
fn parts(revision: &shadow::Revision, project: Option<Uuid>, window: Span) -> (i64, i64) {
    let mut base = 0;
    let mut flex = 0;
    for span in &revision.ledger.spans {
        if project.is_some_and(|p| span.project != p)
            || span.end_ms <= window.start
            || span.start_ms >= window.end
        {
            continue;
        }
        let t = span.credit(window);
        base += t.human_ms;
        if span.release_digest.as_ref() == Some(&revision.release_digest) {
            flex += t.human_ms.min(t.owned_ms - t.credit_ms);
        }
    }
    (base, flex)
}

#[derive(Serialize, ToSchema)]
pub struct CalibratedTime {
    pub original_ms: i64,
    pub adjusted_ms: i64,
    pub original_error_ms: f64,
    pub calibrated_error_ms: f64,
    pub test_windows: i32,
}

pub async fn estimate(
    db: &PgPool,
    r: &shadow::Revision,
    project: Option<Uuid>,
    window: Span,
) -> sqlx::Result<Option<CalibratedTime>> {
    let Some((k,original_error_ms,calibrated_error_ms,test_windows))=sqlx::query_as::<_,(i32,f64,f64,i32)>(
        "SELECT adjustment,original_error_ms,calibrated_error_ms,test_windows FROM time_calibration WHERE release_digest=$1")
        .bind(&r.release_digest).fetch_optional(db).await? else {return Ok(None)};
    let (original_ms, flex) = parts(r, project, window);
    Ok(Some(CalibratedTime {
        original_ms,
        adjusted_ms: original_ms + flex * i64::from(k) / 4,
        original_error_ms,
        calibrated_error_ms,
        test_windows,
    }))
}

#[derive(Serialize, ToSchema)]
pub struct ReviewWindows {
    pub starts: Vec<i64>,
    pub release: String,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct MinuteReview {
    start_ms: i64,
    release: String,
    minutes: i16,
}

async fn eligible(
    state: &AppState,
    user: Uuid,
) -> Result<(ReviewWindows, Option<shadow::Revision>)> {
    let joined: i64 = sqlx::query_scalar(
        "SELECT ceil(extract(epoch FROM joined_at)/600)::bigint*600000
         FROM learning_members WHERE user_id=$1",
    )
    .bind(user)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| Problem::forbidden("Join shared learning first."))?;
    let now = Utc::now().timestamp_millis();
    let mut result = ReviewWindows {
        starts: vec![],
        release: String::new(),
    };
    let Some(r) = shadow::read(state, user)
        .await
        .map_err(crate::time::internal)?
        .filter(|r| !r.fallback_used)
    else {
        return Ok((result, None));
    };
    let first = joined.max(now - DAY).max(r.frozen_before_ms);
    let end = (now - WINDOW).min(r.cutoff_ms) / WINDOW * WINDOW;
    let done = sqlx::query_scalar::<_, i64>(
        "SELECT start_ms FROM time_reviews WHERE user_id=$1 AND start_ms>=$2",
    )
    .bind(user)
    .bind(first)
    .fetch_all(&state.db)
    .await?;
    result.release = r.release_digest.clone();
    for span in r.ledger.spans.iter().rev() {
        if span.end_ms <= first || result.starts.len() >= 12 {
            break;
        }
        if span.release_digest.as_ref() != Some(&r.release_digest) || span.weight_ppm == 0 {
            continue;
        }
        let mut at = (span.end_ms.min(end) - 1) / WINDOW * WINDOW;
        while at >= first && at + WINDOW > span.start_ms && result.starts.len() < 12 {
            if result.starts.last() != Some(&at) && !done.contains(&at) {
                result.starts.push(at);
            }
            at -= WINDOW;
        }
    }
    Ok((result, Some(r)))
}

#[utoipa::path(get, path = "/api/v1/me/time-feedback", tag = "research",
    responses((status = 200, body = ReviewWindows)), security(("session" = [])))]
pub async fn review(State(state): State<AppState>, caller: Caller) -> Result<Json<ReviewWindows>> {
    let user = caller.member()?;
    let (windows, _) = eligible(&state, user).await?;
    shadow::wake(&state, user).await?;
    Ok(Json(windows))
}

#[utoipa::path(put, path = "/api/v1/me/time-feedback", tag = "research", request_body = MinuteReview,
    responses((status = 204)), security(("session" = [])))]
pub async fn answer(
    State(state): State<AppState>,
    caller: Caller,
    Json(body): Json<MinuteReview>,
) -> Result<StatusCode> {
    let user = caller.member()?;
    if !(0..=10).contains(&body.minutes) {
        return Err(Problem::bad_request("Choose 0 to 10 minutes."));
    }
    let (windows, revision) = eligible(&state, user).await?;
    let r = revision
        .filter(|_| windows.release == body.release && windows.starts.contains(&body.start_ms))
        .ok_or_else(|| Problem::conflict("stale_review", "Refresh the available windows."))?;
    let (base, flex) = parts(&r, None, Span::new(body.start_ms, body.start_ms + WINDOW));
    let saved = sqlx::query(
        "INSERT INTO time_reviews(user_id,start_ms,release_digest,predicted_ms,adjustable_ms,minutes)
        SELECT user_id,$2,$3,$4,$5,$6 FROM learning_members WHERE user_id=$1 AND joined_at<=to_timestamp($2::bigint/1000)
        ON CONFLICT DO NOTHING",
    )
    .bind(user)
    .bind(body.start_ms)
    .bind(r.release_digest)
    .bind(base as i32)
    .bind(flex as i32)
    .bind(body.minutes)
    .execute(&state.db)
    .await?;
    if saved.rows_affected() == 0 {
        return Err(Problem::conflict(
            "stale_review",
            "Refresh the available windows.",
        ));
    }
    Ok(StatusCode::NO_CONTENT)
}

// Compare nine possible adjustments with the unmodified release. Each member gets one vote.
pub async fn fit(db: &PgPool) -> sqlx::Result<()> {
    let mut tx = db.begin().await?;
    sqlx::query("SET LOCAL statement_timeout='3s'")
        .execute(&mut *tx)
        .await?;
    if sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT FROM dirty_users WHERE due_at<=now())")
        .fetch_one(&mut *tx)
        .await?
    {
        return Ok(());
    }
    sqlx::query("LOCK TABLE time_reviews IN SHARE ROW EXCLUSIVE MODE NOWAIT")
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM time_calibration")
        .execute(&mut *tx)
        .await?;
    sqlx::query("WITH recent AS (
        SELECT *,row_number() OVER(PARTITION BY release_digest,user_id ORDER BY start_ms DESC) n FROM time_reviews
    ), members AS (
        SELECT release_digest,user_id,k,avg(abs(predicted_ms + adjustable_ms*k/4 - minutes*60000)) err,count(*) windows
        FROM recent CROSS JOIN generate_series(-4,4) k WHERE n<=24 GROUP BY release_digest,user_id,k
    ), scores AS (
        SELECT release_digest,k,least(get_byte(uuid_send(user_id),0)%4,2) cohort,
            avg(err) mae,sum(windows)::int windows
        FROM members GROUP BY release_digest,k,cohort HAVING count(*)>=10
    ), chosen AS (
        SELECT DISTINCT ON(release_digest) release_digest,k FROM scores WHERE cohort=2 AND windows>=30 ORDER BY release_digest,mae,abs(k),k
    )
    INSERT INTO time_calibration
    SELECT c.release_digest,c.k,t0.mae,t.mae,t.windows FROM chosen c
    JOIN scores v ON v.release_digest=c.release_digest AND v.k=c.k AND v.cohort=1
    JOIN scores v0 ON v0.release_digest=c.release_digest AND v0.k=0 AND v0.cohort=1
    JOIN scores t ON t.release_digest=c.release_digest AND t.k=c.k AND t.cohort=0
    JOIN scores t0 ON t0.release_digest=c.release_digest AND t0.k=0 AND t0.cohort=0
    WHERE v.mae+5000<v0.mae AND t.mae+5000<t0.mae AND v.windows>=30 AND t.windows>=30")
        .execute(&mut *tx).await?;
    tx.commit().await
}
