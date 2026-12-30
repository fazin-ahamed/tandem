// SPDX-License-Identifier: AGPL-3.0-only
//! Hack Club's public list of approved projects, copied here so that a project approved somewhere else can only be sent
//! as an update. The copy leaves out names, pictures, countries and descriptions, and Slack IDs are kept as digests.

use super::{Finding, Weight};
use crate::AppState;
use crate::auth;
use crate::error::{Problem, Result};
use axum::http::StatusCode;
use axum::http::header::{ETAG, IF_NONE_MATCH};
use chrono::{DateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{PgExecutor, PgPool, Row};
use std::borrow::Cow;
use std::time::Duration;
use utoipa::ToSchema;
use uuid::Uuid;

/// The list was 20 MB at the end of 2026.
const MOST_BYTES: usize = 96 << 20;
/// An approval needs a list no older than this.
const FRESH: &str = "2 days";

/// Reads the list again when it is due and any program exists. True when it was read or found unchanged.
pub async fn refresh(state: &AppState) -> anyhow::Result<bool> {
    let Some(url) = &state.config.ships_url else {
        return Ok(false);
    };
    // Taking the turn first keeps two processes from reading it at once, and spaces out attempts that fail.
    let turn = sqlx::query(
        "UPDATE ships_list SET due_at = now() + interval '20 minutes'
         WHERE due_at <= now() AND EXISTS (SELECT 1 FROM programs) RETURNING etag",
    )
    .fetch_optional(&state.db)
    .await?;
    let Some(turn) = turn else { return Ok(false) };
    let mut request = state.web.get(url).timeout(Duration::from_secs(120));
    if let Some(etag) = turn.get::<Option<String>, _>("etag") {
        request = request.header(IF_NONE_MATCH, etag);
    }
    let response = request.send().await?;
    if response.status() != StatusCode::NOT_MODIFIED {
        anyhow::ensure!(
            response.status().is_success(),
            "the list of approved projects answered {}",
            response.status()
        );
        let etag = response
            .headers()
            .get(ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let body = super::body(response, MOST_BYTES).await?;
        let rows = tokio::task::spawn_blocking(move || {
            let rows = read(&body);
            drop(body);
            crate::memory::give_back();
            rows
        })
        .await??;
        store(&state.db, rows).await?;
        sqlx::query("UPDATE ships_list SET etag = $1")
            .bind(etag)
            .execute(&state.db)
            .await?;
    }
    sqlx::query("UPDATE ships_list SET checked_at = now(), due_at = now() + interval '6 hours'")
        .execute(&state.db)
        .await?;
    Ok(true)
}

#[derive(Deserialize)]
struct Raw<'a> {
    #[serde(borrow)]
    id: Cow<'a, str>,
    #[serde(borrow, default)]
    ysws: Option<Cow<'a, str>>,
    approved_at: Option<i64>,
    #[serde(borrow, default)]
    code_url: Option<Cow<'a, str>>,
    #[serde(borrow, default)]
    demo_url: Option<Cow<'a, str>>,
    #[serde(borrow, default)]
    github_username: Option<Cow<'a, str>>,
    #[serde(borrow, default)]
    slack_id: Option<Cow<'a, str>>,
    /// A number, or the word "null".
    #[serde(default)]
    hours: serde_json::Value,
}

struct Listed {
    id: String,
    program: String,
    approved_ms: i64,
    code_key: String,
    demo_key: String,
    github: Option<String>,
    maker: Option<Vec<u8>>,
    hours: Option<i32>,
}

/// The list writes a missing value as the word "null" as often as it leaves it out.
fn given(value: Option<Cow<'_, str>>) -> Option<String> {
    let value = value?.trim().to_owned();
    (!value.is_empty() && !value.eq_ignore_ascii_case("null")).then_some(value)
}

fn read(body: &[u8]) -> anyhow::Result<Vec<Listed>> {
    let raw: Vec<Raw<'_>> = serde_json::from_slice(body)?;
    Ok(raw
        .into_iter()
        .filter_map(|row| {
            let key = |url: Option<String>, make: fn(&url::Url) -> String| {
                url.and_then(|u| url::Url::parse(&u).ok())
                    .map(|u| make(&u))
                    .unwrap_or_default()
            };
            Some(Listed {
                id: row.id.into_owned(),
                program: given(row.ysws).unwrap_or_else(|| "Another program".into()),
                approved_ms: row.approved_at?.checked_mul(1000)?,
                code_key: key(given(row.code_url), super::code_key),
                demo_key: key(given(row.demo_url), demo_key),
                github: given(row.github_username).map(|name| name.to_lowercase()),
                maker: given(row.slack_id).map(|id| auth::digest(&id)),
                hours: row.hours.as_f64().map(|h| h.clamp(0.0, 1e6) as i32),
            })
        })
        .collect())
}

/// One spelling for a demo address. The part after `?` stays, since some hosts name the page there.
pub(crate) fn demo_key(url: &url::Url) -> String {
    let host = url.host_str().unwrap_or_default().to_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let query = url.query().map(|q| format!("?{q}")).unwrap_or_default();
    format!("{host}{}{query}", url.path().trim_end_matches('/'))
}

async fn store(db: &PgPool, rows: Vec<Listed>) -> anyhow::Result<()> {
    let mut tx = db.begin().await?;
    let had: i64 = sqlx::query_scalar("SELECT count(*) FROM ships")
        .fetch_one(&mut *tx)
        .await?;
    // Approvals are only ever added, so a list that lost a tenth of them is a broken answer, not news.
    anyhow::ensure!(
        rows.len() as i64 * 10 >= had * 9,
        "the list of approved projects shrank from {had} to {}, so it was left alone",
        rows.len()
    );
    sqlx::query("DELETE FROM ships").execute(&mut *tx).await?;
    for part in rows.chunks(2000) {
        sqlx::query(
            "INSERT INTO ships (id, program, approved_ms, code_key, demo_key, github, maker_digest, hours)
             SELECT * FROM unnest($1::text[], $2::text[], $3::bigint[], $4::text[], $5::text[], $6::text[], $7::bytea[], $8::integer[])
             ON CONFLICT (id) DO NOTHING",
        )
        .bind(part.iter().map(|r| r.id.as_str()).collect::<Vec<_>>())
        .bind(part.iter().map(|r| r.program.as_str()).collect::<Vec<_>>())
        .bind(part.iter().map(|r| r.approved_ms).collect::<Vec<_>>())
        .bind(part.iter().map(|r| r.code_key.as_str()).collect::<Vec<_>>())
        .bind(part.iter().map(|r| r.demo_key.as_str()).collect::<Vec<_>>())
        .bind(part.iter().map(|r| r.github.as_deref()).collect::<Vec<_>>())
        .bind(part.iter().map(|r| r.maker.as_deref()).collect::<Vec<_>>())
        .bind(part.iter().map(|r| r.hours).collect::<Vec<_>>())
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    tracing::info!(ships = rows.len(), "read the list of approved projects");
    Ok(())
}

/// When the list was last confirmed, on a server that keeps one.
pub async fn checked_at(db: impl PgExecutor<'_>) -> Result<Option<DateTime<Utc>>> {
    Ok(sqlx::query_scalar("SELECT checked_at FROM ships_list")
        .fetch_one(db)
        .await?)
}

/// An approval can't be taken back once hours are paid, so it waits for a list that is current.
pub async fn must_be_fresh(state: &AppState, db: impl PgExecutor<'_>) -> Result<()> {
    if state.config.ships_url.is_none() {
        return Ok(());
    }
    let sql =
        format!("SELECT coalesce(checked_at > now() - interval '{FRESH}', false) FROM ships_list");
    // Only the constant FRESH is put into the text.
    let fresh: bool = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .fetch_one(db)
        .await?;
    if fresh {
        return Ok(());
    }
    Err(Problem::conflict(
        "ships_unchecked",
        "Tandem hasn't been able to read Hack Club's list of approved projects for two days, so it can't tell whether this one already shipped. Try again later. Everything you wrote stays here.",
    ))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Whose {
    /// The list names this maker.
    Maker,
    /// The list names someone else.
    Other,
    /// The list doesn't say.
    Unsaid,
}

/// A row of Hack Club's list that has something to do with a sent project.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Ship {
    pub program: String,
    pub approved_at: DateTime<Utc>,
    pub hours: Option<i32>,
    /// Without https://, such as github.com/juno/kelp-radio.
    pub code: String,
    pub whose: Whose,
    pub same_code: bool,
    pub same_demo: bool,
    /// Several people shipped from this repository, so a match says little.
    pub shared: bool,
    /// Approved here first, and then added to the list.
    pub ours: bool,
}

impl Ship {
    fn at_ms(&self) -> i64 {
        self.approved_at.timestamp_millis()
    }

    /// Whether time before this approval may never count again.
    pub fn draws_a_line(&self) -> bool {
        self.same_code && self.whose != Whose::Other && !self.shared && !self.ours
    }
}

/// Everything in the list with the same repository or demo, and what else the same maker shipped, newest first.
pub async fn related(
    db: impl PgExecutor<'_>,
    user: Uuid,
    code_keys: &[String],
    demo: &str,
) -> Result<Vec<Ship>> {
    let rows = sqlx::query(
        "WITH me AS (SELECT slack_digest FROM identities WHERE user_id = $1 AND slack_digest IS NOT NULL LIMIT 1),
         found AS (
           SELECT * FROM ships WHERE code_key = ANY($2)
           UNION SELECT * FROM ships WHERE demo_key = $3 AND $3 <> ''
           UNION SELECT * FROM ships WHERE maker_digest = (SELECT slack_digest FROM me)
         )
         SELECT f.*, f.code_key = ANY($2) AS same_code, f.demo_key = $3 AND $3 <> '' AS same_demo,
           CASE WHEN f.maker_digest IS NULL OR (SELECT slack_digest FROM me) IS NULL THEN NULL
                ELSE f.maker_digest = (SELECT slack_digest FROM me) END AS mine,
           (split_part(f.code_key, '/', 2) = 'hackclub' OR (SELECT count(DISTINCT coalesce(encode(o.maker_digest, 'hex'), o.github))
              FROM ships o WHERE o.code_key = f.code_key) >= 3) AS shared,
           (SELECT count(DISTINCT o.code_key) FROM ships o WHERE o.demo_key = f.demo_key) >= 3 AS common_demo,
           EXISTS (SELECT 1 FROM submissions s JOIN programs p ON p.id = s.program_id
             WHERE s.user_id = $1 AND s.code_key = f.code_key AND s.state = 'approved' AND lower(p.name) = lower(f.program)
               AND to_timestamp(f.approved_ms / 1000.0) > s.decided_at - interval '2 days') AS ours
         FROM found f ORDER BY f.approved_ms DESC, f.id LIMIT 60",
    )
    .bind(user)
    .bind(code_keys)
    .bind(demo)
    .fetch_all(db)
    .await?;
    Ok(rows
        .iter()
        .filter_map(|row| {
            let same_code: bool = row.get("same_code");
            let same_demo = row.get::<bool, _>("same_demo") && !row.get::<bool, _>("common_demo");
            let mine: Option<bool> = row.get("mine");
            if !same_code && !same_demo && mine != Some(true) {
                return None;
            }
            Some(Ship {
                program: row.get("program"),
                approved_at: Utc.timestamp_millis_opt(row.get("approved_ms")).single()?,
                hours: row.get("hours"),
                code: row.get("code_key"),
                whose: match mine {
                    Some(true) => Whose::Maker,
                    Some(false) => Whose::Other,
                    None => Whose::Unsaid,
                },
                same_code,
                same_demo,
                shared: row.get("shared"),
                ours: row.get("ours"),
            })
        })
        .collect())
}

/// The latest approval of this repository outside Tandem. Only time after it can be sent.
pub async fn line(
    db: impl PgExecutor<'_>,
    user: Uuid,
    code_keys: &[String],
) -> Result<Option<Ship>> {
    Ok(related(db, user, code_keys, "")
        .await?
        .into_iter()
        .find(Ship::draws_a_line))
}

/// What the list says about a sent project. `from` is where its time starts.
pub fn findings(ships: &[Ship], from: i64, checked: Option<DateTime<Utc>>) -> Vec<Finding> {
    let Some(checked) = checked else {
        return vec![Finding::unknown(
            "ships",
            "Hack Club's approved projects",
            "Tandem hasn't read the list of approved projects yet.".into(),
        )];
    };
    let mut out = Vec::new();
    let named = |s: &Ship| {
        let hours = s.hours.map(|h| format!(" for {h}h")).unwrap_or_default();
        format!(
            "{} approved it{hours} on {}",
            s.program,
            super::full_date(s.at_ms())
        )
    };
    let same = || ships.iter().filter(|s| s.same_code && !s.ours);
    if let Some(ship) = same().find(|s| s.draws_a_line() && s.at_ms() > from) {
        out.push(Finding {
            id: "ship_counted_twice".into(),
            weight: Weight::Conflict,
            title: "Already approved somewhere else".into(),
            seen: format!(
                "{}, after this time starts. That time may have been paid already, so approving is blocked.",
                named(ship)
            ),
            usual: "It was approved there after the maker sent it here.".into(),
            ask: format!(
                "{} approved this repository on {}. Send it again as an update, so only newer time is in it.",
                ship.program,
                super::full_date(ship.at_ms())
            ),
            ..Finding::default()
        });
    } else if let Some(ship) = same().find(|s| s.draws_a_line()) {
        out.push(Finding {
            id: "ship_update".into(),
            weight: Weight::Clear,
            title: "An update to an approved project".into(),
            seen: format!("{}. Only time after that is counted here.", named(ship)),
            ..Finding::default()
        });
    }
    if let Some(ship) = same().find(|s| s.whose == Whose::Other && !s.shared) {
        out.push(Finding {
            id: "ship_other_maker".into(),
            weight: Weight::Ask,
            title: "Someone else shipped this repository".into(),
            seen: format!("{}, for a different Slack account.", named(ship)),
            usual: "Two people built it together and each sends their own time.".into(),
            ask: format!(
                "{} already approved this repository for someone else. Who built which parts?",
                ship.program
            ),
            ..Finding::default()
        });
    }
    if let Some(ship) = same().find(|s| s.shared) {
        out.push(Finding::unknown(
            "ship_shared",
            "A repository many people ship from",
            format!(
                "{} approved more than one project from it. Look for this maker's own folder.",
                ship.program
            ),
        ));
    }
    if let Some(ship) = ships
        .iter()
        .find(|s| s.same_demo && !s.same_code && !s.ours)
    {
        out.push(Finding {
            id: "ship_same_demo".into(),
            weight: Weight::Ask,
            title: "This demo was approved with other code".into(),
            seen: format!("{}, with the code at {}.", named(ship), ship.code),
            usual: "The project moved to a new repository. Then this is an update to it.".into(),
            ask: format!(
                "Your demo was already approved by {} with the code at {}. Is this the same project in a new repository?",
                ship.program, ship.code
            ),
            ..Finding::default()
        });
    }
    if out.is_empty() {
        out.push(Finding {
            id: "ships_none".into(),
            weight: Weight::Clear,
            title: "Not approved anywhere before".into(),
            seen: format!(
                "Neither the repository nor the demo is in Hack Club's list of approved projects, read {}.",
                super::full_date(checked.timestamp_millis())
            ),
            ..Finding::default()
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_word_null_is_nothing() {
        let rows = read(
            br#"[{"id":"a","ysws":"Haven","approved_at":1767225600,"code_url":"https://GitHub.com/Juno/Kelp.git","demo_url":"https://www.kelp.example/","github_username":"null","slack_id":"null","hours":"null","description":"x"},
                {"id":"b","ysws":null,"approved_at":1767225600,"code_url":"null","demo_url":null,"github_username":"Juno","slack_id":"U012345678A","hours":12},
                {"id":"c","approved_at":null}]"#,
        )
        .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].code_key, "github.com/juno/kelp");
        assert_eq!(rows[0].demo_key, "kelp.example");
        assert!(rows[0].github.is_none() && rows[0].maker.is_none() && rows[0].hours.is_none());
        assert_eq!(rows[1].program, "Another program");
        assert_eq!(rows[1].code_key, "");
        assert_eq!(rows[1].github.as_deref(), Some("juno"));
        assert_eq!(rows[1].hours, Some(12));
        assert_eq!(rows[1].maker, Some(auth::digest("U012345678A")));
    }
}
