// SPDX-License-Identifier: AGPL-3.0-only
//! Project attribution corrections.
//!
//! A member can say that a stretch of time the engine counted for one project belongs to another of theirs. The move
//! is applied to the finished ledger, after the engine has counted, so it cannot change how much time there is, only
//! where it sits: credit inside the range that is held by the first project is handed to the second, and nothing else
//! is touched. Every ledger revision applies the active moves again, so a recompute, a checkpoint resume and a
//! retention carry-forward all agree. A move never reaches a figure a program already pinned: while a live
//! measurement covers either project in the range, the move is refused.

use crate::{
    AppState,
    auth::Caller,
    error::{Problem, Result},
    reconcile,
    retention::{self, Row},
};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Postgres, Row as _, Transaction};
use utoipa::ToSchema;
use uuid::Uuid;

/// Moves a member may have in force at once. Each is one range, so the cap bounds the work on every recompute.
const MAX_ACTIVE: i64 = 200;
/// The longest range one move may cover.
const MAX_RANGE_MS: i64 = 366 * 86_400_000;

#[derive(Clone, Debug)]
pub struct Move {
    pub from_project: Uuid,
    pub to_project: Uuid,
    pub from_ms: i64,
    pub to_ms: i64,
}

/// Applies `moves`, oldest first, to a ledger's credited spans. The credit hands over whole, so what the member held
/// before is what they hold after. A span that crosses an edge of a range is cut there.
pub fn apply(spans: &mut Vec<Row>, moves: &[Move]) {
    for m in moves {
        let mut cut: Vec<Row> = Vec::with_capacity(spans.len());
        for s in spans.drain(..) {
            if s.project != m.from_project || s.end <= m.from_ms || s.start >= m.to_ms {
                cut.push(s);
                continue;
            }
            let (a, b) = (s.start.max(m.from_ms), s.end.min(m.to_ms));
            if s.start < a {
                cut.push(Row {
                    end: a,
                    ..s.clone()
                });
            }
            cut.push(Row {
                project: m.to_project,
                start: a,
                end: b,
                ..s.clone()
            });
            if b < s.end {
                cut.push(Row {
                    start: b,
                    ..s.clone()
                });
            }
        }
        *spans = cut;
    }
}

/// The member's moves still in force, oldest first.
pub(crate) async fn active(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
) -> sqlx::Result<Vec<Move>> {
    let rows = sqlx::query(
        "SELECT from_project, to_project, from_ms, to_ms FROM attribution_moves
         WHERE user_id = $1 AND undone_at IS NULL ORDER BY created_at, id",
    )
    .bind(user)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows
        .iter()
        .map(|r| Move {
            from_project: r.get("from_project"),
            to_project: r.get("to_project"),
            from_ms: r.get("from_ms"),
            to_ms: r.get("to_ms"),
        })
        .collect())
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewMove {
    /// The project that holds the time now.
    pub from_project: Uuid,
    /// The project the time belongs to.
    pub to_project: Uuid,
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    #[serde(default)]
    pub reason: String,
    /// Only work out what would move.
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Serialize, ToSchema)]
pub struct AttributionMove {
    pub id: Option<Uuid>,
    pub from_project: Uuid,
    pub to_project: Uuid,
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub reason: String,
    /// Credited seconds the move carries, under the published policy.
    pub moved_seconds: i64,
    pub created_at: Option<DateTime<Utc>>,
    pub undone_at: Option<DateTime<Utc>>,
    pub dry_run: bool,
}

#[derive(Serialize, ToSchema)]
pub struct AttributionMoves {
    pub moves: Vec<AttributionMove>,
}

fn at(ms: i64) -> DateTime<Utc> {
    DateTime::<Utc>::from_timestamp_millis(ms).unwrap_or_default()
}

fn view(row: &sqlx::postgres::PgRow) -> AttributionMove {
    AttributionMove {
        id: Some(row.get("id")),
        from_project: row.get("from_project"),
        to_project: row.get("to_project"),
        from: at(row.get("from_ms")),
        to: at(row.get("to_ms")),
        reason: row.get("reason"),
        moved_seconds: row.get::<i64, _>("moved_ms") / 1000,
        created_at: Some(row.get("created_at")),
        undone_at: row.get("undone_at"),
        dry_run: false,
    }
}

/// What the published ledger credits `project` inside the range, in milliseconds.
async fn held(
    tx: &mut Transaction<'_, Postgres>,
    state: &AppState,
    user: Uuid,
    project: Uuid,
    from_ms: i64,
    to_ms: i64,
) -> sqlx::Result<i64> {
    sqlx::query_scalar(
        "SELECT coalesce(sum(credit_ms(s.span, s.weight_ppm, int8range($4, $5))), 0)::bigint
         FROM credit_spans s JOIN current_ledgers c USING (user_id, policy_id, revision)
         WHERE s.user_id = $1 AND s.policy_id = $2 AND s.project_id = $3 AND s.span && int8range($4, $5)",
    )
    .bind(user)
    .bind(&state.config.policy.id)
    .bind(project)
    .bind(from_ms)
    .bind(to_ms)
    .fetch_one(&mut **tx)
    .await
}

/// Refuses a change that would reach time a program has pinned, or that touches time too old to restate.
async fn guard(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    projects: [Uuid; 2],
    from_ms: i64,
    to_ms: i64,
) -> Result<()> {
    if from_ms < retention::boundary(tx, user).await? {
        return Err(Problem::conflict(
            "too_old",
            "That time is older than the history Tandem keeps in detail, so it can't be moved.",
        ));
    }
    let pinned: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM measurements
         WHERE user_id = $1 AND project_id = ANY($2) AND expires_at > now() AND from_ms < $4 AND to_ms > $3)",
    )
    .bind(user)
    .bind(&projects[..])
    .bind(from_ms)
    .bind(to_ms)
    .fetch_one(&mut **tx)
    .await?;
    if pinned {
        return Err(Problem::conflict(
            "pinned",
            "A program has pinned a figure for one of these projects in that range, so the time can't move.",
        ));
    }
    Ok(())
}

#[utoipa::path(post, path = "/api/v1/attribution-moves", operation_id = "create_attribution_move", tag = "projects", request_body = NewMove,
    responses((status = 201, body = AttributionMove, description = "With dry_run, 200 and nothing is stored."),
        (status = 409, description = "pinned: a live measurement covers the range. overlap: another move already covers it. too_old: older than the detailed history. move_limit: too many moves.")),
    security(("session" = [])))]
pub async fn create(
    State(state): State<AppState>,
    caller: Caller,
    Json(new): Json<NewMove>,
) -> Result<(StatusCode, Json<AttributionMove>)> {
    let user = caller.member()?;
    let (from_ms, to_ms) = (new.from.timestamp_millis(), new.to.timestamp_millis());
    if to_ms <= from_ms {
        return Err(Problem::bad_request("The range ends before it starts."));
    }
    if to_ms - from_ms > MAX_RANGE_MS {
        return Err(Problem::bad_request("A move covers at most a year."));
    }
    if new.from_project == new.to_project {
        return Err(Problem::bad_request("Pick two different projects."));
    }
    let reason = new.reason.trim().to_owned();
    if reason.chars().count() > 200 {
        return Err(Problem::bad_request(
            "The reason is at most 200 characters.",
        ));
    }
    let mut tx = state.db.begin().await?;
    // The same lock a recompute takes, so a move and a recompute never interleave.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(user.to_string())
        .execute(&mut *tx)
        .await?;
    let owned: i64 =
        sqlx::query_scalar("SELECT count(*) FROM projects WHERE user_id = $1 AND id = ANY($2)")
            .bind(user)
            .bind(&[new.from_project, new.to_project][..])
            .fetch_one(&mut *tx)
            .await?;
    if owned != 2 {
        return Err(Problem::not_found());
    }
    guard(
        &mut tx,
        user,
        [new.from_project, new.to_project],
        from_ms,
        to_ms,
    )
    .await?;
    let clash: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM attribution_moves WHERE user_id = $1 AND undone_at IS NULL
           AND from_ms < $5 AND to_ms > $4
           AND (from_project = ANY($2) OR to_project = ANY($2)))",
    )
    .bind(user)
    .bind(&[new.from_project, new.to_project][..])
    .bind(0_i64)
    .bind(from_ms)
    .bind(to_ms)
    .fetch_one(&mut *tx)
    .await?;
    if clash {
        return Err(Problem::conflict(
            "overlap",
            "Another correction already covers part of that range for these projects. Undo it first.",
        ));
    }
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM attribution_moves WHERE user_id = $1 AND undone_at IS NULL",
    )
    .bind(user)
    .fetch_one(&mut *tx)
    .await?;
    if count >= MAX_ACTIVE {
        return Err(Problem::conflict(
            "move_limit",
            "Too many corrections are in force. Undo some first.",
        ));
    }
    let moved_ms = held(&mut tx, &state, user, new.from_project, from_ms, to_ms).await?;
    let id = Uuid::new_v4();
    if new.dry_run {
        return Ok((
            StatusCode::OK,
            Json(AttributionMove {
                id: None,
                from_project: new.from_project,
                to_project: new.to_project,
                from: new.from,
                to: new.to,
                reason,
                moved_seconds: moved_ms / 1000,
                created_at: None,
                undone_at: None,
                dry_run: true,
            }),
        ));
    }
    let row = sqlx::query(
        "INSERT INTO attribution_moves (id, user_id, from_project, to_project, from_ms, to_ms, reason, moved_ms)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         RETURNING id, from_project, to_project, from_ms, to_ms, reason, moved_ms, created_at, undone_at",
    )
    .bind(id)
    .bind(user)
    .bind(new.from_project)
    .bind(new.to_project)
    .bind(from_ms)
    .bind(to_ms)
    .bind(&reason)
    .bind(moved_ms)
    .fetch_one(&mut *tx)
    .await?;
    queue(&state, &mut tx, user).await?;
    tx.commit().await?;
    reconcile::catch_up(&state, user)
        .await
        .map_err(crate::time::internal)?;
    Ok((StatusCode::CREATED, Json(view(&row))))
}

#[utoipa::path(get, path = "/api/v1/attribution-moves", operation_id = "list_attribution_moves", tag = "projects",
    responses((status = 200, body = AttributionMoves)), security(("session" = [])))]
pub async fn list(State(state): State<AppState>, caller: Caller) -> Result<Json<AttributionMoves>> {
    let user = caller.member()?;
    let rows = sqlx::query(
        "SELECT id, from_project, to_project, from_ms, to_ms, reason, moved_ms, created_at, undone_at
         FROM attribution_moves WHERE user_id = $1 ORDER BY created_at DESC, id LIMIT 200",
    )
    .bind(user)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(AttributionMoves {
        moves: rows.iter().map(view).collect(),
    }))
}

#[utoipa::path(post, path = "/api/v1/attribution-moves/{id}/undo", operation_id = "undo_attribution_move", tag = "projects", params(("id" = Uuid, Path)),
    responses((status = 200, body = AttributionMove),
        (status = 409, description = "pinned: a live measurement covers the range. too_old: older than the detailed history.")),
    security(("session" = [])))]
pub async fn undo(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
) -> Result<Json<AttributionMove>> {
    let user = caller.member()?;
    let mut tx = state.db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(user.to_string())
        .execute(&mut *tx)
        .await?;
    let found = sqlx::query(
        "SELECT from_project, to_project, from_ms, to_ms, undone_at FROM attribution_moves WHERE id = $1 AND user_id = $2 FOR UPDATE",
    )
    .bind(id)
    .bind(user)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(Problem::not_found)?;
    if found.get::<Option<DateTime<Utc>>, _>("undone_at").is_none() {
        guard(
            &mut tx,
            user,
            [found.get("from_project"), found.get("to_project")],
            found.get("from_ms"),
            found.get("to_ms"),
        )
        .await?;
        sqlx::query("UPDATE attribution_moves SET undone_at = now() WHERE id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        queue(&state, &mut tx, user).await?;
    }
    let row = sqlx::query(
        "SELECT id, from_project, to_project, from_ms, to_ms, reason, moved_ms, created_at, undone_at
         FROM attribution_moves WHERE id = $1",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    reconcile::catch_up(&state, user)
        .await
        .map_err(crate::time::internal)?;
    Ok(Json(view(&row)))
}

/// Queues a recount that starts now, and the caller runs it once the change is committed.
async fn queue(
    state: &AppState,
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
) -> sqlx::Result<()> {
    reconcile::mark_dirty(state, tx, user).await?;
    sqlx::query("UPDATE dirty_users SET due_at = now() WHERE user_id = $1")
        .bind(user)
        .execute(&mut **tx)
        .await?;
    Ok(())
}
