// SPDX-License-Identifier: AGPL-3.0-only
//! Optional help with research, using made-up examples only. A member who agrees reads a short fictional
//! description and says what they would count. Four fields are sent and nothing about the member's own work is
//! read. Answers are stored with no account, so they can't be found again to change or remove. Nothing here can
//! change anyone's counted time.
//!
//! Statistics worked out from a member's real activity are a different thing and are not collected: there is no
//! route that would accept them.

use crate::AppState;
use crate::auth::Caller;
use crate::error::{Problem, Result};
use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::sync::LazyLock;
use utoipa::ToSchema;

/// The shape of one contribution. Any new field needs a new version.
pub const SCHEMA_VERSION: u32 = 1;
/// What a member agreed to. Raising it ends every earlier agreement until the member agrees again.
pub const CONSENT_VERSION: u32 = 1;
/// How long an answer is kept.
pub const KEPT_DAYS: i32 = 365;
/// Fewer answers than this for an example are not reported.
pub const SMALLEST_GROUP: i64 = 10;

#[derive(Clone, Deserialize, Serialize, ToSchema)]
pub struct Scenario {
    pub id: String,
    pub version: u32,
    pub title: String,
    /// What happens, in order. Entirely made up.
    pub steps: Vec<String>,
}

static SCENARIOS: LazyLock<Vec<Scenario>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("research_scenarios.json"))
        .expect("the scenario file is checked by a test")
});

#[derive(Clone, Copy, Debug, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    /// Meaningful human work.
    Human,
    /// Meaningful delegated work.
    Delegated,
    Both,
    /// Not enough to tell.
    Insufficient,
    Neither,
    NotSure,
}

impl Answer {
    const ALL: [Answer; 6] = [
        Answer::Human,
        Answer::Delegated,
        Answer::Both,
        Answer::Insufficient,
        Answer::Neither,
        Answer::NotSure,
    ];

    fn code(self) -> &'static str {
        match self {
            Answer::Human => "human",
            Answer::Delegated => "delegated",
            Answer::Both => "both",
            Answer::Insufficient => "insufficient",
            Answer::Neither => "neither",
            Answer::NotSure => "not_sure",
        }
    }
}

/// Everything a contribution holds. An unknown field refuses the whole request.
#[derive(Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Contribution {
    pub scenario_id: String,
    pub scenario_version: u32,
    pub response: Answer,
    pub schema_version: u32,
}

#[derive(Serialize, ToSchema)]
pub struct ContributionSchema {
    pub schema_version: u32,
    pub consent_version: u32,
    /// The only fields ever sent.
    pub fields: Vec<String>,
    pub responses: Vec<Answer>,
    pub kept_days: i32,
}

#[derive(Serialize, ToSchema)]
pub struct Preferences {
    /// The version a member agrees to when they turn participation on.
    pub consent_version: u32,
    pub participating: bool,
    pub dismissed: bool,
    /// True only for a member with counted time who has never answered the question either way.
    pub invite: bool,
    /// Examples already answered, as `id@version`.
    pub answered: Vec<String>,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    pub participating: Option<bool>,
    /// "No thanks": the invitation is not shown again.
    pub dismissed: Option<bool>,
    /// Required to turn participation on, and must be the current one.
    pub consent_version: Option<u32>,
}

/// The made-up examples, the same for everyone.
#[utoipa::path(get, path = "/api/v1/research/scenarios", tag = "research", responses((status = 200, body = Vec<Scenario>)))]
pub async fn scenarios() -> Json<Vec<Scenario>> {
    Json(SCENARIOS.clone())
}

/// Exactly what a contribution sends and how long it is kept.
#[utoipa::path(get, path = "/api/v1/research/contribution-schema", tag = "research",
    responses((status = 200, body = ContributionSchema)))]
pub async fn contribution_schema() -> Json<ContributionSchema> {
    Json(ContributionSchema {
        schema_version: SCHEMA_VERSION,
        consent_version: CONSENT_VERSION,
        fields: [
            "scenario_id",
            "scenario_version",
            "response",
            "schema_version",
        ]
        .map(str::to_owned)
        .to_vec(),
        responses: Answer::ALL.to_vec(),
        kept_days: KEPT_DAYS,
    })
}

#[derive(sqlx::FromRow, Default)]
struct Stored {
    consent_version: i32,
    participating: bool,
    dismissed: bool,
    answered: Vec<String>,
}

impl Stored {
    /// An agreement to an earlier version no longer holds.
    fn agreed(&self) -> bool {
        self.participating && self.consent_version == CONSENT_VERSION as i32
    }
}

async fn stored(db: &PgPool, user: uuid::Uuid) -> Result<Option<Stored>> {
    Ok(sqlx::query_as(
        "SELECT consent_version, participating, dismissed, answered FROM research_preferences WHERE user_id = $1",
    )
    .bind(user)
    .fetch_optional(db)
    .await?)
}

/// The member's choice about helping with research.
#[utoipa::path(get, path = "/api/v1/me/research-preferences", tag = "research",
    responses((status = 200, body = Preferences)), security(("session" = [])))]
pub async fn preferences(
    State(state): State<AppState>,
    caller: Caller,
) -> Result<Json<Preferences>> {
    let user = caller.member()?;
    let found = stored(&state.db, user).await?;
    // Asked only after Tandem has counted something real, so never in the middle of signing up.
    let invite = found.is_none()
        && sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM credit_spans WHERE user_id = $1)")
            .bind(user)
            .fetch_one(&state.db)
            .await?;
    let found = found.unwrap_or_default();
    Ok(Json(Preferences {
        consent_version: CONSENT_VERSION,
        participating: found.agreed(),
        dismissed: found.dismissed,
        invite,
        answered: found.answered,
    }))
}

/// Turns participation on or off, or dismisses the invitation. Off stops anything further being accepted; answers
/// already sent carry no account and can't be picked out.
#[utoipa::path(put, path = "/api/v1/me/research-preferences", tag = "research", request_body = Choice,
    responses((status = 204), (status = 409, description = "consent_outdated: read the current terms and agree again.")),
    security(("session" = [])))]
pub async fn choose(
    State(state): State<AppState>,
    caller: Caller,
    Json(choice): Json<Choice>,
) -> Result<StatusCode> {
    let user = caller.member()?;
    if choice.participating == Some(true) && choice.consent_version != Some(CONSENT_VERSION) {
        return Err(Problem::conflict(
            "consent_outdated",
            "Read what is sent now, then agree again.",
        ));
    }
    // Saying no, or stopping, also ends the invitation.
    let dismissed = choice.dismissed == Some(true) || choice.participating == Some(false);
    sqlx::query(
        "INSERT INTO research_preferences (user_id, consent_version, participating, dismissed)
         VALUES ($1, CASE WHEN $2 THEN $4 ELSE 0 END, coalesce($2, false), $3)
         ON CONFLICT (user_id) DO UPDATE SET
           consent_version = CASE WHEN $2 THEN $4 ELSE research_preferences.consent_version END,
           participating = coalesce($2, research_preferences.participating),
           dismissed = research_preferences.dismissed OR $3",
    )
    .bind(user)
    .bind(choice.participating)
    .bind(dismissed)
    .bind(CONSENT_VERSION as i32)
    .execute(&state.db)
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// One answer about one made-up example. The account is used to check agreement and to stop repeats, and is not
/// stored with the answer. A second answer to the same example is accepted and discarded.
#[utoipa::path(post, path = "/api/v1/research/contributions", tag = "research", request_body = Contribution,
    responses((status = 204), (status = 403, description = "The member has not agreed to take part.")),
    security(("session" = [])))]
pub async fn contribute(
    State(state): State<AppState>,
    caller: Caller,
    Json(sent): Json<Contribution>,
) -> Result<StatusCode> {
    let user = caller.member()?;
    if !stored(&state.db, user).await?.is_some_and(|s| s.agreed()) {
        return Err(Problem::forbidden("Turn on research help first."));
    }
    if sent.schema_version != SCHEMA_VERSION {
        return Err(Problem::bad_request("Unknown contribution version."));
    }
    if !SCENARIOS
        .iter()
        .any(|s| s.id == sent.scenario_id && s.version == sent.scenario_version)
    {
        return Err(Problem::bad_request("Unknown example."));
    }
    // Two statements on purpose: one marks the example as answered, the other keeps the answer, and no row or
    // transaction holds both the account and the answer.
    let first = sqlx::query(
        "UPDATE research_preferences SET answered = array_append(answered, $2)
         WHERE user_id = $1 AND participating AND NOT ($2 = ANY (answered))",
    )
    .bind(user)
    .bind(format!("{}@{}", sent.scenario_id, sent.scenario_version))
    .execute(&state.db)
    .await?
    .rows_affected()
        == 1;
    if first {
        sqlx::query(
            "INSERT INTO research_contributions (scenario_id, scenario_version, response, schema_version)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(&sent.scenario_id)
        .bind(sent.scenario_version as i32)
        .bind(sent.response.code())
        .bind(SCHEMA_VERSION as i32)
        .execute(&state.db)
        .await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// How one example has been answered.
#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct Tally {
    pub scenario_id: String,
    pub scenario_version: i32,
    pub response: String,
    pub answers: i64,
}

/// Counts per example and answer, for the research tools. An example with fewer than [`SMALLEST_GROUP`] answers is
/// left out altogether.
pub async fn tallies(db: &PgPool) -> sqlx::Result<Vec<Tally>> {
    sqlx::query_as(
        "SELECT scenario_id, scenario_version, response, answers FROM (
           SELECT scenario_id, scenario_version, response, count(*) AS answers,
                  sum(count(*)) OVER (PARTITION BY scenario_id, scenario_version) AS all_answers
           FROM research_contributions GROUP BY scenario_id, scenario_version, response) t
         WHERE all_answers >= $1 ORDER BY scenario_id, scenario_version, response",
    )
    .bind(SMALLEST_GROUP)
    .fetch_all(db)
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_example_is_complete_and_named_once() {
        let mut seen = std::collections::BTreeSet::new();
        for scenario in SCENARIOS.iter() {
            assert!(seen.insert(&scenario.id), "{} twice", scenario.id);
            assert!(
                scenario.version > 0 && !scenario.title.is_empty() && !scenario.steps.is_empty()
            );
        }
        assert!(seen.len() >= 10);
    }

    #[test]
    fn an_answer_is_stored_under_the_name_it_is_sent_by() {
        for answer in Answer::ALL {
            assert_eq!(
                serde_json::to_value(answer).unwrap(),
                serde_json::json!(answer.code())
            );
        }
    }
}
