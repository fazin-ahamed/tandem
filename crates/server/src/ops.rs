// SPDX-License-Identifier: AGPL-3.0-only
//! The operator's own API: how the machine is running, what the research program has found, and the one switch
//! an operator may throw. Nothing here is a member's data. Every answer is an aggregate over a bounded window
//! or a registry row that already carries no person, and each response is passed through the same person-free
//! rule the research registry uses before it leaves this module.
//!
//! Access is a list of handles in the server's own configuration (`TANDEM_OPERATORS`), empty by default so a
//! fresh deployment grants this to nobody. A member, an app and a device are all refused.

use crate::AppState;
use crate::auth::Caller;
use crate::error::{Problem, Result};
use crate::shadow;
use axum::Json;
use axum::extract::State;
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row};
use std::collections::BTreeMap;
use tandem_research::privacy::check_person_free;
use utoipa::ToSchema;
use uuid::Uuid;

/// What the operator list is, said the same way on every page so nobody reads a number as an approval.
pub const NOTICE: &str = "Operator view of this Tandem: aggregate health and research state, no member's rows and no release authority.";

fn iso(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn at_ms(ms: i64) -> String {
    // Every column this reads bounds the instant to a positive number, so the fallback only exists to keep a
    // wild value answering as the epoch instead of failing the whole page.
    iso(DateTime::from_timestamp_millis(ms)
        .unwrap_or_else(|| DateTime::from_timestamp_millis(0).expect("the epoch is representable")))
}

/// Whether this handle runs the machine. `me` answers with it so the dashboard can offer the page at all;
/// every ops route still checks for itself, because a page is not a permission.
pub fn listed(state: &AppState, handle: &str) -> bool {
    state.config.operators.iter().any(|known| known == handle)
}

/// The handle behind a session, when that handle is on the operator list. An empty list refuses everyone.
pub(crate) async fn operator(state: &AppState, caller: &Caller) -> Result<String> {
    let member = caller.member()?;
    if state.config.operators.is_empty() {
        return Err(Problem::forbidden(
            "This Tandem has no operators configured, so nobody can read this.",
        ));
    }
    let handle: Option<String> = sqlx::query_scalar("SELECT handle FROM users WHERE id = $1")
        .bind(member)
        .fetch_optional(&state.db)
        .await?;
    let handle = handle.ok_or_else(|| Problem::forbidden("This sign-in has no handle."))?;
    if listed(state, &handle) {
        Ok(handle)
    } else {
        Err(Problem::forbidden(
            "Only the people who run this Tandem can read this.",
        ))
    }
}

/// Serializes an operator answer and refuses to send it if it carries a participant key. A refusal here is a
/// bug in this module, not a judgement about a field, so it says so with a 500 rather than sending the page.
fn answered<T: Serialize + Clone>(route: &str, value: &T) -> Result<Json<T>> {
    let internal = |detail: String| {
        Problem::new(
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            detail,
        )
    };
    let json = serde_json::to_value(value).map_err(|e| internal(e.to_string()))?;
    check_person_free(route, &json).map_err(|e| internal(e.to_string()))?;
    Ok(Json(value.clone()))
}

#[derive(Clone, Serialize, ToSchema)]
pub struct Ingest {
    /// Events accepted in the last hour, counted by arrival time.
    pub events_last_hour: i64,
    pub events_last_day: i64,
    /// When the newest event arrived, or null when nothing ever has.
    pub last_received_at: Option<String>,
    /// Accounts with at least one arriving event in the last day. A count, never a list.
    pub accounts_last_day: i64,
    pub devices_total: i64,
    pub devices_seen_last_day: i64,
    /// Sessions that signed in during the last day.
    pub sign_ins_last_day: i64,
}

#[derive(Clone, Serialize, ToSchema)]
pub struct Reconcile {
    pub queue_depth: i64,
    /// Work in the queue whose due time has passed: what the worker is behind on right now.
    pub queue_overdue: i64,
    pub oldest_due_at: Option<String>,
    /// When a ledger was last rewritten, or null on a server that has never reconciled.
    pub last_pass_at: Option<String>,
    pub ledgers: i64,
    /// Hours (days, for credit stored before migration 0021) whose chunk is still open, which is what a pin may still move.
    pub open_chunks: i64,
    pub webhook_pending: i64,
    pub webhook_failed_last_day: i64,
}

#[derive(Clone, Serialize, ToSchema)]
pub struct ResearchQueue {
    pub queued: i64,
    pub running: i64,
    pub paused: i64,
    /// Cycles still marked running whose lease has lapsed. The next tick reclaims them under a higher fence.
    pub expired_leases: i64,
    pub completed_last_day: i64,
    /// Cycles that ended with a refusal from the closed vocabulary in the last day.
    pub refused_last_day: i64,
    /// Refusals that said the sandbox could not be proven, which is the one worth reading first.
    pub sandbox_refusals_last_day: i64,
}

#[derive(Clone, Serialize, ToSchema)]
pub struct Health {
    pub notice: String,
    pub at: String,
    pub ingest: Ingest,
    pub reconcile: Reconcile,
    pub research: ResearchQueue,
}

#[utoipa::path(get, path = "/api/v1/ops/health", tag = "ops",
    description = "Ingestion and reconciliation health, plus the state of the research queue. Operator only.",
    responses((status = 200, body = Health), (status = 403, description = "Not an operator.")),
    security(("session" = [])))]
pub async fn health(State(state): State<AppState>, caller: Caller) -> Result<Json<Health>> {
    operator(&state, &caller).await?;
    let answer = Health {
        notice: NOTICE.to_owned(),
        at: iso(Utc::now()),
        ingest: ingest(&state.db).await?,
        reconcile: reconcile(&state.db).await?,
        research: research_queue(&state.db).await?,
    };
    answered("/api/v1/ops/health", &answer)
}

async fn ingest(db: &PgPool) -> Result<Ingest> {
    let row = sqlx::query(
        "SELECT count(*)::bigint AS events_last_day,
                count(*) FILTER (WHERE received_at >= clock_timestamp() - interval '1 hour')::bigint
                    AS events_last_hour,
                max(received_at) AS last_received_at,
                count(DISTINCT user_id)::bigint AS accounts_last_day
         FROM events WHERE received_at >= clock_timestamp() - interval '24 hours'",
    )
    .fetch_one(db)
    .await?;
    let devices = sqlx::query(
        "SELECT count(*)::bigint AS total,
                count(*) FILTER (WHERE last_seen_at >= clock_timestamp() - interval '24 hours')::bigint
                    AS last_day
         FROM devices WHERE revoked_at IS NULL",
    )
    .fetch_one(db)
    .await?;
    Ok(Ingest {
        events_last_hour: row.get("events_last_hour"),
        events_last_day: row.get("events_last_day"),
        last_received_at: row
            .get::<Option<DateTime<Utc>>, _>("last_received_at")
            .map(iso),
        accounts_last_day: row.get("accounts_last_day"),
        devices_total: devices.get("total"),
        devices_seen_last_day: devices.get("last_day"),
        sign_ins_last_day: sqlx::query_scalar(
            "SELECT count(*)::bigint FROM sessions WHERE created_at >= clock_timestamp() - interval '24 hours'",
        )
        .fetch_one(db)
        .await?,
    })
}

async fn reconcile(db: &PgPool) -> Result<Reconcile> {
    let queue = sqlx::query(
        "SELECT count(*)::bigint AS depth,
                count(*) FILTER (WHERE due_at <= clock_timestamp())::bigint AS overdue,
                min(due_at) AS oldest_due_at
         FROM dirty_users",
    )
    .fetch_one(db)
    .await?;
    let ledgers = sqlx::query(
        "SELECT count(*)::bigint AS ledgers, max(as_of) AS last_pass_at FROM current_ledgers",
    )
    .fetch_one(db)
    .await?;
    let webhooks = sqlx::query(
        "SELECT count(*) FILTER (WHERE delivered_at IS NULL AND dead_at IS NULL)::bigint AS pending,
                count(*) FILTER (WHERE dead_at IS NOT NULL
                                 AND created_at >= clock_timestamp() - interval '24 hours')::bigint
                    AS failed_last_day
         FROM deliveries",
    )
    .fetch_one(db)
    .await?;
    Ok(Reconcile {
        queue_depth: queue.get("depth"),
        queue_overdue: queue.get("overdue"),
        oldest_due_at: queue
            .get::<Option<DateTime<Utc>>, _>("oldest_due_at")
            .map(iso),
        last_pass_at: ledgers
            .get::<Option<DateTime<Utc>>, _>("last_pass_at")
            .map(iso),
        ledgers: ledgers.get("ledgers"),
        open_chunks: sqlx::query_scalar(
            "SELECT count(*)::bigint FROM credit_chunks WHERE to_revision IS NULL",
        )
        .fetch_one(db)
        .await?,
        webhook_pending: webhooks.get("pending"),
        webhook_failed_last_day: webhooks.get("failed_last_day"),
    })
}

async fn research_queue(db: &PgPool) -> Result<ResearchQueue> {
    let row = sqlx::query(
        "SELECT count(*) FILTER (WHERE state = 'queued')::bigint AS queued,
                count(*) FILTER (WHERE state = 'running')::bigint AS running,
                count(*) FILTER (WHERE state = 'paused')::bigint AS paused,
                count(*) FILTER (WHERE state = 'running'
                                 AND (lease_until IS NULL OR lease_until <= clock_timestamp()))::bigint
                    AS expired_leases,
                count(*) FILTER (WHERE state = 'completed'
                                 AND updated_at >= clock_timestamp() - interval '24 hours')::bigint
                    AS completed_last_day,
                count(*) FILTER (WHERE failure IS NOT NULL
                                 AND updated_at >= clock_timestamp() - interval '24 hours')::bigint
                    AS refused_last_day,
                count(*) FILTER (WHERE failure = 'sandbox_unavailable'
                                 AND updated_at >= clock_timestamp() - interval '24 hours')::bigint
                    AS sandbox_refusals_last_day
         FROM research_cycles",
    )
    .fetch_one(db)
    .await?;
    Ok(ResearchQueue {
        queued: row.get("queued"),
        running: row.get("running"),
        paused: row.get("paused"),
        expired_leases: row.get("expired_leases"),
        completed_last_day: row.get("completed_last_day"),
        refused_last_day: row.get("refused_last_day"),
        sandbox_refusals_last_day: row.get("sandbox_refusals_last_day"),
    })
}

#[derive(Clone, Serialize, ToSchema)]
pub struct Capability {
    /// One of the source kinds the registry accepts: device_key, wakatime_compat, adapter, git_host,
    /// program_feedback.
    pub source_kind: String,
    pub contracts: i64,
    pub available: i64,
    pub degraded: i64,
    pub absent: i64,
    pub unknown: i64,
    /// Claims backed by observed traffic rather than a client's own word.
    pub transport_verified: i64,
    pub last_observed_at: Option<String>,
}

#[derive(Clone, Serialize, ToSchema)]
pub struct Channel {
    /// `device_key`, `wakatime_compat` or `unattributed`, which is intake that predates the provenance column.
    pub channel: String,
    pub events_last_day: i64,
}

#[derive(Clone, Serialize, ToSchema)]
pub struct Field {
    /// A field name from the capability vocabulary, and how many source contracts say they populate it.
    pub field: String,
    pub contracts_claiming_it: i64,
}

#[derive(Clone, Serialize, ToSchema)]
pub struct OpsCoverage {
    pub notice: String,
    pub at: String,
    pub capabilities: Vec<Capability>,
    pub channels: Vec<Channel>,
    pub fields: Vec<Field>,
}

#[utoipa::path(get, path = "/api/v1/ops/coverage", tag = "ops",
    description = "What the sources actually deliver: contracts, availability and the fields they populate. Operator only.",
    responses((status = 200, body = OpsCoverage), (status = 403, description = "Not an operator.")),
    security(("session" = [])))]
pub async fn coverage(State(state): State<AppState>, caller: Caller) -> Result<Json<OpsCoverage>> {
    operator(&state, &caller).await?;
    let capabilities = sqlx::query(
        "SELECT source_kind,
                count(DISTINCT contract_version)::bigint AS contracts,
                count(*) FILTER (WHERE availability = 'available')::bigint AS available,
                count(*) FILTER (WHERE availability = 'degraded')::bigint AS degraded,
                count(*) FILTER (WHERE availability = 'absent')::bigint AS absent,
                count(*) FILTER (WHERE availability = 'unknown')::bigint AS unknown,
                count(*) FILTER (WHERE assertion_origin = 'transport_verified')::bigint AS transport_verified,
                max(observed_at_ms) AS last_observed_ms
         FROM source_capabilities GROUP BY source_kind ORDER BY source_kind",
    )
    .fetch_all(&state.db)
    .await?;
    let capabilities = capabilities
        .into_iter()
        .map(|r| Capability {
            source_kind: r.get("source_kind"),
            contracts: r.get("contracts"),
            available: r.get("available"),
            degraded: r.get("degraded"),
            absent: r.get("absent"),
            unknown: r.get("unknown"),
            transport_verified: r.get("transport_verified"),
            last_observed_at: r.get::<Option<i64>, _>("last_observed_ms").map(at_ms),
        })
        .collect();
    let channels = sqlx::query(
        "SELECT coalesce(ingest_channel, 'unattributed') AS channel, count(*)::bigint AS events_last_day
         FROM events WHERE received_at >= clock_timestamp() - interval '24 hours'
         GROUP BY channel ORDER BY events_last_day DESC, channel",
    )
    .fetch_all(&state.db)
    .await?
    .into_iter()
    .map(|r| Channel {
        channel: r.get("channel"),
        events_last_day: r.get("events_last_day"),
    })
    .collect();
    let fields = sqlx::query(
        "SELECT field, count(*)::bigint AS contracts_claiming_it
         FROM source_capabilities, unnest(supported_fields) AS field
         GROUP BY field ORDER BY contracts_claiming_it DESC, field",
    )
    .fetch_all(&state.db)
    .await?
    .into_iter()
    .map(|r| Field {
        field: r.get("field"),
        contracts_claiming_it: r.get("contracts_claiming_it"),
    })
    .collect();
    let answer = OpsCoverage {
        notice: NOTICE.to_owned(),
        at: iso(Utc::now()),
        capabilities,
        channels,
        fields,
    };
    answered("/api/v1/ops/coverage", &answer)
}

#[derive(Clone, Serialize, ToSchema)]
pub struct Gate {
    /// `running`, `passed`, `failed`, `inconclusive`, `cancelled` or `invalid_dataset`.
    pub state: String,
    pub cases: i32,
    /// The interval the estimate came with. A gate that shows a point without its interval is not readable.
    pub ci_low: Option<f64>,
    pub ci_high: Option<f64>,
    pub finished_at: Option<String>,
}

#[derive(Clone, Serialize, ToSchema)]
pub struct Candidate {
    pub id: Uuid,
    pub artifact_digest: String,
    /// What the proposer called it, kept beside the truth so a wrong label stays visible.
    pub declared_class: String,
    /// What the controller derived from the capabilities and the measured output diff. Only this gates.
    pub derived_class: Option<String>,
    /// `submitted`, `validated`, `rejected`, `evaluating`, `shadow`, `promoted`, `retired` or `cancelled`.
    pub state: String,
    /// `rule_search`, `parameter_sweep`, `hand_written`, `mutation_control` or `baseline`.
    pub generated_by: String,
    pub engine_version: String,
    pub updated_at: String,
    /// The newest finished evaluation for this candidate, or null when no gate has run.
    pub gate: Option<Gate>,
}

#[derive(Clone, Serialize, ToSchema)]
pub struct Counterexample {
    pub id: Uuid,
    /// The failure's shape, from the closed signature list.
    pub signature: String,
    pub status: String,
    /// Which partition it was found in. A release-split one is the validator's to see.
    pub split: String,
    pub minimized: bool,
    pub failure_digest: String,
    pub fixture_ref: Option<String>,
    pub opened_at: String,
    pub expires_at: String,
}

#[derive(Clone, Serialize, ToSchema)]
pub struct Estimator {
    pub policy_id: String,
    /// The metric definition this epoch was approved under.
    pub metric_definition: String,
    pub policy_digest: String,
    /// Whether a ledger built under this definition can be added to another one.
    pub aggregable: bool,
    pub valid_from: String,
    /// Null for the definition in force now.
    pub valid_to: Option<String>,
}

#[derive(Clone, Serialize, ToSchema)]
pub struct Pointer {
    pub artifact_digest: String,
    pub estimator_version: String,
    pub policy_digest: String,
    pub revision: i64,
    pub promoted_at: String,
    pub previous_artifact_digest: Option<String>,
}

#[derive(Clone, Serialize, ToSchema)]
pub struct ReleaseEvent {
    /// `promote` or `rollback`.
    pub action: String,
    /// The closed reason list: gate_passed, preauthorized_c0, slo_regression, invariant_failure,
    /// signature_mismatch, unauthorized_access, anomalous_missingness, approved_drift, operator_decision.
    pub reason: String,
    pub estimator_version: String,
    pub from_artifact_digest: Option<String>,
    pub to_artifact_digest: String,
    pub at: String,
}

#[derive(Clone, Serialize, ToSchema)]
pub struct Quota {
    pub cpu_ms_today: i64,
    pub cpu_ms_ceiling: i64,
    pub cases_today: i64,
    pub cases_ceiling: i64,
    /// Cycles dispatched today, by band, against the 40/40/20 floors.
    pub bands: BTreeMap<String, i64>,
    /// Where the waiting cycles are, by state.
    pub states: BTreeMap<String, i64>,
}

#[derive(Clone, Serialize, ToSchema)]
pub struct Switch {
    /// True because an operator said so. This one outranks the gauges.
    pub operator_hold: bool,
    /// The automatic hold in force, from `queue_delay`, `storage_watermark` or `health`, if any.
    pub automatic_hold: Option<String>,
    /// Whether research is dispatching right now, which is either hold.
    pub paused: bool,
    pub observed_queue_delay_ms: Option<i64>,
    pub observed_storage_used_pct: Option<i16>,
    pub consecutive_health_failures: i16,
    pub updated_at: String,
}

#[derive(Clone, Serialize, ToSchema)]
pub struct Research {
    pub notice: String,
    pub at: String,
    /// What the controller would answer with now, or null before the first promotion.
    pub pointer: Option<Pointer>,
    pub history: Vec<ReleaseEvent>,
    pub candidates: Vec<Candidate>,
    /// Open counterexamples first, newest first, bounded: a list of shapes, not traces.
    pub counterexamples: Vec<Counterexample>,
    /// Every approved metric definition, published and shadow-named, with the window it covers.
    pub estimators: Vec<Estimator>,
    /// The shadow lane in aggregate: how much of it exists and how it graded itself. Never a member.
    pub lane: Option<shadow::Lane>,
    pub quota: Quota,
    pub switch: Switch,
}

#[utoipa::path(get, path = "/api/v1/ops/research", tag = "ops",
    description = "The research program: candidates and their gates, counterexamples, estimator versions, the day's cost against its ceiling and the pause switch. Operator only.",
    responses((status = 200, body = Research), (status = 403, description = "Not an operator.")),
    security(("session" = [])))]
pub async fn research(State(state): State<AppState>, caller: Caller) -> Result<Json<Research>> {
    operator(&state, &caller).await?;
    let pointer = sqlx::query(
        "SELECT artifact_digest, estimator_version, policy_digest, revision, promoted_at_ms,
                previous_artifact_digest
         FROM release_pointers WHERE id = 1",
    )
    .fetch_optional(&state.db)
    .await?
    .map(|r| Pointer {
        artifact_digest: r.get("artifact_digest"),
        estimator_version: r.get("estimator_version"),
        policy_digest: r.get("policy_digest"),
        revision: r.get("revision"),
        promoted_at: at_ms(r.get("promoted_at_ms")),
        previous_artifact_digest: r.get("previous_artifact_digest"),
    });

    let candidates = sqlx::query(
        "SELECT c.id, c.artifact_digest, c.declared_class, c.derived_class, c.state, c.generated_by,
                c.engine_version, c.updated_at,
                g.state AS gate_state, g.case_count, g.ci_low, g.ci_high, g.finished_at
         FROM candidate_versions c
         LEFT JOIN LATERAL (
             SELECT state, case_count, ci_low, ci_high, finished_at FROM evaluation_runs
             WHERE candidate_id = c.id
             ORDER BY finished_at DESC NULLS LAST, started_at DESC LIMIT 1
         ) g ON true
         ORDER BY c.created_at DESC LIMIT 24",
    )
    .fetch_all(&state.db)
    .await?
    .into_iter()
    .map(|r| Candidate {
        id: r.get("id"),
        artifact_digest: r.get("artifact_digest"),
        declared_class: r.get("declared_class"),
        derived_class: r.get("derived_class"),
        state: r.get("state"),
        generated_by: r.get("generated_by"),
        engine_version: r.get("engine_version"),
        updated_at: iso(r.get("updated_at")),
        gate: r
            .get::<Option<String>, _>("gate_state")
            .map(|state| Gate {
                state,
                cases: r.get("case_count"),
                ci_low: r.get("ci_low"),
                ci_high: r.get("ci_high"),
                finished_at: r
                    .get::<Option<DateTime<Utc>>, _>("finished_at")
                    .map(iso),
            }),
    })
    .collect();

    let counterexamples = sqlx::query(
        "SELECT id, signature, status, split, minimized, failure_digest, fixture_ref, created_at,
                expires_at_ms
         FROM counterexamples
         ORDER BY status = 'open' DESC, created_at DESC LIMIT 24",
    )
    .fetch_all(&state.db)
    .await?
    .into_iter()
    .map(|r| Counterexample {
        id: r.get("id"),
        signature: r.get("signature"),
        status: r.get("status"),
        split: r.get("split"),
        minimized: r.get("minimized"),
        failure_digest: r.get("failure_digest"),
        fixture_ref: r.get("fixture_ref"),
        opened_at: iso(r.get("created_at")),
        expires_at: at_ms(r.get("expires_at_ms")),
    })
    .collect();

    let estimators = sqlx::query(
        "SELECT policy_id, metric_definition, policy_digest, aggregable, valid_from_ms, valid_to_ms
         FROM policy_epochs ORDER BY valid_from_ms DESC LIMIT 24",
    )
    .fetch_all(&state.db)
    .await?
    .into_iter()
    .map(|r| Estimator {
        policy_id: r.get("policy_id"),
        metric_definition: r.get("metric_definition"),
        policy_digest: r.get("policy_digest"),
        aggregable: r.get("aggregable"),
        valid_from: at_ms(r.get("valid_from_ms")),
        valid_to: r.get::<Option<i64>, _>("valid_to_ms").map(at_ms),
    })
    .collect();

    let history = sqlx::query(
        "SELECT action, reason_code, estimator_version, from_artifact_digest, to_artifact_digest, created_at
         FROM release_history ORDER BY seq DESC LIMIT 12",
    )
    .fetch_all(&state.db)
    .await?
    .into_iter()
    .map(|r| ReleaseEvent {
        action: r.get("action"),
        reason: r.get("reason_code"),
        estimator_version: r.get("estimator_version"),
        from_artifact_digest: r.get("from_artifact_digest"),
        to_artifact_digest: r.get("to_artifact_digest"),
        at: iso(r.get("created_at")),
    })
    .collect();

    let quota = quota(&state.db).await?;
    let answer = Research {
        notice: NOTICE.to_owned(),
        at: iso(Utc::now()),
        pointer,
        history,
        candidates,
        counterexamples,
        estimators,
        lane: shadow::lane(&state.db).await?,
        quota,
        switch: held(&state.db).await?,
    };
    answered("/api/v1/ops/research", &answer)
}

async fn quota(db: &PgPool) -> Result<Quota> {
    let spent = sqlx::query(
        "SELECT coalesce(sum(spent_cpu_ms), 0)::bigint AS cpu_ms,
                coalesce(sum(spent_cases), 0)::bigint AS cases
         FROM research_cycles WHERE created_at >= date_trunc('day', clock_timestamp())",
    )
    .fetch_one(db)
    .await?;
    let bands = grouped(
        db,
        "SELECT band AS key, count(*)::bigint AS n FROM research_cycles
         WHERE attempts > 0 AND created_at >= date_trunc('day', clock_timestamp())
         GROUP BY band",
    )
    .await?;
    let states = grouped(
        db,
        "SELECT state AS key, count(*)::bigint AS n FROM research_cycles GROUP BY state",
    )
    .await?;
    Ok(Quota {
        cpu_ms_today: spent.get("cpu_ms"),
        cpu_ms_ceiling: tandem_research::DAILY_CPU_MS,
        cases_today: spent.get("cases"),
        cases_ceiling: tandem_research::DAILY_CASES,
        bands,
        states,
    })
}

async fn grouped(db: &PgPool, sql: &'static str) -> Result<BTreeMap<String, i64>> {
    Ok(sqlx::query(sql)
        .fetch_all(db)
        .await?
        .into_iter()
        .map(|r| (r.get::<String, _>("key"), r.get::<i64, _>("n")))
        .collect())
}

async fn held(db: &PgPool) -> Result<Switch> {
    let row = sqlx::query(
        "SELECT operator_hold, auto_hold, auto_hold_reason, observed_queue_delay_ms,
                observed_storage_used_pct, consecutive_health_failures, paused, updated_at
         FROM research_scheduler WHERE id = 1",
    )
    .fetch_one(db)
    .await?;
    Ok(Switch {
        operator_hold: row.get("operator_hold"),
        automatic_hold: row
            .get::<bool, _>("auto_hold")
            .then(|| row.get::<Option<String>, _>("auto_hold_reason"))
            .flatten(),
        paused: row.get("paused"),
        observed_queue_delay_ms: row.get("observed_queue_delay_ms"),
        observed_storage_used_pct: row.get("observed_storage_used_pct"),
        consecutive_health_failures: row.get("consecutive_health_failures"),
        updated_at: iso(row.get("updated_at")),
    })
}

#[derive(Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Hold {
    /// True stops research dispatching, false lets the gauges decide again. It says nothing about anything
    /// else: ingestion, reads and streams keep running either way (I41).
    pub hold: bool,
}

#[utoipa::path(post, path = "/api/v1/ops/research/hold", tag = "ops",
    description = "Pause or resume research only. The switch is the scheduler's own operator hold, so a restart keeps it.",
    request_body = Hold,
    responses((status = 200, body = Switch), (status = 403, description = "Not an operator.")),
    security(("session" = [])))]
pub async fn set_hold(
    State(state): State<AppState>,
    caller: Caller,
    Json(request): Json<Hold>,
) -> Result<Json<Switch>> {
    operator(&state, &caller).await?;
    let changed = sqlx::query(
        "UPDATE research_scheduler SET operator_hold = $1, updated_at = clock_timestamp() WHERE id = 1",
    )
    .bind(request.hold)
    .execute(&state.db)
    .await?;
    if changed.rows_affected() != 1 {
        return Err(Problem::new(
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "the research scheduler row is not there",
        ));
    }
    let switch = held(&state.db).await?;
    tracing::info!(hold = request.hold, "research operator hold changed");
    Ok(Json(switch))
}
