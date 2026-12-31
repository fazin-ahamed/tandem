// SPDX-License-Identifier: AGPL-3.0-only
//! Remote hooks submit a finished machine turn atomically. No remote
//! credential can submit arbitrary envelopes, choose a project or read data.
use crate::auth::{self, Caller, Prefix};
use crate::error::{Problem, Result};
use crate::{AppState, compat::event_id, ingest};
use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tandem_events::Event;
use utoipa::ToSchema;
use uuid::Uuid;

#[derive(Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
enum Provider {
    AmpOrb,
    CapyCloud,
    ClaudeCloud,
    CodexCloud,
    CopilotCloud,
    CursorCloud,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentKeyRequest {
    project_id: Uuid,
    provider: Provider,
}

#[derive(Serialize, ToSchema)]
pub struct AgentKey {
    device_id: Uuid,
    api_key: String,
    api_url: String,
}

/// Create a revocable, write-only key for one project and provider.
#[utoipa::path(post, path = "/api/v1/devices/agent-keys", tag = "devices", request_body = AgentKeyRequest,
    responses((status = 201, body = AgentKey)), security(("session" = [])))]
pub async fn agent_key(
    State(state): State<AppState>,
    caller: Caller,
    Json(request): Json<AgentKeyRequest>,
) -> Result<(StatusCode, Json<AgentKey>)> {
    let user = caller.member()?;
    let device_id = Uuid::new_v4();
    let api_key = auth::new_secret(Prefix::Agent);
    let provider = json!(request.provider);
    let created = sqlx::query(
        "INSERT INTO devices (id,user_id,label,platform,token_digest,agent_project)
         SELECT $1,user_id,left($2 || ' · ' || name,80),$2,$3,id FROM projects
         WHERE id=$4 AND user_id=$5 AND archived_at IS NULL",
    )
    .bind(device_id)
    .bind(provider.as_str().unwrap())
    .bind(auth::digest(&api_key))
    .bind(request.project_id)
    .bind(user)
    .execute(&state.db)
    .await?;
    if created.rows_affected() == 0 {
        return Err(Problem::not_found());
    }
    Ok((
        StatusCode::CREATED,
        Json(AgentKey {
            device_id,
            api_key,
            api_url: format!("{}/api/v1/agent-runs", state.config.public_origin()),
        }),
    ))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentRun {
    provider: Provider,
    run_id: Uuid,
    started_ms: i64,
    ended_ms: i64,
    #[schema(value_type = String)]
    status: tandem_events::payload::RunStatus,
    /// At most 99 observed calls. No arguments, output or paths.
    tools: Vec<AgentOperation>,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct AgentOperation {
    started_ms: i64,
    ended_ms: i64,
    #[schema(value_type = String)]
    tool: tandem_events::payload::ToolCategory,
    #[schema(value_type = String)]
    result: tandem_events::payload::ToolResult,
}

/// Accept one finished cloud run. Exact retries are idempotent.
#[utoipa::path(post, path = "/api/v1/agent-runs", tag = "devices", request_body = AgentRun,
    responses((status = 202, description = "Recorded or already received")), security(("agent" = [])))]
pub async fn agent_run(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(run): Json<AgentRun>,
) -> Result<StatusCode> {
    let token = auth::bearer(&headers)
        .filter(|t| t.starts_with(Prefix::Agent.text()))
        .ok_or_else(Problem::unauthorized)?;
    let now = chrono::Utc::now().timestamp_millis();
    if run.run_id.is_nil()
        || run.tools.len() > (ingest::MAX_BATCH - 2) / 2
        || run.started_ms < now - ingest::BACKFILL_MS
        || run.ended_ms <= run.started_ms
        || run.ended_ms.saturating_sub(run.started_ms) > 86_400_000
        || run.ended_ms > now + state.config.policy.evidence.clock_tolerance_ms
        || run.tools.iter().any(|op| {
            op.started_ms < run.started_ms
                || op.started_ms > op.ended_ms
                || op.ended_ms > run.ended_ms
        })
    {
        return Err(Problem::bad_request(
            "Invalid agent turn, tool times or tool count.",
        ));
    }
    let provider = json!(run.provider);
    let mut tx = state.db.begin().await?;
    let (device,user,project): (Uuid,Uuid,Uuid) = sqlx::query_as(
        "SELECT d.id,d.user_id,p.id FROM devices d JOIN projects p ON p.id=d.agent_project AND p.user_id=d.user_id
        WHERE d.token_digest=$1 AND d.platform=$2 AND d.revoked_at IS NULL AND p.archived_at IS NULL")
        .bind(auth::digest(token)).bind(provider.as_str().unwrap())
        .fetch_optional(&mut *tx).await?.ok_or_else(Problem::unauthorized)?;
    ingest::lock_device(&mut tx, user, device).await?;
    let id = event_id(device, &json!(run.run_id));
    let mut events = Vec::with_capacity(2 + 2 * run.tools.len());
    let mut push = |at: i64, kind: &str, payload: Value| -> Result<()> {
        let index = events.len();
        let event = Event::parse(&json!({
            "schema_version":1, "device_id":device, "boot_id":id,
            "event_id":event_id(device, &json!([id,index])), "sequence": index,
            "actor":"agent", "actor_basis":"native_agent_event", "project_basis":"explicit_mapping",
            "project_id":project, "source_id":provider, "source_version":"cloud-v1",
            "event_type":kind, "occurred_at_ms":at, "run_id":id, "root_task_id":id,
            "coverage":["remote_execution"], "payload":payload
        }))
        .map_err(|_| Problem::bad_request("Invalid agent event."))?;
        events.push(event);
        Ok(())
    };
    push(
        run.started_ms,
        "agent.run.start",
        json!({"harness":provider}),
    )?;
    for (i, op) in run.tools.iter().enumerate() {
        let operation = format!("{id}-{i}");
        push(
            op.started_ms,
            "agent.tool.start",
            json!({"operation_id":operation,"tool":op.tool}),
        )?;
        push(
            op.ended_ms,
            "agent.tool.end",
            json!({"operation_id":operation,"tool":op.tool,"result":op.result}),
        )?;
    }
    push(run.ended_ms, "agent.run.end", json!({"status":run.status}))?;
    let fates = ingest::store(
        &state,
        &mut tx,
        user,
        device,
        &events.iter().collect::<Vec<_>>(),
        ingest::Channel::DeviceKey,
    )
    .await?;
    // A replay with different timestamps, results or length cannot rewrite
    // a prior turn or append operations to a turn that already ended.
    if !(fates.iter().all(|x| *x == ingest::Stored::New)
        || fates.iter().all(|x| *x == ingest::Stored::Duplicate))
    {
        return Err(Problem::conflict(
            "run_changed",
            "This turn was already received with different details.",
        ));
    }
    tx.commit().await?;
    Ok(StatusCode::ACCEPTED)
}
