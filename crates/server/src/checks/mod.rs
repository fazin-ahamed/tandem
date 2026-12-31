// SPDX-License-Identifier: AGPL-3.0-only
//! What a reviewer can hold a sent project against: approvals outside Tandem (`ships`), the repository as GitHub sees it
//! (`github`), and the recorded activity compared with itself (`activity`). A check says what it saw, when, and what
//! harmless thing usually explains it. There is no score, nothing is decided here and no hour changes: a person asks,
//! and a person answers. Not being able to check something is never held against a maker.

pub mod activity;
pub mod github;
pub mod ships;

use crate::AppState;
use activity::{Kind, Moment};
use chrono::{DateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool, Row};
use std::time::Duration;
use tokio_stream::StreamExt;
use utoipa::ToSchema;
use uuid::Uuid;

/// How much a finding means.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, ToSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum Weight {
    /// Two things that can't both be true, or that chance and habit don't produce.
    Conflict,
    /// Often has an ordinary explanation, and is worth a question.
    Ask,
    /// Couldn't be checked. Says nothing about the maker.
    #[default]
    Unknown,
    /// Backs the time up.
    Clear,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[schema(as = CheckFinding)]
pub struct Finding {
    pub id: String,
    pub weight: Weight,
    pub title: String,
    /// What was seen, with the numbers.
    pub seen: String,
    /// What usually explains it when nothing is wrong.
    #[serde(default)]
    pub usual: String,
    /// A question to put to the maker.
    #[serde(default)]
    pub ask: String,
    /// The UTC dates it is about.
    #[serde(default)]
    pub days: Vec<String>,
    /// Legacy hint; never infer a deduction from timestamps alone.
    #[serde(default)]
    pub off: bool,
}

impl Finding {
    pub(crate) fn unknown(id: &str, title: &str, seen: String) -> Finding {
        Finding {
            id: id.into(),
            title: title.into(),
            seen,
            ..Finding::default()
        }
    }
}

pub(crate) fn rfc3339(ms: i64) -> String {
    crate::time::rfc3339(ms)
}

pub(crate) fn date(ms: i64) -> String {
    rfc3339(ms).chars().take(10).collect()
}

/// "Dec 14, 2026", which reads the same everywhere.
pub(crate) fn full_date(ms: i64) -> String {
    Utc.timestamp_millis_opt(ms)
        .single()
        .map(|at| at.format("%b %-d, %Y").to_string())
        .unwrap_or_default()
}

pub(crate) fn hours(ms: i64) -> String {
    let minutes = ms / 60_000;
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}m"),
    }
}

pub(crate) fn many(n: i64, one: &str, more: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { more })
}

/// One spelling for a repository address, so the same code is recognised however it was typed.
pub(crate) fn code_key(url: &url::Url) -> String {
    let host = url.host_str().unwrap_or_default().to_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let path = url.path().trim_matches('/').to_lowercase();
    let mut path = path.strip_suffix(".git").unwrap_or(&path);
    // Anything below owner/name on GitHub is a page of the same repository.
    if host == "github.com" {
        path = match path.match_indices('/').nth(1) {
            Some((at, _)) => &path[..at],
            None => path,
        };
        path = path.strip_suffix(".git").unwrap_or(path);
    }
    format!("{host}/{path}")
}

/// The client every check outside uses. It follows no redirects by itself and says nothing about this server.
pub(crate) fn web() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .connect_timeout(Duration::from_secs(5))
        .user_agent("project-review")
        .no_proxy()
        .build()
        .expect("the HTTP client builds")
}

async fn body(mut response: reqwest::Response, most: usize) -> anyhow::Result<Vec<u8>> {
    let mut out = Vec::new();
    while let Some(part) = response
        .chunk()
        .await
        .map_err(reqwest::Error::without_url)?
    {
        anyhow::ensure!(out.len() + part.len() <= most, "the answer is too large");
        out.extend_from_slice(&part);
    }
    Ok(out)
}

/// Asks for both checks of a project that was just sent, or sent again.
pub(crate) async fn ask(tx: &mut PgConnection, submission: Uuid, round: i32) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM submission_prints WHERE submission_id = $1")
        .bind(submission)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO submission_checks (submission_id, kind, round) SELECT $1, kind, $2 FROM unnest(ARRAY['activity', 'code']) kind
         ON CONFLICT (submission_id, kind) DO UPDATE SET round = excluded.round, state = 'waiting', findings = '[]', facts = NULL,
           tries = 0, due_at = now(), checked_at = NULL",
    )
    .bind(submission)
    .bind(round)
    .execute(tx)
    .await?;
    Ok(())
}

/// Forgets what the checks found, when the maker takes the detail back.
pub(crate) async fn forget(tx: &mut PgConnection, submission: Uuid) -> sqlx::Result<()> {
    for sql in [
        "DELETE FROM submission_checks WHERE submission_id = $1",
        "DELETE FROM submission_prints WHERE submission_id = $1",
    ] {
        sqlx::query(sql).bind(submission).execute(&mut *tx).await?;
    }
    Ok(())
}

/// Runs for as long as the server does.
pub async fn work(state: AppState) {
    loop {
        if let Err(error) = ships::refresh(&state).await {
            tracing::warn!(%error, "couldn't read the list of approved projects");
        }
        match run(&state).await {
            Ok(true) => continue,
            Ok(false) => {}
            Err(error) => tracing::error!(%error, "a project check failed"),
        }
        tokio::time::sleep(Duration::from_secs(15)).await;
    }
}

struct Due {
    id: Uuid,
    user: Uuid,
    project: Uuid,
    round: i32,
    tries: i32,
    from: i64,
    to: i64,
    code_key: String,
    update: bool,
    counted: Vec<(String, i64)>,
}

/// Does the next check that is due. False when there is none.
pub async fn run(state: &AppState) -> anyhow::Result<bool> {
    // Taken for ten minutes. If this process dies, the check becomes due again.
    let row = sqlx::query(
        "WITH turn AS (
           UPDATE submission_checks SET tries = tries + 1, due_at = now() + interval '10 minutes'
           WHERE (submission_id, kind) = (SELECT submission_id, kind FROM submission_checks
             WHERE state = 'waiting' AND due_at <= now() ORDER BY due_at LIMIT 1 FOR UPDATE SKIP LOCKED)
           RETURNING submission_id, kind, round, tries)
         SELECT t.*, s.user_id, s.project_id, s.from_ms, s.to_ms, s.code_key, s.days,
           s.previous_id IS NOT NULL OR s.shipped IS NOT NULL AS update
         FROM turn t JOIN submissions s ON s.id = t.submission_id",
    )
    .fetch_optional(&state.db)
    .await?;
    let Some(row) = row else { return Ok(false) };
    let kind: String = row.get("kind");
    let days: Option<sqlx::types::Json<Vec<crate::review::SentDay>>> = row.get("days");
    let due = Due {
        id: row.get("submission_id"),
        user: row.get("user_id"),
        project: row.get("project_id"),
        round: row.get("round"),
        tries: row.get("tries"),
        from: row.get("from_ms"),
        to: row.get("to_ms"),
        code_key: row.get("code_key"),
        update: row.get("update"),
        counted: days
            .map(|days| {
                days.0
                    .into_iter()
                    .map(|d| (d.date, d.you_ms + d.with_ms))
                    .collect()
            })
            .unwrap_or_default(),
    };
    let outcome = match kind.as_str() {
        "activity" => activity_of(state, &due).await.map(Some),
        _ => code_of(state, &due).await,
    };
    match outcome {
        Ok(Some(done)) => save(&state.db, &due, &kind, done).await?,
        Ok(None) => {}
        Err(error) => {
            tracing::warn!(%error, kind, tries = due.tries, "a project check didn't finish");
            let sql = if due.tries >= 6 {
                "UPDATE submission_checks SET state = 'failed', checked_at = now() WHERE submission_id = $1 AND kind = $2 AND round = $3"
            } else {
                "UPDATE submission_checks SET due_at = now() + interval '1 minute' * power(3, tries) WHERE submission_id = $1 AND kind = $2 AND round = $3"
            };
            sqlx::query(sql)
                .bind(due.id)
                .bind(&kind)
                .bind(due.round)
                .execute(&state.db)
                .await?;
        }
    }
    Ok(true)
}

#[derive(Default)]
struct Done {
    findings: Vec<Finding>,
    facts: Option<serde_json::Value>,
    prints: Vec<i64>,
}

/// Only for the round it looked at. A project sent again, or taken back, in the meantime keeps nothing of this.
async fn save(db: &PgPool, due: &Due, kind: &str, mut done: Done) -> anyhow::Result<()> {
    done.findings.sort_by_key(|f| f.weight);
    let mut tx = db.begin().await?;
    let kept = sqlx::query(
        "UPDATE submission_checks SET state = 'done', findings = $4, facts = $5, checked_at = now()
         WHERE submission_id = $1 AND kind = $2 AND round = $3 AND state = 'waiting'",
    )
    .bind(due.id)
    .bind(kind)
    .bind(due.round)
    .bind(sqlx::types::Json(&done.findings))
    .bind(&done.facts)
    .execute(&mut *tx)
    .await?;
    if kept.rows_affected() == 1 {
        sqlx::query("DELETE FROM submission_prints WHERE submission_id = $1 AND kind = $2")
            .bind(due.id)
            .bind(kind)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO submission_prints (submission_id, kind, print) SELECT $1, $2, * FROM unnest($3::bigint[])
             ON CONFLICT DO NOTHING",
        )
        .bind(due.id)
        .bind(kind)
        .bind(&done.prints)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Reads times and nothing else, and keeps only what was found.
async fn activity_of(state: &AppState, due: &Due) -> anyhow::Result<Done> {
    let mut rows = sqlx::query(
        "SELECT occurred_at_ms + coalesce((envelope->>'duration_ms')::bigint, 0) AS at,
           (extract(epoch FROM received_at) * 1000)::bigint AS received, event_type, project_id = $2 AS here,
           coalesce(envelope->'payload'->>'typed_ms', '') = '0' AS held
         FROM events WHERE user_id = $1 AND source_id <> $3 AND occurred_at_ms < $4
           AND event_type IN ('human.activity.span', 'human.prompt.submit', 'editor.heartbeat')
         ORDER BY occurred_at_ms DESC LIMIT 300001",
    )
    .bind(due.user)
    .bind(due.project)
    // The window check writes whole seconds, by design, and says nothing about typing.
    .bind(tandem_events::PRESENCE_SOURCE)
    .bind(due.to)
    .fetch(&state.db);
    let mut moments = Vec::new();
    let mut truncated = false;
    while let Some(row) = rows.next().await {
        let row = row?;
        if moments.len() >= 300_000 {
            truncated = true;
            break;
        }
        moments.push(Moment {
            at: row.get("at"),
            received: row.get("received"),
            kind: match row.get("event_type") {
                "human.activity.span" => Kind::Typing,
                "human.prompt.submit" => Kind::Prompt,
                "editor.heartbeat" => Kind::Beat,
                _ => continue,
            },
            here: row.get::<Option<bool>, _>("here").unwrap_or(false),
            held: row.get("held"),
        });
    }
    drop(rows); // release the intake connection before CPU-heavy comparison
    let (from, to) = (due.from, due.to);
    let mut seen = tokio::task::spawn_blocking(move || {
        let seen = activity::look(&mut moments, from, to);
        drop(moments);
        crate::memory::give_back();
        seen
    })
    .await?;
    if truncated {
        seen.findings.push(Finding::unknown("activity_partial_history", "Only part of the history was compared",
            "The retained comparison window reached its bound. Uncompared time is unknown, not suspicious.".into()));
    }
    Ok(Done {
        findings: seen.findings,
        facts: Some(serde_json::json!({"scope_version": 2, "history_capped": truncated})),
        prints: seen.prints.iter().map(|p| p.0).collect(),
    })
}

/// None when GitHub asked us to come back later, which is already written down.
async fn code_of(state: &AppState, due: &Due) -> anyhow::Result<Option<Done>> {
    let Some(settings) = &state.config.github else {
        return Ok(Some(Done {
            findings: vec![Finding::unknown(
                "code_off",
                "The repository",
                "This Tandem doesn't look at repositories.".into(),
            )],
            ..Done::default()
        }));
    };
    let Some(name) = github::parts(&due.code_key) else {
        return Ok(Some(Done {
            findings: vec![Finding::unknown(
                "code_elsewhere",
                "The repository isn't on GitHub",
                "Only GitHub repositories can be compared with the time. Look through this one yourself.".into(),
            )],
            ..Done::default()
        }));
    };
    // What this maker shipped before, by their Slack account, or by the owner of this repository.
    let owner = name.split('/').next().unwrap_or_default();
    let rows = sqlx::query(
        "SELECT code_key, min(program) AS program, max(approved_ms) AS at, array_agg(DISTINCT github) FILTER (WHERE github IS NOT NULL AND own) AS names
         FROM (SELECT *, maker_digest IS NOT NULL AND maker_digest = (SELECT slack_digest FROM identities WHERE user_id = $1) AS own FROM ships) s
         WHERE code_key <> $2 AND code_key LIKE 'github.com/%' AND split_part(code_key, '/', 2) <> 'hackclub'
           AND (own OR github = $3 AND split_part(code_key, '/', 2) = $3) GROUP BY code_key ORDER BY at DESC LIMIT 20",
    )
    .bind(due.user)
    .bind(&due.code_key)
    .bind(owner)
    .fetch_all(&state.db)
    .await?;
    let earlier: Vec<(String, String)> = rows
        .iter()
        .filter_map(|row| {
            let key: String = row.get("code_key");
            Some((github::parts(&key)?.to_owned(), row.get("program")))
        })
        .collect();
    let mut names: Vec<String> = rows
        .iter()
        .flat_map(|row| {
            row.get::<Option<Vec<String>>, _>("names")
                .unwrap_or_default()
        })
        .collect();
    names.sort_unstable();
    names.dedup();
    let hub = github::GitHub {
        http: &state.web,
        settings,
    };
    let asked = github::Asked {
        name,
        from: due.from,
        to: due.to,
        counted: &due.counted,
        update: due.update,
        earlier: &earlier,
        known_as: match names.as_slice() {
            [one] => Some(one),
            _ => None,
        },
    };
    match github::look(&hub, &asked).await {
        Ok(found) => Ok(Some(Done {
            findings: found.findings,
            facts: found.facts.map(serde_json::to_value).transpose()?,
            prints: found.prints,
        })),
        Err(github::Miss::Wait(until)) => {
            // Waiting our turn isn't a failed try.
            sqlx::query(
                "UPDATE submission_checks SET due_at = $4, tries = tries - 1 WHERE submission_id = $1 AND kind = $2 AND round = $3",
            )
            .bind(due.id)
            .bind("code")
            .bind(due.round)
            .bind(until)
            .execute(&state.db)
            .await?;
            tracing::info!(%until, "GitHub's limit is used up, so repository checks wait");
            Ok(None)
        }
        Err(github::Miss::Gone) => anyhow::bail!("GitHub refused a part of the repository"),
        Err(github::Miss::Failed(why)) => anyhow::bail!(why),
    }
}

/// How far a check got.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct CheckRun {
    /// activity or code.
    pub kind: String,
    /// waiting, done or failed.
    pub state: String,
    pub checked_at: Option<DateTime<Utc>>,
}

/// What the stored checks found, and what turns up only next to other sent projects.
pub(crate) struct Stored {
    pub runs: Vec<CheckRun>,
    pub findings: Vec<Finding>,
    pub code: Option<github::CodeFacts>,
}

pub(crate) async fn stored(tx: &mut PgConnection, submission: Uuid) -> sqlx::Result<Stored> {
    let rows = sqlx::query(
        "SELECT kind, state, checked_at, findings, facts FROM submission_checks WHERE submission_id = $1 ORDER BY kind",
    )
    .bind(submission)
    .fetch_all(&mut *tx)
    .await?;
    let mut out = Stored {
        runs: Vec::new(),
        findings: Vec::new(),
        code: None,
    };
    for row in &rows {
        out.runs.push(CheckRun {
            kind: row.get("kind"),
            state: row.get("state"),
            checked_at: row.get("checked_at"),
        });
        let facts = row.get::<Option<serde_json::Value>, _>("facts");
        let kind: &str = row.get("kind");
        if kind == "activity"
            && facts
                .as_ref()
                .and_then(|v| v.get("scope_version"))
                .and_then(|v| v.as_i64())
                != Some(2)
        {
            if row.get::<&str, _>("state") == "done" {
                out.findings.push(Finding::unknown("activity_scope_legacy", "Activity scope is unverified",
                    "This older review used a different collection scope. Its timing patterns cannot settle this submission.".into()));
            }
            continue;
        }
        out.findings
            .extend(row.get::<sqlx::types::Json<Vec<Finding>>, _>("findings").0);
        if kind == "code" {
            out.code = facts.and_then(|v| serde_json::from_value(v).ok());
        }
    }
    // A number that three other makers have too is a starter template or a common file, not a copy.
    let same = sqlx::query(
        "WITH me AS (SELECT user_id, sent_at, code_key FROM submissions WHERE id = $1),
         mine AS (SELECT p.kind, p.print FROM submission_prints p JOIN submission_checks c USING (submission_id, kind)
           WHERE p.submission_id = $1 AND c.state = 'done' AND (p.kind <> 'activity' OR c.facts->'scope_version' = '2'::jsonb)),
         met AS (SELECT o.kind, o.print, s.id AS submission_id, s.user_id FROM mine m JOIN submission_prints o USING (kind, print)
           JOIN submissions s ON s.id = o.submission_id JOIN submission_checks c ON (c.submission_id,c.kind) = (o.submission_id,o.kind)
           WHERE o.submission_id <> $1 AND s.state <> 'withdrawn' AND c.state = 'done' AND (o.kind <> 'activity' OR c.facts->'scope_version' = '2'::jsonb)),
         holders AS (SELECT met.kind, met.print, count(DISTINCT met.user_id) FILTER (WHERE met.user_id <> me.user_id) AS others
           FROM met CROSS JOIN me GROUP BY met.kind, met.print)
         SELECT met.kind, count(*) AS shared, (SELECT count(*) FROM mine WHERE mine.kind = met.kind) AS of, p.name AS program,
           s.sent_at, s.sent_at < me.sent_at AS first, s.user_id = me.user_id AS own
         FROM met JOIN holders h USING (kind, print) JOIN submissions s ON s.id = met.submission_id JOIN programs p ON p.id = s.program_id
         CROSS JOIN me
         WHERE h.others < 3
           AND (s.user_id <> me.user_id AND (met.kind = 'activity' OR s.code_key <> me.code_key)
             OR met.kind = 'code' AND s.state = 'approved' AND s.code_key <> me.code_key)
         GROUP BY met.kind, s.id, p.name, s.sent_at, me.sent_at, me.user_id ORDER BY shared DESC, met.kind, s.sent_at, s.id",
    )
    .bind(submission)
    .fetch_all(tx)
    .await?;
    let mut said: Vec<&str> = Vec::new();
    for row in &same {
        let (kind, shared, of): (&str, i64, i64) =
            (row.get("kind"), row.get("shared"), row.get("of"));
        let enough = match kind {
            "activity" => shared >= 3,
            _ => github::same_files(shared as usize, of as usize),
        };
        if !enough || said.contains(&kind) {
            continue;
        }
        said.push(kind);
        let sent = full_date(row.get::<DateTime<Utc>, _>("sent_at").timestamp_millis());
        let program: &str = row.get("program");
        let order = if row.get("first") { "before" } else { "after" };
        out.findings.push(match (kind, row.get("own")) {
            ("activity", _) => Finding {
                id: "same_rhythm".into(),
                weight: Weight::Ask,
                title: "Another maker has the same pauses".into(),
                seen: format!(
                    "{shared} recorded stretches match another submission. Its maker, program, dates and project remain private."
                ),
                usual: "The same recording may be shared, imported twice or part of a team workflow. Timing alone does not identify a person.".into(),
                ask: "Your activity has the same pauses as another maker's project. How was it recorded?".into(),
                ..Finding::default()
            },
            (_, true) => Finding {
                id: "reused_code".into(),
                weight: Weight::Conflict,
                title: "It contains an approved project".into(),
                seen: format!(
                    "{shared} of {of} source files are identical to this maker's project approved by {program}."
                ),
                usual: "They built on their own older project. Then it is an update, and the older part doesn't count again.".into(),
                ask: format!("Much of this code was already approved by {program}. What is new here?"),
                ..Finding::default()
            },
            _ => Finding {
                id: "same_files".into(),
                weight: Weight::Conflict,
                title: "Another maker sent the same files".into(),
                seen: format!(
                    "{shared} of {of} source files are identical to a project another maker sent to {program} on {sent}, {order} this one."
                ),
                usual: "A team with two repositories, or a tutorial both followed.".into(),
                ask: "Most of your files are also in another maker's project. Did you work together, or follow a tutorial?".into(),
                ..Finding::default()
            },
        });
    }
    Ok(out)
}
