// SPDX-License-Identifier: AGPL-3.0-only
//! Tandem Review: a program's people look at what makers send and answer it. A sent project carries its own copy of the
//! official figure, so nothing here changes how time is counted. The rules that never bend live on the server:
//! time before the program or before an earlier approval never counts, a project is in one place at a time, nobody
//! answers their own, and not accepting one takes two people.

use crate::AppState;
use crate::auth::Caller;
use crate::checks::github::CodeFacts;
use crate::checks::ships::{self, Ship};
use crate::checks::{self, CheckRun, Finding, code_key, full_date, hours};
use crate::error::{Problem, Result};
use crate::{accounts, hackclub, ops, overview, time};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgExecutor, PgPool, Row};
use tandem_engine::{DAY_MS, Span};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

/// Less than this is nothing to send.
const LEAST_MS: i64 = 60_000;

// Programs and the people in them.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Reviews, and chooses who else does.
    Lead,
    Reviewer,
}

impl Role {
    fn text(self) -> &'static str {
        match self {
            Role::Lead => "lead",
            Role::Reviewer => "reviewer",
        }
    }

    fn read(text: &str) -> Role {
        match text {
            "lead" => Role::Lead,
            _ => Role::Reviewer,
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct Program {
    pub slug: String,
    pub name: String,
    /// The first day whose time counts, as a UTC date.
    pub starts_on: String,
    /// Whether it takes new projects.
    pub open: bool,
    /// What you do in this program, if anything.
    pub role: Option<Role>,
}

#[derive(Serialize, ToSchema)]
pub struct Badge {
    /// Projects waiting for your answer. Null when you review for no program.
    pub waiting: Option<i64>,
    /// Answers to your own projects that you haven't read.
    pub answered: i64,
}

/// What the dashboard shows beside "Review", and whether an answer has come.
pub(crate) async fn badge(db: &PgPool, user: Uuid) -> Result<Badge> {
    let row = sqlx::query(
        "SELECT CASE WHEN EXISTS (SELECT 1 FROM program_members WHERE user_id = $1) THEN (
             SELECT count(*) FROM submissions s JOIN program_members m ON m.program_id = s.program_id AND m.user_id = $1
             WHERE s.user_id <> $1 AND (s.state IN ('waiting', 'held') OR s.state = 'second' AND NOT submission_proposed(s.id, $1))
           ) END AS waiting,
           (SELECT count(*) FROM submissions WHERE user_id = $1 AND seen_at IS NULL
              AND submission_shown(state, decided_at) IN ('held', 'fixes', 'approved', 'declined')) AS answered",
    )
    .bind(user)
    .fetch_one(db)
    .await?;
    Ok(Badge {
        waiting: row.get("waiting"),
        answered: row.get("answered"),
    })
}

struct Place {
    id: Uuid,
    name: String,
    starts_at_ms: i64,
    open: bool,
    role: Option<Role>,
}

async fn place(db: impl PgExecutor<'_>, user: Uuid, slug: &str) -> Result<Place> {
    let row = sqlx::query(
        "SELECT p.id, p.name, p.starts_at_ms, p.open, m.role FROM programs p
         LEFT JOIN program_members m ON m.program_id = p.id AND m.user_id = $2 WHERE p.slug = $1",
    )
    .bind(slug)
    .bind(user)
    .fetch_optional(db)
    .await?
    .ok_or_else(Problem::not_found)?;
    Ok(Place {
        id: row.get("id"),
        name: row.get("name"),
        starts_at_ms: row.get("starts_at_ms"),
        open: row.get("open"),
        role: row
            .get::<Option<String>, _>("role")
            .as_deref()
            .map(Role::read),
    })
}

/// The program, when the caller leads it or runs this Tandem.
async fn led(state: &AppState, caller: &Caller, slug: &str) -> Result<Place> {
    let user = caller.member()?;
    let place = place(&state.db, user, slug).await?;
    if place.role != Some(Role::Lead) && ops::operator(state, caller).await.is_err() {
        return Err(Problem::forbidden("Only the program's leads can do this."));
    }
    Ok(place)
}

fn day(ms: i64) -> String {
    time::rfc3339(ms).chars().take(10).collect()
}

/// Programs you can send to, and the ones you review for. Whoever runs this Tandem sees closed ones too.
#[utoipa::path(get, path = "/api/v1/programs", tag = "review", responses((status = 200, body = Vec<Program>)),
    security(("session" = [])))]
pub async fn programs(State(state): State<AppState>, caller: Caller) -> Result<Json<Vec<Program>>> {
    let rows = sqlx::query(
        "SELECT p.slug, p.name, p.starts_at_ms, p.open, m.role FROM programs p
         LEFT JOIN program_members m ON m.program_id = p.id AND m.user_id = $1
         WHERE p.open OR m.role IS NOT NULL OR $2 ORDER BY lower(p.name), p.slug",
    )
    .bind(caller.member()?)
    .bind(ops::operator(&state, &caller).await.is_ok())
    .fetch_all(&state.db)
    .await?;
    Ok(Json(
        rows.iter()
            .map(|row| Program {
                slug: row.get("slug"),
                name: row.get("name"),
                starts_on: day(row.get("starts_at_ms")),
                open: row.get("open"),
                role: row
                    .get::<Option<String>, _>("role")
                    .as_deref()
                    .map(Role::read),
            })
            .collect(),
    ))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewProgram {
    pub name: String,
    /// Lowercase letters, digits and hyphens. It names the program in addresses and never changes.
    pub slug: String,
    /// The first day whose time counts, as a UTC date.
    pub starts_on: NaiveDate,
    /// The handle of the person who runs it.
    pub lead: String,
}

/// Starts a program. Only the people who run this Tandem can, since a program reads what makers send it.
#[utoipa::path(post, path = "/api/v1/programs", tag = "review", request_body = NewProgram,
    responses((status = 204), (status = 409, description = "slug_taken: another program has that address.")),
    security(("session" = [])))]
pub async fn create_program(
    State(state): State<AppState>,
    caller: Caller,
    Json(new): Json<NewProgram>,
) -> Result<StatusCode> {
    ops::operator(&state, &caller).await?;
    let name = accounts::name(&new.name, "program name")?;
    let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    let slug = new.slug.trim().as_bytes();
    if !(2..=40).contains(&slug.len())
        || !plain(slug[0])
        || !plain(slug[slug.len() - 1])
        || !slug.iter().all(|b| plain(*b) || *b == b'-')
    {
        return Err(Problem::bad_request(
            "The short name needs 2 to 40 lowercase letters, digits or hyphens.",
        ));
    }
    let lead = member_named(&state.db, &new.lead).await?;
    let id = Uuid::new_v4();
    let mut tx = state.db.begin().await?;
    let made = sqlx::query(
        "INSERT INTO programs (id, slug, name, starts_at_ms) VALUES ($1, $2, $3, $4) ON CONFLICT (slug) DO NOTHING",
    )
    .bind(id)
    .bind(new.slug.trim())
    .bind(name)
    .bind(new.starts_on.and_time(chrono::NaiveTime::MIN).and_utc().timestamp_millis())
    .execute(&mut *tx)
    .await?;
    if made.rows_affected() == 0 {
        return Err(Problem::conflict(
            "slug_taken",
            "Another program already has that short name.",
        ));
    }
    sqlx::query("INSERT INTO program_members (program_id, user_id, role) VALUES ($1, $2, 'lead')")
        .bind(id)
        .bind(lead)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn member_named(db: impl PgExecutor<'_>, handle: &str) -> Result<Uuid> {
    let handle = handle.trim().trim_start_matches('@').to_lowercase();
    sqlx::query_scalar("SELECT id FROM users WHERE handle = $1")
        .bind(&handle)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| Problem::bad_request(format!("Nobody here is called {handle}.")))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ProgramPatch {
    /// Whether it takes new projects. The ones already sent still get their answer.
    pub open: bool,
}

#[utoipa::path(patch, path = "/api/v1/programs/{slug}", tag = "review", params(("slug" = String, Path)),
    request_body = ProgramPatch, responses((status = 204)), security(("session" = [])))]
pub async fn update_program(
    State(state): State<AppState>,
    caller: Caller,
    Path(slug): Path<String>,
    Json(patch): Json<ProgramPatch>,
) -> Result<StatusCode> {
    let place = led(&state, &caller, &slug).await?;
    sqlx::query("UPDATE programs SET open = $2 WHERE id = $1")
        .bind(place.id)
        .bind(patch.open)
        .execute(&state.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Teammate {
    pub handle: String,
    pub role: Role,
}

#[utoipa::path(get, path = "/api/v1/programs/{slug}/team", tag = "review", params(("slug" = String, Path)),
    responses((status = 200, body = Vec<Teammate>)), security(("session" = [])))]
pub async fn team(
    State(state): State<AppState>,
    caller: Caller,
    Path(slug): Path<String>,
) -> Result<Json<Vec<Teammate>>> {
    let place = led(&state, &caller, &slug).await?;
    let rows = sqlx::query(
        "SELECT u.handle, m.role FROM program_members m JOIN users u ON u.id = m.user_id
         WHERE m.program_id = $1 ORDER BY m.role, u.handle",
    )
    .bind(place.id)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(
        rows.iter()
            .map(|row| Teammate {
                handle: row.get("handle"),
                role: Role::read(row.get("role")),
            })
            .collect(),
    ))
}

/// Changes the team, then refuses to leave a program with nobody to run it.
async fn keep_a_lead(tx: &mut PgConnection, program: Uuid) -> Result<()> {
    let leads: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM program_members WHERE program_id = $1 AND role = 'lead'",
    )
    .bind(program)
    .fetch_one(tx)
    .await?;
    if leads == 0 {
        return Err(Problem::conflict(
            "last_lead",
            "A program needs a lead. Make someone else one first.",
        ));
    }
    Ok(())
}

/// Adds someone to the team, or changes what they do.
#[utoipa::path(put, path = "/api/v1/programs/{slug}/team", tag = "review", params(("slug" = String, Path)),
    request_body = Teammate, responses((status = 204), (status = 409, description = "last_lead")),
    security(("session" = [])))]
pub async fn set_member(
    State(state): State<AppState>,
    caller: Caller,
    Path(slug): Path<String>,
    Json(mate): Json<Teammate>,
) -> Result<StatusCode> {
    let place = led(&state, &caller, &slug).await?;
    let mut tx = state.db.begin().await?;
    lock_program(&mut tx, place.id).await?;
    let user = member_named(&mut *tx, &mate.handle).await?;
    sqlx::query(
        "INSERT INTO program_members (program_id, user_id, role) VALUES ($1, $2, $3)
         ON CONFLICT (program_id, user_id) DO UPDATE SET role = excluded.role",
    )
    .bind(place.id)
    .bind(user)
    .bind(mate.role.text())
    .execute(&mut *tx)
    .await?;
    keep_a_lead(&mut tx, place.id).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Two changes to one team wait for each other, so both can't remove the other lead.
async fn lock_program(tx: &mut PgConnection, program: Uuid) -> Result<()> {
    sqlx::query("SELECT id FROM programs WHERE id = $1 FOR NO KEY UPDATE")
        .bind(program)
        .execute(tx)
        .await?;
    Ok(())
}

/// Takes someone off the team. The answers they gave stay.
#[utoipa::path(delete, path = "/api/v1/programs/{slug}/team/{handle}", tag = "review",
    params(("slug" = String, Path), ("handle" = String, Path)),
    responses((status = 204), (status = 409, description = "last_lead")), security(("session" = [])))]
pub async fn remove_member(
    State(state): State<AppState>,
    caller: Caller,
    Path((slug, handle)): Path<(String, String)>,
) -> Result<StatusCode> {
    let place = led(&state, &caller, &slug).await?;
    let mut tx = state.db.begin().await?;
    lock_program(&mut tx, place.id).await?;
    let user = member_named(&mut *tx, &handle).await?;
    sqlx::query("DELETE FROM program_members WHERE program_id = $1 AND user_id = $2")
        .bind(place.id)
        .bind(user)
        .execute(&mut *tx)
        .await?;
    keep_a_lead(&mut tx, place.id).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

// Sending a project.

/// One UTC day of a sent project. `you_ms` and `with_ms` add up to what counted, and `alone_ms` never counts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct SentDay {
    pub date: String,
    pub you_ms: i64,
    /// Counted while your agent was running on the project too.
    pub with_ms: i64,
    /// Your agent on its own.
    pub alone_ms: i64,
}

/// What the same project was approved for before.
#[derive(Clone, Serialize, Deserialize, ToSchema)]
pub struct Earlier {
    pub program: String,
    /// Null when Hack Club's list doesn't say.
    pub counted_ms: Option<i64>,
    pub approved_at: DateTime<Utc>,
    /// Approved outside this Tandem, according to Hack Club's list.
    #[serde(default)]
    pub elsewhere: bool,
}

impl Earlier {
    /// "Haven already gave it 4h", without the hours when nobody wrote them down.
    fn gave(&self, name: &str) -> String {
        match self.counted_ms {
            Some(ms) => format!("{} already gave {name} {}", self.program, hours(ms)),
            None => format!("{} already approved {name}", self.program),
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct Preview {
    pub from_ms: i64,
    pub to_ms: i64,
    pub total_ms: i64,
    pub days: Vec<SentDay>,
    /// Set when this goes in as an update, with only the time since then.
    pub earlier: Option<Earlier>,
}

struct Figure {
    shown: Preview,
    previous: Option<Uuid>,
    /// Set when the time starts at an approval outside Tandem.
    shipped: Option<Earlier>,
    coverage: String,
    policy_id: String,
    policy_digest: String,
    revision: i64,
}

fn link(value: &str, what: &str) -> Result<url::Url> {
    let value = value.trim();
    let parsed = url::Url::parse(value).ok().filter(|url| {
        url.scheme() == "https"
            && value.len() <= 200
            && url.as_str().len() <= 200
            && url.username().is_empty()
            && url.password().is_none()
            && url.host_str().is_some_and(|host| host.contains('.'))
    });
    parsed.ok_or_else(|| {
        Problem::bad_request(format!(
            "The {what} link needs to start with https:// and open for anyone."
        ))
    })
}

fn words(value: &str, what: &str, least: usize, most: usize) -> Result<String> {
    let value = value.trim().replace("\r\n", "\n");
    let count = value.chars().count();
    if value.chars().any(|c| c.is_control() && c != '\n') {
        return Err(Problem::bad_request(format!(
            "{what} has a character we can't keep."
        )));
    }
    if count < least {
        return Err(Problem::bad_request(match count {
            0 => format!("{what} is empty."),
            _ => format!("{what} needs at least {least} characters."),
        }));
    }
    if count > most {
        return Err(Problem::bad_request(format!(
            "{what} can have {most} characters at most."
        )));
    }
    Ok(value)
}

/// UTC days from `from` to `to`, the first and last cut to fit.
fn utc_days(from: i64, to: i64) -> Vec<Span> {
    let mut out = Vec::new();
    let mut start = from;
    while start < to {
        let end = ((start.div_euclid(DAY_MS) + 1) * DAY_MS).min(to);
        out.push(Span::new(start, end));
        start = end;
    }
    out
}

/// A program pays real people, so on a server with Hack Club sign-in the maker has to be one Hack Club knows.
async fn eligible(state: &AppState, user: Uuid) -> Result<()> {
    if state.hackclub.is_none() {
        return Ok(());
    }
    let link = hackclub::linked(&state.db, user).await?.ok_or_else(|| {
        Problem::conflict(
            "hackclub_needed",
            "Connect your Hack Club account in Settings first.",
        )
    })?;
    if link.ysws_eligible == Some(false)
        || link.verification_status.as_deref() == Some("ineligible")
    {
        return Err(Problem::conflict(
            "not_eligible",
            "Hack Club says this account can't take part in programs. Their team can tell you more.",
        ));
    }
    Ok(())
}

/// The time a project could be sent with right now, or why it can't be. `resending` is the one coming back with fixes.
async fn figure(
    state: &AppState,
    user: Uuid,
    place: &Place,
    project: Uuid,
    project_name: &str,
    key: &str,
    resending: Option<Uuid>,
) -> Result<Figure> {
    let others = sqlx::query(
        "SELECT s.id, s.program_id, p.name AS program, s.to_ms, s.counted_ms, s.decided_at,
                submission_shown(s.state, s.decided_at) AS shown
         FROM submissions s JOIN programs p ON p.id = s.program_id
         WHERE s.user_id = $1 AND (s.project_id = $2 OR s.code_key = $3) AND s.state <> 'withdrawn'
           AND s.id IS DISTINCT FROM $4 ORDER BY s.to_ms DESC, s.sent_at DESC",
    )
    .bind(user)
    .bind(project)
    .bind(key)
    .bind(resending)
    .fetch_all(&state.db)
    .await?;
    let mut previous = None;
    for row in &others {
        let program: String = row.get("program");
        match row.get::<String, _>("shown").as_str() {
            "waiting" | "held" | "fixes" => {
                return Err(already_waiting(project_name, Some(&program)));
            }
            "declined" if row.get::<Uuid, _>("program_id") == place.id => {
                return Err(Problem::conflict(
                    "declined",
                    format!(
                        "{program} didn't accept {project_name}, so it can't be sent there again. If that looks wrong, ask their team."
                    ),
                ));
            }
            "approved" if previous.is_none() => previous = Some(row),
            _ => {}
        }
    }
    let now = Utc::now().timestamp_millis();
    let ended = previous.map_or(i64::MIN, |row| row.get("to_ms"));
    // The later of the two is where the time starts: an approval here, or one Hack Club's list knows about.
    let ship = match key {
        "" => None,
        key => ships::line(&state.db, user, &[key.to_owned()]).await?,
    }
    .filter(|ship| ship.approved_at.timestamp_millis() > ended);
    let shipped = ship.map(|ship| Earlier {
        counted_ms: ship.hours.map(|h| i64::from(h) * 3_600_000),
        program: ship.program,
        approved_at: ship.approved_at,
        elsewhere: true,
    });
    let ended = shipped
        .as_ref()
        .map_or(ended, |ship| ship.approved_at.timestamp_millis());
    let earlier = shipped.clone().or_else(|| {
        previous.map(|row| Earlier {
            program: row.get("program"),
            counted_ms: row.get("counted_ms"),
            approved_at: row.get("decided_at"),
            elsewhere: false,
        })
    });
    let from = place.starts_at_ms.max(ended).max(now - time::MAX_WINDOW_MS);
    let (mut tx, ledger) = time::snapshot(state, user).await?;
    // The count knows about activity up to its cutoff. Later work isn't lost: it is still there for an update.
    let cutoff: Option<i64> = sqlx::query_scalar(
        "SELECT input_cutoff_ms FROM current_ledgers WHERE user_id = $1 AND policy_id = $2",
    )
    .bind(user)
    .bind(&ledger.policy_id)
    .fetch_optional(&mut *tx)
    .await?
    .flatten();
    let to = now.min(cutoff.unwrap_or(now));
    let spans = utc_days(from, to);
    let mut days: Vec<SentDay> = Vec::new();
    if !spans.is_empty() {
        time::check_boundary(&mut *tx, &ledger.policy_id, Span::new(from, to)).await?;
        let rows = overview::project_rows(&mut tx, user, &ledger, project, &spans).await?;
        days = spans
            .iter()
            .map(|span| SentDay {
                date: day(span.start),
                you_ms: 0,
                with_ms: 0,
                alone_ms: 0,
            })
            .collect();
        for row in rows {
            let day = &mut days[row.day];
            day.you_ms = row.counted_ms - row.with_agent_ms;
            day.with_ms = row.with_agent_ms;
            day.alone_ms = row.agent_alone_ms.unwrap_or(0);
        }
    }
    tx.commit().await?;
    let total: i64 = days.iter().map(|d| d.you_ms + d.with_ms).sum();
    if total < LEAST_MS {
        return Err(Problem::conflict(
            "nothing_new",
            match &earlier {
                Some(earlier) => format!(
                    "{}, and nothing has been counted since {}. The same work can't be sent twice. Make something new in it, and those hours can go in as an update.",
                    earlier.gave(project_name),
                    full_date(earlier.approved_at.timestamp_millis()),
                ),
                None => format!(
                    "Nothing has been counted on {project_name} since {} began on {}.",
                    place.name,
                    full_date(place.starts_at_ms),
                ),
            },
        ));
    }
    // Quiet days before the first work and after the last say nothing.
    let busy = |d: &SentDay| d.you_ms + d.with_ms + d.alone_ms > 0;
    let first = days.iter().position(busy).unwrap_or(0);
    let last = days.iter().rposition(busy).unwrap_or(0);
    let coverage = serde_json::to_value(ledger.evidence(project).0)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default();
    Ok(Figure {
        shown: Preview {
            from_ms: from,
            to_ms: to,
            total_ms: total,
            days: days[first..=last].to_vec(),
            earlier,
        },
        shipped,
        previous: previous.map(|row| row.get("id")),
        coverage,
        policy_id: ledger.policy_id,
        policy_digest: ledger.policy_digest,
        revision: ledger.revision,
    })
}

fn already_waiting(project: &str, program: Option<&str>) -> Problem {
    Problem::conflict(
        "already_waiting",
        format!(
            "{project} is already waiting{}. A project can only be in one place at a time.",
            program.map(|p| format!(" at {p}")).unwrap_or_default()
        ),
    )
}

#[derive(Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct PreviewQuery {
    pub project_id: Uuid,
    /// The repository link, to also find it when it was sent from another Tandem project.
    pub code_url: Option<String>,
}

async fn project_name(state: &AppState, user: Uuid, project: Uuid) -> Result<String> {
    sqlx::query_scalar("SELECT name FROM projects WHERE id = $1 AND user_id = $2")
        .bind(project)
        .bind(user)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(Problem::not_found)
}

fn takes_projects(place: &Place) -> Result<()> {
    if place.open {
        return Ok(());
    }
    Err(Problem::conflict(
        "closed",
        format!("{} isn't taking projects right now.", place.name),
    ))
}

/// What would be sent, before sending it.
#[utoipa::path(get, path = "/api/v1/programs/{slug}/preview", tag = "review", params(("slug" = String, Path), PreviewQuery),
    responses((status = 200, body = Preview), (status = 409, description = "Why it can't be sent: closed, hackclub_needed, not_eligible, already_waiting, declined or nothing_new.")),
    security(("session" = [])))]
pub async fn preview(
    State(state): State<AppState>,
    caller: Caller,
    Path(slug): Path<String>,
    Query(query): Query<PreviewQuery>,
) -> Result<Json<Preview>> {
    let user = caller.member()?;
    let place = place(&state.db, user, &slug).await?;
    takes_projects(&place)?;
    eligible(&state, user).await?;
    let name = project_name(&state, user, query.project_id).await?;
    // A link still being typed matches nothing yet.
    let key = query
        .code_url
        .as_deref()
        .and_then(|url| link(url, "code").ok())
        .map(|url| code_key(&url))
        .unwrap_or_default();
    let figure = figure(&state, user, &place, query.project_id, &name, &key, None).await?;
    Ok(Json(figure.shown))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectDetails {
    pub code_url: String,
    pub demo_url: String,
    /// One sentence about the project.
    pub about: String,
    /// 1 to 5 things a reviewer can try.
    pub features: Vec<String>,
    /// What is new since it was last approved. Needed for an update.
    #[serde(default)]
    pub whats_new: String,
    /// The maker says it isn't school work, paid work or made for another hackathon. Must be true.
    pub own_work: bool,
}

struct Checked {
    code_url: String,
    code_key: String,
    demo_url: String,
    about: String,
    features: Vec<String>,
    whats_new: String,
}

impl ProjectDetails {
    fn check(self) -> Result<Checked> {
        if !self.own_work {
            return Err(Problem::bad_request(
                "School work, paid work and projects for another hackathon can't be sent.",
            ));
        }
        let code = link(&self.code_url, "code")?;
        if !(1..=5).contains(&self.features.len()) {
            return Err(Problem::bad_request("Name 1 to 5 things to try."));
        }
        Ok(Checked {
            code_key: code_key(&code),
            code_url: code.into(),
            demo_url: link(&self.demo_url, "demo")?.into(),
            about: words(&self.about, "What it is", 3, 200)?,
            features: self
                .features
                .iter()
                .map(|f| words(f, "A thing to try", 3, 120))
                .collect::<Result<_>>()?,
            whats_new: words(&self.whats_new, "What is new", 0, 1000)?,
        })
    }
}

fn needs_news(figure: &Figure, details: &Checked) -> Result<()> {
    if figure.shown.earlier.is_some() && details.whats_new.chars().count() < 10 {
        return Err(Problem::bad_request(
            "Say what is new since it was last approved.",
        ));
    }
    Ok(())
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewSubmission {
    pub program: String,
    pub project_id: Uuid,
    pub details: ProjectDetails,
}

#[derive(Serialize, ToSchema)]
pub struct SubmissionId {
    pub id: Uuid,
}

/// Sends a project to a program, with a copy of the official figure that no longer moves.
#[utoipa::path(post, path = "/api/v1/submissions", tag = "review", request_body = NewSubmission,
    responses((status = 201, body = SubmissionId), (status = 409, description = "Why it can't be sent. See the preview.")),
    security(("session" = [])))]
pub async fn send(
    State(state): State<AppState>,
    caller: Caller,
    Json(new): Json<NewSubmission>,
) -> Result<(StatusCode, Json<SubmissionId>)> {
    let user = caller.member()?;
    let place = place(&state.db, user, &new.program).await?;
    takes_projects(&place)?;
    eligible(&state, user).await?;
    let name = project_name(&state, user, new.project_id).await?;
    let details = new.details.check()?;
    let figure = figure(
        &state,
        user,
        &place,
        new.project_id,
        &name,
        &details.code_key,
        None,
    )
    .await?;
    needs_news(&figure, &details)?;
    let id = Uuid::new_v4();
    let mut tx = state.db.begin().await?;
    sqlx::query(
        "INSERT INTO submissions (id, program_id, user_id, project_id, project_name, code_url, code_key, demo_url, about,
           features, previous_id, whats_new, from_ms, to_ms, total_ms, days, coverage, policy_id, policy_digest, revision, shipped)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, $20, $21)",
    )
    .bind(id)
    .bind(place.id)
    .bind(user)
    .bind(new.project_id)
    .bind(&name)
    .bind(&details.code_url)
    .bind(&details.code_key)
    .bind(&details.demo_url)
    .bind(&details.about)
    .bind(&details.features)
    .bind(figure.previous)
    .bind(match figure.shown.earlier {
        Some(_) => details.whats_new.as_str(),
        None => "",
    })
    .bind(figure.shown.from_ms)
    .bind(figure.shown.to_ms)
    .bind(figure.shown.total_ms)
    .bind(sqlx::types::Json(&figure.shown.days))
    .bind(&figure.coverage)
    .bind(&figure.policy_id)
    .bind(&figure.policy_digest)
    .bind(figure.revision)
    .bind(figure.shipped.as_ref().map(sqlx::types::Json))
    .execute(&mut *tx)
    .await
    .map_err(|error| taken(error, &name))?;
    checks::ask(&mut tx, id, 1).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(SubmissionId { id })))
}

/// Two sends at the same moment: the second one meets the first.
fn taken(error: sqlx::Error, project: &str) -> Problem {
    match error {
        sqlx::Error::Database(error) if error.is_unique_violation() => {
            already_waiting(project, None)
        }
        error => error.into(),
    }
}

#[derive(Serialize, ToSchema)]
pub struct Sent {
    pub id: Uuid,
    pub project_id: Uuid,
    pub project_name: String,
    pub program: String,
    /// waiting, held, fixes, approved or declined.
    pub state: String,
    pub total_ms: i64,
    /// The hours the program gave it. Null until it is approved.
    pub counted_ms: Option<i64>,
    pub sent_at: DateTime<Utc>,
    /// An answer you haven't opened.
    pub unread: bool,
}

/// What a maker sees of their own project. The answer is left out until it has settled.
const SENT: &str =
    "SELECT s.*, p.name AS program, p.slug, submission_shown(s.state, s.decided_at) AS shown
     FROM submissions s JOIN programs p ON p.id = s.program_id";

fn sent_row(row: &sqlx::postgres::PgRow) -> Sent {
    let state: String = row.get("shown");
    Sent {
        id: row.get("id"),
        project_id: row.get("project_id"),
        project_name: row.get("project_name"),
        program: row.get("program"),
        total_ms: row.get("total_ms"),
        counted_ms: (state == "approved")
            .then(|| row.get("counted_ms"))
            .flatten(),
        sent_at: row.get("sent_at"),
        unread: state != "waiting" && row.get::<Option<DateTime<Utc>>, _>("seen_at").is_none(),
        state,
    }
}

/// The projects you sent, newest first.
#[utoipa::path(get, path = "/api/v1/submissions", tag = "review", responses((status = 200, body = Vec<Sent>)),
    security(("session" = [])))]
pub async fn sent(State(state): State<AppState>, caller: Caller) -> Result<Json<Vec<Sent>>> {
    let sql = format!(
        "{SENT} WHERE s.user_id = $1 AND s.state <> 'withdrawn' ORDER BY s.sent_at DESC LIMIT 200"
    );
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(caller.member()?)
        .fetch_all(&state.db)
        .await?;
    Ok(Json(rows.iter().map(sent_row).collect()))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Cut {
    pub minutes: i64,
    pub why: String,
}

/// What came with an answer.
#[derive(Clone, Debug, Default, Serialize, Deserialize, ToSchema)]
pub struct AnswerDetail {
    /// For each thing to try, whether it worked. Empty when nobody tried.
    pub works: Vec<bool>,
    /// Time taken off, and why.
    pub cuts: Vec<Cut>,
    /// What the maker is asked to change.
    pub fixes: Vec<String>,
    /// The maker's response to a hold. Other actions never have one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct Told {
    /// hold, release, fixes, approve or agree. `agree` is two people not accepting it.
    pub action: Action,
    pub message: String,
    pub detail: AnswerDetail,
    pub at: DateTime<Utc>,
}

#[derive(Serialize, ToSchema)]
pub struct Opened {
    pub handle: String,
    pub at: DateTime<Utc>,
}

#[derive(Serialize, ToSchema)]
pub struct SentProject {
    #[serde(flatten)]
    pub sent: Sent,
    /// Required to reply to the current question.
    pub version: i32,
    pub about: String,
    pub code_url: String,
    pub demo_url: String,
    pub features: Vec<String>,
    pub whats_new: String,
    pub from_ms: i64,
    pub to_ms: i64,
    /// Null after you took the day by day detail back.
    pub days: Option<Vec<SentDay>>,
    pub earlier: Option<Earlier>,
    /// Every answer so far, oldest first.
    pub answers: Vec<Told>,
    /// Who opened it, and when they last did.
    pub opened: Vec<Opened>,
}

fn days_of(row: &sqlx::postgres::PgRow) -> Option<Vec<SentDay>> {
    row.get::<Option<sqlx::types::Json<Vec<SentDay>>>, _>("days")
        .map(|days| days.0)
}

/// What the sent time starts after: an approval outside Tandem that was written down with it, or the one here.
async fn earlier(db: impl PgExecutor<'_>, sent: &sqlx::postgres::PgRow) -> Result<Option<Earlier>> {
    if let Some(shipped) = sent.get::<Option<sqlx::types::Json<Earlier>>, _>("shipped") {
        return Ok(Some(shipped.0));
    }
    let Some(id) = sent.get::<Option<Uuid>, _>("previous_id") else {
        return Ok(None);
    };
    let row = sqlx::query(
        "SELECT p.name AS program, s.counted_ms, s.decided_at FROM submissions s JOIN programs p ON p.id = s.program_id
         WHERE s.id = $1 AND s.state = 'approved'",
    )
    .bind(id)
    .fetch_optional(db)
    .await?;
    Ok(row.map(|row| Earlier {
        program: row.get("program"),
        counted_ms: row.get("counted_ms"),
        approved_at: row.get("decided_at"),
        elsewhere: false,
    }))
}

#[utoipa::path(get, path = "/api/v1/submissions/{id}", tag = "review", params(("id" = Uuid, Path)),
    responses((status = 200, body = SentProject)), security(("session" = [])))]
pub async fn sent_one(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
) -> Result<Json<SentProject>> {
    let user = caller.member()?;
    let sql = format!("{SENT} WHERE s.id = $1 AND s.user_id = $2 AND s.state <> 'withdrawn'");
    let row = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .bind(user)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(Problem::not_found)?;
    let sent = sent_row(&row);
    if sent.unread {
        sqlx::query("UPDATE submissions SET seen_at = now() WHERE id = $1 AND version = $2")
            .bind(id)
            .bind(row.get::<i32, _>("version"))
            .execute(&state.db)
            .await?;
    }
    let answers = sqlx::query(
        "SELECT action, message, detail, answered_at FROM submission_answers
         WHERE submission_id = $1 AND undone_at IS NULL AND (action IN ('hold','release') OR (action IN ('fixes', 'approve', 'agree')
           AND answered_at <= now() - interval '5 minutes')) ORDER BY id",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await?;
    let opened = sqlx::query(
        "SELECT u.handle, v.last_at FROM submission_views v JOIN users u ON u.id = v.reviewer_id
         WHERE v.submission_id = $1 ORDER BY v.last_at DESC",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(SentProject {
        sent,
        version: row.get("version"),
        about: row.get("about"),
        code_url: row.get("code_url"),
        demo_url: row.get("demo_url"),
        features: row.get("features"),
        whats_new: row.get("whats_new"),
        from_ms: row.get("from_ms"),
        to_ms: row.get("to_ms"),
        days: days_of(&row),
        earlier: earlier(&state.db, &row).await?,
        answers: answers
            .iter()
            .map(|row| Told {
                action: Action::read(row.get("action")),
                message: row.get("message"),
                detail: detail_of(row),
                at: row.get("answered_at"),
            })
            .collect(),
        opened: opened
            .iter()
            .map(|row| Opened {
                handle: row.get("handle"),
                at: row.get("last_at"),
            })
            .collect(),
    }))
}

fn detail_of(row: &sqlx::postgres::PgRow) -> AnswerDetail {
    row.get::<sqlx::types::Json<AnswerDetail>, _>("detail").0
}

fn being_answered() -> Problem {
    Problem::conflict(
        "being_answered",
        "Someone is answering this right now. Look again in a few minutes.",
    )
}

/// Takes a waiting project back. After an answer, removes only the day by day detail: the answer and the total stay.
#[utoipa::path(delete, path = "/api/v1/submissions/{id}", tag = "review", params(("id" = Uuid, Path)),
    responses((status = 204), (status = 409, description = "being_answered")), security(("session" = [])))]
pub async fn take_back(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
) -> Result<StatusCode> {
    let user = caller.member()?;
    let mut tx = state.db.begin().await?;
    let row = sqlx::query(
        "SELECT state, submission_shown(state, decided_at) AS shown FROM submissions
         WHERE id = $1 AND user_id = $2 AND state <> 'withdrawn' FOR UPDATE",
    )
    .bind(id)
    .bind(user)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(Problem::not_found)?;
    let stored: String = row.get("state");
    let sql = match (stored.as_str(), row.get::<String, _>("shown").as_str()) {
        ("waiting" | "second" | "held", _) | (_, "fixes") => {
            "UPDATE submissions SET state = 'withdrawn', days = NULL, decided_at = NULL, version = version + 1 WHERE id = $1"
        }
        (_, "waiting") => return Err(being_answered()),
        _ => "UPDATE submissions SET days = NULL WHERE id = $1",
    };
    sqlx::query(sql).bind(id).execute(&mut *tx).await?;
    checks::forget(&mut tx, id).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Resend {
    /// What was changed, for whoever looks next.
    pub note: String,
    pub details: ProjectDetails,
}

/// Sends a project back after fixing it. The time is counted again, so work on the fixes is in it.
#[utoipa::path(post, path = "/api/v1/submissions/{id}/resend", tag = "review", params(("id" = Uuid, Path)),
    request_body = Resend, responses((status = 204), (status = 409, description = "not_asked: nobody asked for fixes.")),
    security(("session" = [])))]
pub async fn send_again(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
    Json(again): Json<Resend>,
) -> Result<StatusCode> {
    let user = caller.member()?;
    let sql = format!("{SENT} WHERE s.id = $1 AND s.user_id = $2 AND s.state <> 'withdrawn'");
    let row = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .bind(user)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(Problem::not_found)?;
    if row.get::<String, _>("shown") != "fixes" {
        return Err(Problem::conflict(
            "not_asked",
            "Nobody has asked for fixes on this one.",
        ));
    }
    eligible(&state, user).await?;
    let place = place(&state.db, user, row.get("slug")).await?;
    let name: String = row.get("project_name");
    let note = words(&again.note, "What you fixed", 3, 1000)?;
    let details = again.details.check()?;
    let figure = figure(
        &state,
        user,
        &place,
        row.get("project_id"),
        &name,
        &details.code_key,
        Some(id),
    )
    .await?;
    needs_news(&figure, &details)?;
    let mut tx = state.db.begin().await?;
    let done = sqlx::query(
        "UPDATE submissions SET code_url = $3, code_key = $4, demo_url = $5, about = $6, features = $7, previous_id = $8,
           whats_new = $9, fix_note = $10, from_ms = $11, to_ms = $12, total_ms = $13, days = $14, coverage = $15,
           policy_id = $16, policy_digest = $17, revision = $18, shipped = $19, state = 'waiting', round = round + 1,
           version = version + 1, sent_at = now(), decided_at = NULL, seen_at = NULL
         WHERE id = $1 AND version = $2",
    )
    .bind(id)
    .bind(row.get::<i32, _>("version"))
    .bind(&details.code_url)
    .bind(&details.code_key)
    .bind(&details.demo_url)
    .bind(&details.about)
    .bind(&details.features)
    .bind(figure.previous)
    .bind(match figure.shown.earlier {
        Some(_) => details.whats_new.as_str(),
        None => "",
    })
    .bind(&note)
    .bind(figure.shown.from_ms)
    .bind(figure.shown.to_ms)
    .bind(figure.shown.total_ms)
    .bind(sqlx::types::Json(&figure.shown.days))
    .bind(&figure.coverage)
    .bind(&figure.policy_id)
    .bind(&figure.policy_digest)
    .bind(figure.revision)
    .bind(figure.shipped.as_ref().map(sqlx::types::Json))
    .execute(&mut *tx)
    .await
    .map_err(|error| taken(error, &name))?;
    if done.rows_affected() == 0 {
        return Err(changed());
    }
    checks::ask(&mut tx, id, row.get::<i32, _>("round") + 1).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

fn changed() -> Problem {
    Problem::conflict(
        "changed",
        "This changed while you were looking at it. Here is how it stands now.",
    )
}

// Answering.

#[derive(Serialize, ToSchema)]
pub struct QueueItem {
    pub id: Uuid,
    pub program_slug: String,
    pub program: String,
    pub project_name: String,
    /// The maker's handle.
    pub maker: String,
    pub about: String,
    /// first, update, fixes, second, asked (hold) or replied (maker gave context).
    pub kind: String,
    pub state: String,
    pub total_ms: i64,
    /// Of the total, while an agent was running too. Null once the maker took the detail back.
    pub with_ms: Option<i64>,
    pub counted_ms: Option<i64>,
    pub sent_at: DateTime<Utc>,
    pub decided_at: Option<DateTime<Utc>>,
}

#[derive(Serialize, ToSchema)]
pub struct Queue {
    /// Waiting for you, the longest first.
    pub waiting: Vec<QueueItem>,
    /// You would not accept these. Someone else has to agree.
    pub proposed: Vec<QueueItem>,
    /// Paused for investigation, outside the ordinary review rotation.
    pub held: Vec<QueueItem>,
    /// The last 30 answers.
    pub answered: Vec<QueueItem>,
}

const ITEM: &str = "SELECT s.id, p.slug, p.name AS program, s.project_name, u.handle, s.about, s.state, s.total_ms, s.counted_ms,
       s.sent_at, s.decided_at,
       CASE WHEN s.state = 'held' THEN
              (SELECT CASE WHEN a.detail->>'reply' IS NULL THEN 'asked' ELSE 'replied' END
                 FROM submission_answers a WHERE a.submission_id = s.id AND a.action = 'hold' ORDER BY a.id DESC LIMIT 1)
            WHEN s.state = 'second' THEN 'second' WHEN s.round > 1 THEN 'fixes'
            WHEN s.previous_id IS NOT NULL OR s.shipped IS NOT NULL THEN 'update' ELSE 'first' END AS kind,
       (SELECT sum((d->>'with_ms')::bigint)::bigint FROM jsonb_array_elements(s.days) d) AS with_ms,
       submission_proposed(s.id, $1) AS mine
     FROM submissions s JOIN programs p ON p.id = s.program_id JOIN users u ON u.id = s.user_id
     JOIN program_members m ON m.program_id = s.program_id AND m.user_id = $1
     WHERE s.user_id <> $1";

fn item(row: &sqlx::postgres::PgRow) -> QueueItem {
    QueueItem {
        id: row.get("id"),
        program_slug: row.get("slug"),
        program: row.get("program"),
        project_name: row.get("project_name"),
        maker: row.get("handle"),
        about: row.get("about"),
        kind: row.get("kind"),
        state: row.get("state"),
        total_ms: row.get("total_ms"),
        with_ms: row.get("with_ms"),
        counted_ms: row.get("counted_ms"),
        sent_at: row.get("sent_at"),
        decided_at: row.get("decided_at"),
    }
}

/// What needs an answer in the programs you review for. Your own projects are never in it.
#[utoipa::path(get, path = "/api/v1/review", tag = "review", responses((status = 200, body = Queue)),
    security(("session" = [])))]
pub async fn queue(State(state): State<AppState>, caller: Caller) -> Result<Json<Queue>> {
    let user = caller.member()?;
    let open = format!("{ITEM} AND s.state IN ('waiting', 'second') ORDER BY s.sent_at LIMIT 500");
    let held = format!("{ITEM} AND s.state = 'held' ORDER BY s.sent_at LIMIT 500");
    let done = format!(
        "{ITEM} AND s.state IN ('fixes', 'approved', 'declined') ORDER BY s.decided_at DESC LIMIT 30"
    );
    // One snapshot: a project moving to or from a hold cannot disappear or show up twice.
    let sql = format!(
        "({open}) UNION ALL ({held}) UNION ALL ({done}) ORDER BY decided_at DESC NULLS FIRST, sent_at, id"
    );
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(user)
        .fetch_all(&state.db)
        .await?;
    let mut queue = Queue {
        waiting: vec![],
        proposed: vec![],
        held: vec![],
        answered: vec![],
    };
    for row in &rows {
        let group = match row.get::<&str, _>("state") {
            "held" => &mut queue.held,
            "second" if row.get("mine") => &mut queue.proposed,
            "waiting" | "second" => &mut queue.waiting,
            _ => &mut queue.answered,
        };
        group.push(item(row));
    }
    Ok(Json(queue))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Hold,
    Release,
    Approve,
    /// Asks the maker for changes.
    Fixes,
    /// Would not accept it. Nothing happens until someone else agrees.
    Decline,
    /// Agrees that it isn't accepted.
    Agree,
    /// Doesn't agree, so it goes back to waiting.
    Disagree,
}

impl Action {
    fn text(self) -> &'static str {
        match self {
            Action::Hold => "hold",
            Action::Release => "release",
            Action::Approve => "approve",
            Action::Fixes => "fixes",
            Action::Decline => "decline",
            Action::Agree => "agree",
            Action::Disagree => "disagree",
        }
    }

    fn read(text: &str) -> Action {
        match text {
            "hold" => Action::Hold,
            "release" => Action::Release,
            "approve" => Action::Approve,
            "fixes" => Action::Fixes,
            "decline" => Action::Decline,
            "agree" => Action::Agree,
            _ => Action::Disagree,
        }
    }

    /// The state it answers, and the state it leads to.
    fn moves(self) -> (&'static str, &'static str) {
        match self {
            Action::Hold => ("waiting", "held"),
            Action::Release => ("held", "waiting"),
            Action::Approve => ("waiting", "approved"),
            Action::Fixes => ("waiting", "fixes"),
            Action::Decline => ("waiting", "second"),
            Action::Agree => ("second", "declined"),
            Action::Disagree => ("second", "waiting"),
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct Answered {
    /// Who answered. Null when they have since left Tandem.
    pub by: Option<String>,
    pub mine: bool,
    pub action: Action,
    pub message: String,
    pub detail: AnswerDetail,
    pub round: i32,
    pub at: DateTime<Utc>,
}

#[derive(Serialize, ToSchema)]
pub struct Case {
    pub id: Uuid,
    pub program: String,
    pub project_name: String,
    /// The maker's handle.
    pub maker: String,
    pub about: String,
    pub code_url: String,
    pub demo_url: String,
    pub features: Vec<String>,
    pub from_ms: i64,
    pub to_ms: i64,
    pub total_ms: i64,
    /// Null once the maker took the detail back.
    pub days: Option<Vec<SentDay>>,
    /// supported, limited, inconsistent or unavailable. How well the records cover the time, never a verdict.
    pub coverage: String,
    pub policy_id: String,
    pub revision: String,
    /// Hack Club verified the maker. Null when this server doesn't use Hack Club sign-in.
    pub verified: Option<bool>,
    /// What it was approved for before. None of that time is in the total.
    pub earlier: Option<Earlier>,
    pub whats_new: String,
    /// What the maker says they fixed.
    pub fix_note: String,
    pub state: String,
    pub counted_ms: Option<i64>,
    pub round: i32,
    /// Send this with your answer.
    pub version: i32,
    pub sent_at: DateTime<Utc>,
    /// Every answer that still stands, oldest first.
    pub answers: Vec<Answered>,
    /// You can still take your last answer back.
    pub can_undo: bool,
}

/// One project, for someone who reviews for its program. Opening it is noted, and the maker can see that.
#[utoipa::path(get, path = "/api/v1/review/{id}", tag = "review", params(("id" = Uuid, Path)),
    responses((status = 200, body = Case)), security(("session" = [])))]
pub async fn case(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
) -> Result<Json<Case>> {
    let user = caller.member()?;
    let row = sqlx::query(
        "SELECT s.*, p.name AS program, u.handle FROM submissions s JOIN programs p ON p.id = s.program_id
         JOIN users u ON u.id = s.user_id JOIN program_members m ON m.program_id = s.program_id AND m.user_id = $2
         WHERE s.id = $1",
    )
    .bind(id)
    .bind(user)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(Problem::not_found)?;
    not_yours(row.get("user_id"), user)?;
    let stands: String = row.get("state");
    if stands == "withdrawn" {
        return Err(gone());
    }
    record_view(&state.db, id, user).await?;
    let answers = sqlx::query(
        "SELECT u.handle, a.reviewer_id, a.action, a.message, a.detail, a.round, a.answered_at,
                a.answered_at > now() - interval '5 minutes' AS fresh
         FROM submission_answers a LEFT JOIN users u ON u.id = a.reviewer_id
         WHERE a.submission_id = $1 AND a.undone_at IS NULL ORDER BY a.id",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await?;
    let answers_given: Vec<Answered> = answers
        .iter()
        .map(|row| Answered {
            by: row.get("handle"),
            mine: row.get::<Option<Uuid>, _>("reviewer_id") == Some(user),
            action: Action::read(row.get("action")),
            message: row.get("message"),
            detail: detail_of(row),
            round: row.get("round"),
            at: row.get("answered_at"),
        })
        .collect();
    let can_undo = answers_given
        .last()
        .zip(answers.last())
        .is_some_and(|(last, row)| {
            last.mine
                && !matches!(last.action, Action::Hold | Action::Release)
                && last.action.moves().1 == stands
                && (row.get("fresh") || last.action == Action::Decline)
        });
    let verified = match state.hackclub {
        Some(_) => Some(
            hackclub::linked(&state.db, row.get("user_id"))
                .await?
                .is_some_and(|l| l.verification_status.as_deref() == Some("verified")),
        ),
        None => None,
    };
    Ok(Json(Case {
        id,
        program: row.get("program"),
        project_name: row.get("project_name"),
        maker: row.get("handle"),
        about: row.get("about"),
        code_url: row.get("code_url"),
        demo_url: row.get("demo_url"),
        features: row.get("features"),
        from_ms: row.get("from_ms"),
        to_ms: row.get("to_ms"),
        total_ms: row.get("total_ms"),
        days: days_of(&row),
        coverage: row.get("coverage"),
        policy_id: row.get("policy_id"),
        revision: format!("rev_{}", row.get::<i64, _>("revision")),
        verified,
        earlier: earlier(&state.db, &row).await?,
        whats_new: row.get("whats_new"),
        fix_note: row.get("fix_note"),
        counted_ms: row.get("counted_ms"),
        round: row.get("round"),
        version: row.get("version"),
        sent_at: row.get("sent_at"),
        state: stands,
        answers: answers_given,
        can_undo,
    }))
}

async fn record_view(db: &PgPool, id: Uuid, user: Uuid) -> Result<()> {
    sqlx::query(
        "INSERT INTO submission_views (submission_id, reviewer_id) VALUES ($1, $2)
         ON CONFLICT (submission_id, reviewer_id) DO UPDATE SET last_at = now()",
    )
    .bind(id)
    .bind(user)
    .execute(db)
    .await?;
    Ok(())
}

/// A comparison only covers the submitted project and its original, half-open time window.
#[derive(Serialize, ToSchema)]
pub struct ReviewEvidence {
    pub version: i32,
    /// Other makers using this repository in this program. Team projects are legitimate.
    pub other_makers: i64,
    /// Same maker, project or repository, with previously approved time in this window.
    pub overlaps_approval: bool,
    /// Missing when the figures cannot be compared reliably.
    pub recount: Option<Recount>,
    /// How far the checks that run after sending got.
    pub checks: Vec<CheckRun>,
    /// What stands out, the most serious first. None of it is a verdict.
    pub findings: Vec<ReviewFinding>,
    pub code: Option<CodeFacts>,
    /// Hack Club's approved projects with the same repository or demo, or by the same maker. Null when this Tandem
    /// doesn't read the list.
    pub ships: Option<Vec<Ship>>,
    pub ships_checked_at: Option<DateTime<Utc>>,
}

#[derive(Serialize, ToSchema)]
pub struct ReviewFinding {
    #[serde(flatten)]
    pub finding: Finding,
    /// Proven invalid duration only. Timing similarity cannot establish any amount; null is not zero.
    pub affected_ms: Option<i64>,
    /// Counted time on the indicated UTC dates for context only. Never a suggested deduction.
    pub context_day_ms: Option<i64>,
}

/// A day is a search location, not a measure of how many credited minutes are contradicted.
fn for_review(mut finding: Finding, days: &[SentDay]) -> ReviewFinding {
    finding.off = false;
    let mut selected = days
        .iter()
        .filter(|d| finding.days.contains(&d.date))
        .peekable();
    let context_day_ms = if matches!(
        finding.weight,
        checks::Weight::Conflict | checks::Weight::Ask
    ) && selected.peek().is_some()
    {
        Some(selected.map(|d| d.you_ms + d.with_ms).sum())
    } else {
        None
    };
    ReviewFinding {
        finding,
        affected_ms: None,
        context_day_ms,
    }
}

#[derive(Serialize, ToSchema)]
pub struct Recount {
    pub total_ms: i64,
    pub as_of: DateTime<Utc>,
    /// Changed totals on previously shared UTC dates only.
    pub changed_days: Vec<String>,
}

/// What was checked about one opened project. Never load a maker's ledger for a queue.
#[utoipa::path(get, path = "/api/v1/review/{id}/evidence", tag = "review", params(("id" = Uuid, Path)),
    responses((status = 200, body = ReviewEvidence)), security(("session" = [])))]
pub async fn evidence(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
) -> Result<Json<ReviewEvidence>> {
    let reviewer = caller.member()?;
    let mut tx = state.db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let row = sqlx::query(
        "SELECT s.*, (SELECT input_cutoff_ms FROM current_ledgers WHERE user_id = s.user_id AND policy_id = s.policy_id) AS latest_cutoff,
            EXISTS (SELECT 1 FROM dirty_users WHERE user_id = s.user_id) AS pending,
            (SELECT count(DISTINCT o.user_id) FROM submissions o WHERE o.program_id = s.program_id AND o.code_key = s.code_key
              AND o.user_id <> s.user_id AND o.state <> 'withdrawn') AS other_makers,
            EXISTS (SELECT 1 FROM submissions o WHERE o.user_id = s.user_id AND o.id <> s.id AND o.state = 'approved'
              AND (o.project_id = s.project_id OR o.code_key = s.code_key) AND o.to_ms > s.from_ms AND o.from_ms < s.to_ms) AS overlaps
         FROM submissions s JOIN program_members m ON m.program_id = s.program_id AND m.user_id = $2
         WHERE s.id = $1 AND s.state <> 'withdrawn' AND s.days IS NOT NULL",
    ).bind(id).bind(reviewer).fetch_optional(&mut *tx).await?.ok_or_else(Problem::not_found)?;
    let user = row.get("user_id");
    not_yours(user, reviewer)?;
    let from = row.get("from_ms");
    let to = row.get("to_ms");
    let policy: String = row.get("policy_id");
    let mut recount = None;
    if !row.get::<bool, _>("pending")
        && policy == state.config.policy.id
        && row
            .get::<Option<i64>, _>("latest_cutoff")
            .is_some_and(|cutoff| cutoff >= to)
    {
        let ledger = time::read_ledger(&mut *tx, user, &policy, None).await?;
        if ledger.policy_digest == row.get::<String, _>("policy_digest") {
            time::check_boundary(&mut *tx, &policy, Span::new(from, to)).await?;
            let spans = utc_days(from, to);
            let rows =
                overview::project_rows(&mut tx, user, &ledger, row.get("project_id"), &spans)
                    .await?;
            let mut by_day = vec![0; spans.len()];
            for r in rows {
                by_day[r.day] = r.counted_ms;
            }
            let saved = days_of(&row).unwrap_or_default();
            let changed_days = spans
                .iter()
                .zip(&by_day)
                .filter_map(|(span, ms)| {
                    let date = day(span.start);
                    let i = saved.binary_search_by(|d| d.date.cmp(&date)).ok()?;
                    (saved[i].you_ms + saved[i].with_ms != *ms).then_some(date)
                })
                .collect();
            recount = Some(Recount {
                total_ms: by_day.iter().sum(),
                as_of: ledger.as_of,
                changed_days,
            });
        }
    }
    let stored = checks::stored(&mut tx, id).await?;
    let mut findings = stored.findings;
    let (mut ships, mut ships_checked_at) = (None, None);
    if state.config.ships_url.is_some() {
        let names = code_names(&mut tx, id, row.get("code_key")).await?;
        let demo = url::Url::parse(row.get("demo_url"))
            .map(|u| ships::demo_key(&u))
            .unwrap_or_default();
        let found = ships::related(&mut *tx, user, &names, &demo).await?;
        ships_checked_at = ships::checked_at(&mut *tx).await?;
        findings.extend(ships::findings(&found, from, ships_checked_at));
        ships = Some(found);
    }
    findings.sort_by_key(|f| f.weight);
    let days = days_of(&row).unwrap_or_default();
    let findings = findings
        .into_iter()
        .map(|finding| for_review(finding, &days))
        .collect();
    tx.commit().await?;
    record_view(&state.db, id, reviewer).await?;
    Ok(Json(ReviewEvidence {
        checks: stored.runs,
        findings,
        code: stored.code,
        ships,
        ships_checked_at,
        version: row.get("version"),
        other_makers: row.get("other_makers"),
        overlaps_approval: row.get("overlaps"),
        recount,
    }))
}

fn not_yours(maker: Uuid, reviewer: Uuid) -> Result<()> {
    if maker == reviewer {
        return Err(Problem::forbidden(
            "This one is yours, so someone else answers it.",
        ));
    }
    Ok(())
}

fn gone() -> Problem {
    Problem::new(
        StatusCode::NOT_FOUND,
        "taken_back",
        "The maker took this one back.",
    )
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewAnswer {
    /// The `version` you were looking at.
    pub version: i32,
    pub action: Action,
    /// What the maker reads. For `decline`, once someone agrees. Not needed to agree.
    #[serde(default)]
    pub message: String,
    /// For each thing to try, whether it worked. An approval needs all of them to.
    #[serde(default)]
    pub works: Vec<bool>,
    /// Time you take off when approving, each with its reason.
    #[serde(default)]
    pub cuts: Vec<Cut>,
    /// 1 to 8 things to change, when asking for fixes.
    #[serde(default)]
    pub fixes: Vec<String>,
}

struct Locked {
    state: String,
    version: i32,
    round: i32,
    row: sqlx::postgres::PgRow,
}

/// The project, held until this answer is written, if the caller may answer it.
async fn lock(tx: &mut PgConnection, id: Uuid, user: Uuid) -> Result<Locked> {
    let row = sqlx::query(
        "SELECT s.* FROM submissions s JOIN program_members m ON m.program_id = s.program_id AND m.user_id = $2
         WHERE s.id = $1 FOR UPDATE OF s",
    )
    .bind(id)
    .bind(user)
    .fetch_optional(tx)
    .await?
    .ok_or_else(Problem::not_found)?;
    not_yours(row.get("user_id"), user)?;
    let state: String = row.get("state");
    if state == "withdrawn" {
        return Err(gone());
    }
    Ok(Locked {
        state,
        version: row.get("version"),
        round: row.get("round"),
        row,
    })
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct HoldReply {
    pub version: i32,
    pub message: String,
}

/// Only the maker can add context. A reply changes the version so a reviewer cannot miss it when releasing.
#[utoipa::path(post, path = "/api/v1/submissions/{id}/reply", tag = "review", params(("id" = Uuid, Path)),
    request_body = HoldReply, responses((status = 204)), security(("session" = [])))]
pub async fn reply(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
    Json(body): Json<HoldReply>,
) -> Result<StatusCode> {
    let user = caller.member()?;
    let message = words(&body.message, "Your reply", 3, 2000)?;
    let mut tx = state.db.begin().await?;
    let changed_rows = sqlx::query(
        "UPDATE submissions SET version = version + 1, seen_at = now()
         WHERE id = $1 AND user_id = $2 AND version = $3 AND state = 'held'",
    )
    .bind(id)
    .bind(user)
    .bind(body.version)
    .execute(&mut *tx)
    .await?;
    if changed_rows.rows_affected() != 1 {
        return Err(changed());
    }
    let saved = sqlx::query(
        "UPDATE submission_answers SET detail = jsonb_set(detail, '{reply}', to_jsonb($2::text))
         WHERE id = (SELECT max(id) FROM submission_answers WHERE submission_id = $1 AND action = 'hold')
         AND detail->>'reply' IS NULL",
    ).bind(id).bind(message).execute(&mut *tx).await?;
    if saved.rows_affected() != 1 {
        return Err(changed());
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Holds and releases are immediate. Ordinary decisions have a five-minute undo window.
#[utoipa::path(post, path = "/api/v1/review/{id}/answer", tag = "review", params(("id" = Uuid, Path)),
    request_body = ReviewAnswer, responses((status = 204),
        (status = 409, description = "changed: someone else got there first. same_person: not accepting takes two people. already_shipped: this time was approved elsewhere.")),
    security(("session" = [])))]
pub async fn give_answer(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
    Json(answer): Json<ReviewAnswer>,
) -> Result<StatusCode> {
    let user = caller.member()?;
    let mut tx = state.db.begin().await?;
    let case = lock(&mut tx, id, user).await?;
    let (from, to) = answer.action.moves();
    if case.version != answer.version || case.state != from {
        return Err(changed());
    }
    let features: Vec<String> = case.row.get("features");
    if !answer.works.is_empty() && answer.works.len() != features.len() {
        return Err(Problem::bad_request("Say for each thing whether it works."));
    }
    let mut message = words(&answer.message, "Your note", 0, 2000)?;
    let mut detail = AnswerDetail {
        works: answer.works,
        ..Default::default()
    };
    let mut counted: Option<i64> = None;
    match answer.action {
        Action::Approve => {
            if detail.works.len() != features.len() || detail.works.contains(&false) {
                return Err(Problem::bad_request(
                    "Try everything first. It all has to work before you approve it.",
                ));
            }
            if message.is_empty() {
                return Err(Problem::bad_request("Write the maker a note."));
            }
            let total: i64 = case.row.get("total_ms");
            detail.cuts = cuts(&answer.cuts)?;
            let off: i64 = detail.cuts.iter().map(|cut| cut.minutes * 60_000).sum();
            if total - off < LEAST_MS {
                return Err(Problem::bad_request(
                    "That takes all of the time off. Ask for fixes or don't accept it instead.",
                ));
            }
            // The one check that has to hold at the very moment of approving.
            let twice: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM submissions WHERE user_id = $1 AND id <> $2 AND state = 'approved'
                   AND (project_id = $3 OR code_key = $4) AND to_ms > $5)",
            )
            .bind(case.row.get::<Uuid, _>("user_id"))
            .bind(id)
            .bind(case.row.get::<Uuid, _>("project_id"))
            .bind(case.row.get::<String, _>("code_key"))
            .bind(case.row.get::<i64, _>("from_ms"))
            .fetch_one(&mut *tx)
            .await?;
            if twice {
                return Err(Problem::conflict(
                    "already_shipped",
                    "Some of this time was approved somewhere else, so it can't be approved again.",
                ));
            }
            ships::must_be_fresh(&state, &mut *tx).await?;
            let maker: Uuid = case.row.get("user_id");
            let names = code_names(&mut tx, id, case.row.get("code_key")).await?;
            let ship = ships::line(&mut *tx, maker, &names).await?;
            if let Some(ship) = ship
                .filter(|s| s.approved_at.timestamp_millis() > case.row.get::<i64, _>("from_ms"))
            {
                return Err(Problem::conflict(
                    "already_shipped",
                    format!(
                        "{} approved this repository on {}, after this time starts, so some of it may be counted twice. Ask for fixes. When it comes back, it starts from that day.",
                        ship.program,
                        full_date(ship.approved_at.timestamp_millis())
                    ),
                ));
            }
            counted = Some(total - off);
        }
        Action::Fixes => {
            if !(1..=8).contains(&answer.fixes.len()) {
                return Err(Problem::bad_request("Name 1 to 8 things to fix."));
            }
            detail.fixes = answer
                .fixes
                .iter()
                .map(|fix| words(fix, "A fix", 3, 200))
                .collect::<Result<_>>()?;
        }
        Action::Decline => {
            if message.chars().count() < 10 {
                return Err(Problem::bad_request(
                    "Say why, so the maker and the second person can follow it.",
                ));
            }
        }
        Action::Hold | Action::Release => {
            if message.chars().count() < 20 {
                return Err(Problem::bad_request(
                    "Explain what you saw in at least 20 characters. The maker reads this.",
                ));
            }
            if answer.action == Action::Hold {
                let another: bool = sqlx::query_scalar(
                    "SELECT EXISTS (SELECT 1 FROM program_members WHERE program_id = $1 AND user_id NOT IN ($2, $3))",
                ).bind(case.row.get::<Uuid,_>("program_id")).bind(user).bind(case.row.get::<Uuid,_>("user_id"))
                    .fetch_one(&mut *tx).await?;
                if !another {
                    return Err(Problem::conflict(
                        "no_reviewer",
                        "Ask a lead to add another reviewer before placing a hold.",
                    ));
                }
            } else {
                let opener: Option<Uuid> = sqlx::query_scalar(
                    "SELECT reviewer_id FROM submission_answers WHERE submission_id = $1 AND action = 'hold'
                     ORDER BY id DESC LIMIT 1",
                ).bind(id).fetch_one(&mut *tx).await?;
                if opener == Some(user) {
                    return Err(Problem::conflict(
                        "same_person",
                        "Another reviewer must resolve this question.",
                    ));
                }
            }
        }
        Action::Agree | Action::Disagree => {
            let proposal = sqlx::query(
                "SELECT reviewer_id, message FROM submission_answers
                 WHERE submission_id = $1 AND action = 'decline' AND undone_at IS NULL ORDER BY id DESC LIMIT 1",
            )
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
            if proposal.get::<Option<Uuid>, _>("reviewer_id") == Some(user) {
                return Err(Problem::conflict(
                    "same_person",
                    "Not accepting a project takes two people. Someone else has to look.",
                ));
            }
            if answer.action == Action::Agree {
                // The maker reads the reason the two of them agreed on.
                message = proposal.get("message");
            }
        }
    }
    sqlx::query(
        "UPDATE submissions SET state = $2, counted_ms = $3, version = version + 1, seen_at = NULL,
           decided_at = CASE WHEN $2 IN ('approved', 'fixes', 'declined') THEN now() END WHERE id = $1",
    )
    .bind(id)
    .bind(to)
    .bind(counted)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO submission_answers (submission_id, round, reviewer_id, action, message, detail)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(case.round)
    .bind(user)
    .bind(answer.action.text())
    .bind(&message)
    .bind(sqlx::types::Json(&detail))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The repository as it was sent, and its name now when the check found it renamed.
async fn code_names(tx: &mut PgConnection, id: Uuid, key: String) -> Result<Vec<String>> {
    let now: Option<String> = sqlx::query_scalar(
        "SELECT facts->>'code' FROM submission_checks WHERE submission_id = $1 AND kind = 'code'",
    )
    .bind(id)
    .fetch_optional(tx)
    .await?
    .flatten();
    let mut names = vec![key];
    names.extend(now.filter(|now| *now != names[0]));
    Ok(names)
}

fn cuts(cuts: &[Cut]) -> Result<Vec<Cut>> {
    if cuts.len() > 10 {
        return Err(Problem::bad_request("Ten cuts are the most."));
    }
    cuts.iter()
        .map(|cut| {
            if !(1..=60_000).contains(&cut.minutes) {
                return Err(Problem::bad_request("Take off at least a minute."));
            }
            Ok(Cut {
                minutes: cut.minutes,
                why: words(&cut.why, "The reason for taking time off", 5, 300)?,
            })
        })
        .collect()
}

/// Takes your last answer back, before the maker is told. A proposal not to accept can go back until someone agrees.
#[utoipa::path(post, path = "/api/v1/review/{id}/undo", tag = "review", params(("id" = Uuid, Path)),
    responses((status = 204), (status = 409, description = "too_late")), security(("session" = [])))]
pub async fn undo(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
) -> Result<StatusCode> {
    let user = caller.member()?;
    let too_late = || {
        Problem::conflict(
            "too_late",
            "It's too late to take that back. The maker has been told, or someone else has answered since.",
        )
    };
    let mut tx = state.db.begin().await?;
    let case = lock(&mut tx, id, user).await?;
    let last = sqlx::query(
        "SELECT id, reviewer_id, action, answered_at > now() - interval '5 minutes' AS fresh
         FROM submission_answers WHERE submission_id = $1 AND undone_at IS NULL ORDER BY id DESC LIMIT 1",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(too_late)?;
    let action = Action::read(last.get("action"));
    let (from, to) = action.moves();
    if last.get::<Option<Uuid>, _>("reviewer_id") != Some(user)
        || matches!(action, Action::Hold | Action::Release)
        || case.state != to
        || !(last.get::<bool, _>("fresh") || action == Action::Decline)
    {
        return Err(too_late());
    }
    sqlx::query("UPDATE submission_answers SET undone_at = now() WHERE id = $1")
        .bind(last.get::<i64, _>("id"))
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "UPDATE submissions SET state = $2, counted_ms = NULL, decided_at = NULL, version = version + 1 WHERE id = $1",
    )
    .bind(id)
    .bind(from)
    .execute(&mut *tx)
    .await
    .map_err(|_| too_late())?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_repository_has_one_key_however_it_is_typed() {
        let key = |url: &str| code_key(&link(url, "code").unwrap());
        for url in [
            "https://github.com/Juno/Kelp-Radio",
            "https://www.github.com/juno/kelp-radio.git",
            "https://github.com/juno/kelp-radio/",
            "https://github.com/juno/kelp-radio/tree/main/src?tab=readme#top",
        ] {
            assert_eq!(key(url), "github.com/juno/kelp-radio", "{url}");
        }
        assert_ne!(
            key("https://gitlab.com/a/b/c"),
            key("https://gitlab.com/a/b")
        );
        for bad in [
            "http://github.com/a/b",
            "https://me:pw@github.com/a/b",
            "https://localhost/a",
            "javascript:alert(1)",
            "",
        ] {
            assert!(link(bad, "code").is_err(), "{bad}");
        }
    }

    #[test]
    fn days_are_cut_at_utc_midnight_and_cover_the_window_once() {
        let days = utc_days(DAY_MS - 10, 2 * DAY_MS + 5);
        assert_eq!(
            days.iter().map(|d| (d.start, d.end)).collect::<Vec<_>>(),
            [
                (DAY_MS - 10, DAY_MS),
                (DAY_MS, 2 * DAY_MS),
                (2 * DAY_MS, 2 * DAY_MS + 5)
            ]
        );
        assert!(utc_days(5, 5).is_empty());
        assert!(utc_days(6, 5).is_empty());
    }

    #[test]
    fn time_is_written_the_way_people_say_it() {
        assert_eq!(hours(59 * 60_000 + 59_999), "59m");
        assert_eq!(hours(4 * 3_600_000), "4h");
        assert_eq!(hours(9 * 3_600_000 + 55 * 60_000), "9h 55m");
        assert_eq!(full_date(1_764_547_200_000), "Dec 1, 2025");
    }
}
