// SPDX-License-Identifier: AGPL-3.0-only

//! Typed access to the release and research registry (migrations 0012 and 0013).
//!
//! The rules live in the database. This module is the narrow path through them: every write is either
//! idempotent against the uniqueness rule that governs it or refused, and every read is typed so a closed
//! vocabulary cannot become a free text field by way of a `String` in the middle of a request.

use anyhow::{Result, ensure};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use sqlx::{PgPool, types::Json};
use uuid::Uuid;

/// A digest as the registry stores it: the algorithm prefix is part of the value, not decoration.
fn digest_shape(field: &str, hex: &str) -> Result<()> {
    ensure!(
        hex.len() == 64
            && hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "{field} must be sha256 followed by 64 lowercase hex digits"
    );
    Ok(())
}
pub fn check_digest(field: &str, value: &str) -> Result<()> {
    let Some(hex) = value.strip_prefix("sha256:") else {
        // The prefix is part of the stored value, so a bare hex string is the wrong shape, not a shortcut.
        anyhow::bail!("{field} must start with sha256:");
    };
    digest_shape(field, hex)
}

impl Candidate {
    /// The class the controller derived, or none until it did.
    pub fn derived(&self) -> Option<crate::candidate::EffectClass> {
        self.derived_class.as_deref().and_then(|c| match c {
            "C0" => Some(crate::candidate::EffectClass::C0),
            "C1" => Some(crate::candidate::EffectClass::C1),
            "C2" => Some(crate::candidate::EffectClass::C2),
            "C3" => Some(crate::candidate::EffectClass::C3),
            _ => None,
        })
    }

    /// Why this row may not reach the release pointer, if it may not. The table holds the same rule as
    /// a CHECK, so this is only the controller saying why before it hits the wall.
    pub fn blocked(&self) -> Option<&'static str> {
        if self.generated_by == "mutation_control" {
            return Some("a mutation control is never promotable");
        }
        match self.derived() {
            None => Some("no effect class has been derived for this candidate"),
            Some(crate::candidate::EffectClass::C3) => Some("C3 is outside research authority"),
            Some(_) => None,
        }
    }
}

/// A candidate version: the artifact bytes, the configuration that produced it, and what it claims to be.
#[derive(Debug, Clone, serde::Deserialize, sqlx::FromRow)]
pub struct Candidate {
    pub id: Uuid,
    pub artifact_digest: String,
    pub config_digest: String,
    pub parent_id: Option<Uuid>,
    pub generated_by: String,
    pub declared_class: String,
    pub derived_class: Option<String>,
    pub state: String,
    pub config: Json<Value>,
    pub capabilities: Vec<String>,
    pub research_cycle_id: Option<Uuid>,
    pub policy_id: String,
    pub engine_version: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Where a candidate is in its life. The database refuses a mutation control past `submitted`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CandidateState {
    Submitted,
    Validated,
    Rejected,
    Evaluating,
    Shadow,
    Promoted,
    Retired,
    Cancelled,
}

impl CandidateState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Submitted => "submitted",
            Self::Validated => "validated",
            Self::Rejected => "rejected",
            Self::Evaluating => "evaluating",
            Self::Shadow => "shadow",
            Self::Promoted => "promoted",
            Self::Retired => "retired",
            Self::Cancelled => "cancelled",
        }
    }
}

/// One measured candidate. Unique on the frozen inputs, so a rerun of the same question is one row.
#[derive(Debug, Clone, serde::Deserialize, sqlx::FromRow)]
pub struct EvaluationRun {
    pub id: Uuid,
    pub candidate_id: Uuid,
    pub baseline_digest: String,
    pub dataset_manifest_id: Uuid,
    pub policy_digest: String,
    pub metric_definition: String,
    pub seed: i64,
    pub state: String,
    pub results: Json<Value>,
    pub resource: Json<Value>,
    pub case_count: i32,
    pub ci_low: Option<f64>,
    pub ci_high: Option<f64>,
    pub report: Option<Json<Value>>,
    pub report_digest: Option<String>,
    pub signature: Option<Json<Value>>,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

/// Who said which artifact may be promoted, bound to the gate report that justified it.
#[derive(Debug, Clone, serde::Deserialize, sqlx::FromRow)]
pub struct ReleaseApproval {
    pub id: Uuid,
    pub artifact_digest: String,
    pub policy_digest: String,
    pub gate_report_digest: String,
    pub evaluation_run_id: Option<Uuid>,
    pub dataset_manifest_id: Option<Uuid>,
    pub effect_class: String,
    pub changes_credit: bool,
    pub changes_status: bool,
    pub changes_policy: bool,
    pub approver_kind: String,
    pub approver_id: Option<Uuid>,
    pub authorized_at_ms: i64,
    pub expires_at_ms: i64,
    pub signature: Json<Value>,
    pub created_at: DateTime<Utc>,
}

impl ReleaseApproval {
    /// Whether this approval may carry a change on its own, or only as evidence behind a human row.
    pub fn needs_human(&self) -> bool {
        self.changes_credit || self.changes_status || self.changes_policy
    }

    pub fn is_current(&self, at_ms: i64) -> bool {
        self.authorized_at_ms <= at_ms && at_ms < self.expires_at_ms
    }
}

/// The single active estimator pointer. Every move is a compare-and-swap on `revision`.
#[derive(Debug, Clone, serde::Deserialize, sqlx::FromRow)]
pub struct ReleasePointer {
    pub id: i16,
    pub artifact_digest: String,
    pub estimator_version: String,
    pub policy_digest: String,
    pub approval_id: Option<Uuid>,
    pub revision: i64,
    pub previous_artifact_digest: Option<String>,
    pub promoted_at_ms: i64,
}

/// One row of the append-only pointer history.
#[derive(Debug, Clone, serde::Deserialize, sqlx::FromRow)]
pub struct ReleaseHistoryEntry {
    pub seq: i64,
    pub action: String,
    pub from_artifact_digest: Option<String>,
    pub to_artifact_digest: String,
    pub estimator_version: String,
    pub policy_digest: String,
    pub approval_id: Option<Uuid>,
    pub pointer_revision: i64,
    pub reason_code: String,
    pub effective_epoch_ms: i64,
    pub pinned_references_kept: bool,
    pub created_at: DateTime<Utc>,
}

/// One research cycle: the question, the frozen inputs, the budget it may spend, and what it spent.
#[derive(Debug, Clone, serde::Deserialize, sqlx::FromRow)]
pub struct ResearchCycle {
    pub id: Uuid,
    pub parent_id: Option<Uuid>,
    pub objective: String,
    pub band: String,
    pub seed: i64,
    pub selection: Json<Value>,
    pub baseline_digest: String,
    pub policy_digest: String,
    pub engine_version: String,
    pub schema_version: i32,
    pub state: String,
    pub budget_cpu_ms: i64,
    pub budget_cases: i32,
    pub spent_cpu_ms: i64,
    pub spent_cases: i32,
    pub lease_until: Option<DateTime<Utc>>,
    pub fence: i64,
    pub attempts: i16,
    pub due_at: DateTime<Utc>,
    pub cancelled: bool,
    pub cancellation_reason: Option<String>,
    pub result: Option<Json<Value>>,
    pub failure: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl ResearchCycle {
    /// Budget left for the cycle, which is what the scheduler compares against the daily ceiling.
    pub fn cases_left(&self) -> i32 {
        self.budget_cases - self.spent_cases
    }

    pub fn cpu_left_ms(&self) -> i64 {
        self.budget_cpu_ms - self.spent_cpu_ms
    }
}

/// A reproducible failure the engine made, minimized, with the reproduction recipe and an expiry.
#[derive(Debug, Clone, serde::Deserialize, sqlx::FromRow)]
pub struct Counterexample {
    pub id: Uuid,
    pub failure_digest: String,
    pub signature: String,
    pub reproduction: Json<Value>,
    pub minimized: bool,
    pub split: String,
    pub status: String,
    pub cycle_id: Option<Uuid>,
    pub candidate_id: Option<Uuid>,
    pub fixture_ref: Option<String>,
    pub expires_at_ms: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// What a cycle set out to find and what it concluded, including the refusals.
#[derive(Debug, Clone, serde::Deserialize, sqlx::FromRow)]
pub struct Hypothesis {
    pub id: Uuid,
    pub claim: String,
    pub cycle_id: Option<Uuid>,
    pub status: String,
    pub sample_count: i32,
    pub ci_low: Option<f64>,
    pub ci_high: Option<f64>,
    pub method: Option<String>,
    pub evidence: Json<Value>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// What a source actually populates and how strongly it asserts it.
#[derive(Debug, Clone, serde::Deserialize, sqlx::FromRow)]
pub struct SourceCapability {
    pub id: Uuid,
    pub source_kind: String,
    pub contract_version: String,
    pub supported_fields: Vec<String>,
    pub availability: String,
    pub assertion_origin: String,
    pub grant_id: Option<Uuid>,
    pub reason_code: String,
    pub observed_at_ms: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// A versioned data problem found in production, keyed by the input it was found in.
#[derive(Debug, Clone, serde::Deserialize, sqlx::FromRow)]
pub struct IntegrityFinding {
    pub id: Uuid,
    pub fingerprint: String,
    pub user_id: Uuid,
    pub project_id: Option<Uuid>,
    pub policy_id: String,
    pub revision: i64,
    pub rule: String,
    pub severity: String,
    // The range comes back as its two bounds: int8range has no sqlx type mapping, and the closed,
    // bounded shape is already guaranteed by the column check.
    pub scope_low: i64,
    pub scope_high: i64,
    pub input_digest: String,
    pub resolution: String,
    pub expires_at_ms: i64,
    pub created_at: DateTime<Utc>,
    pub resolved_at: Option<DateTime<Utc>>,
}

/// Production-side verification work, leased with a fencing token like the research queue.
#[derive(Debug, Clone, serde::Deserialize, sqlx::FromRow)]
pub struct VerificationJob {
    pub id: Uuid,
    pub idempotency_key: String,
    pub request_digest: String,
    pub question: String,
    pub user_id: Option<Uuid>,
    pub grant_id: Option<Uuid>,
    pub scope: Json<Value>,
    pub priority: i16,
    pub state: String,
    pub attempts: i16,
    pub fence: i64,
    pub lease_until: Option<DateTime<Utc>>,
    pub due_at: DateTime<Utc>,
    pub deadline: DateTime<Utc>,
    pub budget: Json<Value>,
    pub outcome: Option<String>,
    pub failure: Option<String>,
    pub result: Option<Json<Value>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// The active pointer, if anything has ever been promoted.
pub async fn current_pointer(db: &PgPool) -> Result<Option<ReleasePointer>> {
    Ok(sqlx::query_as(
        "SELECT id, artifact_digest, estimator_version, policy_digest, approval_id, revision,
                previous_artifact_digest, promoted_at_ms
         FROM release_pointers WHERE id = 1",
    )
    .fetch_optional(db)
    .await?)
}

pub async fn pointer_at_revision(db: &PgPool, revision: i64) -> Result<Option<ReleasePointer>> {
    Ok(sqlx::query_as(
        "SELECT to_artifact_digest AS artifact_digest, estimator_version, policy_digest, approval_id,
                pointer_revision AS revision, from_artifact_digest AS previous_artifact_digest,
                effective_epoch_ms AS promoted_at_ms, 1::smallint AS id
         FROM release_history WHERE pointer_revision = $1 AND action = 'promote'",
    )
    .bind(revision)
    .fetch_optional(db)
    .await?)
}

/// Append one pointer move. The history is append-only, so a replayed revision is refused rather than merged.
pub async fn append_history(db: &PgPool, entry: &HistoryEntry) -> Result<bool> {
    let inserted = sqlx::query(
        "INSERT INTO release_history (action, from_artifact_digest, to_artifact_digest, estimator_version,
                policy_digest, approval_id, pointer_revision, reason_code, effective_epoch_ms)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9) ON CONFLICT DO NOTHING",
    )
    .bind(&entry.action)
    .bind(&entry.from_artifact_digest)
    .bind(&entry.to_artifact_digest)
    .bind(&entry.estimator_version)
    .bind(&entry.policy_digest)
    .bind(entry.approval_id)
    .bind(entry.pointer_revision)
    .bind(&entry.reason_code)
    .bind(entry.effective_epoch_ms)
    .execute(db)
    .await?;
    Ok(inserted.rows_affected() == 1)
}

#[derive(Debug, Clone)]
pub struct HistoryEntry {
    pub action: String,
    pub from_artifact_digest: Option<String>,
    pub to_artifact_digest: String,
    pub estimator_version: String,
    pub policy_digest: String,
    pub approval_id: Option<Uuid>,
    pub pointer_revision: i64,
    pub reason_code: String,
    pub effective_epoch_ms: i64,
}

impl HistoryEntry {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.action == "promote" || self.action == "rollback",
            "unknown release history action"
        );
        check_digest("to_artifact_digest", &self.to_artifact_digest)?;
        if let Some(digest) = &self.from_artifact_digest {
            check_digest("from_artifact_digest", digest)?;
        }
        check_digest("policy_digest", &self.policy_digest)?;
        if self.action == "promote" {
            ensure!(
                self.approval_id.is_some(),
                "a promotion needs an approval row"
            );
        }
        Ok(())
    }
}

pub async fn recent_history(db: &PgPool, limit: i64) -> Result<Vec<ReleaseHistoryEntry>> {
    Ok(
        sqlx::query_as("SELECT * FROM release_history ORDER BY seq DESC LIMIT $1")
            .bind(limit)
            .fetch_all(db)
            .await?,
    )
}

/// Read an approval by the evidence it covers. Two workers holding the same gate report get this row.
pub async fn approval_for_evidence(
    db: &PgPool,
    artifact_digest: &str,
    policy_digest: &str,
    gate_report_digest: &str,
) -> Result<Option<ReleaseApproval>> {
    Ok(sqlx::query_as(
        "SELECT * FROM release_approvals WHERE artifact_digest = $1 AND policy_digest = $2
            AND gate_report_digest = $3",
    )
    .bind(artifact_digest)
    .bind(policy_digest)
    .bind(gate_report_digest)
    .fetch_optional(db)
    .await?)
}

/// The approval a pointer move was made under, if the pointer records one.
pub async fn read_approval(db: &PgPool, id: Uuid) -> Result<Option<ReleaseApproval>> {
    Ok(
        sqlx::query_as("SELECT * FROM release_approvals WHERE id = $1")
            .bind(id)
            .fetch_optional(db)
            .await?,
    )
}

pub async fn read_candidate(db: &PgPool, id: Uuid) -> Result<Option<Candidate>> {
    Ok(
        sqlx::query_as("SELECT * FROM candidate_versions WHERE id = $1")
            .bind(id)
            .fetch_optional(db)
            .await?,
    )
}

pub async fn candidate_by_artifact(
    db: &PgPool,
    artifact_digest: &str,
) -> Result<Option<Candidate>> {
    Ok(
        sqlx::query_as("SELECT * FROM candidate_versions WHERE artifact_digest = $1")
            .bind(artifact_digest)
            .fetch_optional(db)
            .await?,
    )
}

pub async fn read_cycle(db: &PgPool, id: Uuid) -> Result<Option<ResearchCycle>> {
    Ok(
        sqlx::query_as("SELECT * FROM research_cycles WHERE id = $1")
            .bind(id)
            .fetch_optional(db)
            .await?,
    )
}

pub async fn read_counterexample(db: &PgPool, id: Uuid) -> Result<Option<Counterexample>> {
    Ok(
        sqlx::query_as("SELECT * FROM counterexamples WHERE id = $1")
            .bind(id)
            .fetch_optional(db)
            .await?,
    )
}

/// The open queue the research loop works from, oldest first, with release-split rows held back.
pub async fn open_counterexamples(db: &PgPool, limit: i32) -> Result<Vec<Counterexample>> {
    Ok(sqlx::query_as(
        "SELECT * FROM counterexamples WHERE status IN ('open','reproduced','minimized','candidate_proposed')
            ORDER BY created_at ASC LIMIT $1",
    )
    .bind(limit)
    .fetch_all(db)
    .await?)
}

pub async fn read_hypothesis(db: &PgPool, claim: &str) -> Result<Option<Hypothesis>> {
    Ok(
        sqlx::query_as("SELECT * FROM research_hypotheses WHERE claim = $1 AND cycle_id IS NULL")
            .bind(claim)
            .fetch_optional(db)
            .await?,
    )
}

pub async fn list_hypotheses(db: &PgPool, limit: i64) -> Result<Vec<Hypothesis>> {
    Ok(
        sqlx::query_as("SELECT * FROM research_hypotheses ORDER BY updated_at DESC LIMIT $1")
            .bind(limit)
            .fetch_all(db)
            .await?,
    )
}

/// What the deployment may assume about a source, by contract version.
pub async fn source_capabilities(db: &PgPool) -> Result<Vec<SourceCapability>> {
    Ok(
        sqlx::query_as("SELECT * FROM source_capabilities ORDER BY source_kind, contract_version")
            .fetch_all(db)
            .await?,
    )
}

pub async fn open_findings(db: &PgPool, limit: i64) -> Result<Vec<IntegrityFinding>> {
    Ok(sqlx::query_as(
        "SELECT id, fingerprint, user_id, project_id, policy_id, revision, rule, severity,
                lower(scope) AS scope_low, upper(scope) AS scope_high, input_digest, resolution,
                expires_at_ms, created_at, resolved_at
         FROM integrity_findings WHERE resolution = 'open' ORDER BY created_at DESC LIMIT $1",
    )
    .bind(limit)
    .fetch_all(db)
    .await?)
}

/// Total cases the cycles created today have spent, which is the daily ceiling the addendum sets.
pub async fn spent_cases_today(db: &PgPool) -> Result<i64> {
    let spent: Option<i64> = sqlx::query_scalar(
        "SELECT COALESCE(SUM(spent_cases), 0)::bigint FROM research_cycles
         WHERE created_at >= date_trunc('day', clock_timestamp())",
    )
    .fetch_one(db)
    .await?;
    Ok(spent.unwrap_or(0))
}

pub async fn spent_cpu_today_ms(db: &PgPool) -> Result<i64> {
    let spent: Option<i64> = sqlx::query_scalar(
        "SELECT COALESCE(SUM(spent_cpu_ms), 0)::bigint FROM research_cycles
         WHERE created_at >= date_trunc('day', clock_timestamp())",
    )
    .fetch_one(db)
    .await?;
    Ok(spent.unwrap_or(0))
}

/// Counts per state for the ops surface. Aggregates only: no row content leaves these queries.
pub async fn registry_counts(db: &PgPool) -> Result<Value> {
    let candidates: Vec<(String, i64)> =
        sqlx::query_as("SELECT state, count(*)::bigint FROM candidate_versions GROUP BY state")
            .fetch_all(db)
            .await?;
    let cycles: Vec<(String, i64)> =
        sqlx::query_as("SELECT state, count(*)::bigint FROM research_cycles GROUP BY state")
            .fetch_all(db)
            .await?;
    let counterexamples: Vec<(String, i64)> =
        sqlx::query_as("SELECT status, count(*)::bigint FROM counterexamples GROUP BY status")
            .fetch_all(db)
            .await?;
    let by_name = |pairs: &[(String, i64)]| {
        Value::Object(
            pairs
                .iter()
                .map(|(name, count)| (name.clone(), Value::from(*count)))
                .collect(),
        )
    };
    Ok(serde_json::json!({
        "candidates": by_name(&candidates),
        "cycles": by_name(&cycles),
        "counterexamples": by_name(&counterexamples),
    }))
}

/// Hex without a prefix, which is how a key id and an Ed25519 signature are stored beside `sha256:` digests.
fn hex_field(field: &str, value: &str, len: usize) -> Result<()> {
    ensure!(
        value.len() == len
            && value
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "{field} must be {len} lowercase hex digits"
    );
    Ok(())
}

/// Check the shape a signature column expects before it is bound, so a wrong domain is an error message
/// rather than a constraint violation the caller has to decode.
pub fn check_envelope(field: &str, value: &Value, domain: &str) -> Result<()> {
    let object = value
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("{field} must be a signature object"))?;
    for key in ["domain", "key_id", "signature", "body"] {
        ensure!(object.contains_key(key), "{field} is missing \"{key}\"");
    }
    let found = object["domain"].as_str().unwrap_or("");
    ensure!(
        found == domain,
        "{field} is signed for \"{found}\", not \"{domain}\""
    );
    hex_field(
        &format!("{field} key_id"),
        object["key_id"].as_str().unwrap_or(""),
        64,
    )?;
    hex_field(
        &format!("{field} signature"),
        object["signature"].as_str().unwrap_or(""),
        128,
    )?;
    Ok(())
}

/// The envelope a `tandem_manifest::Signed` value occupies in a jsonb column.
pub fn envelope(signed: &tandem_manifest::Signed) -> Result<Value> {
    Ok(serde_json::to_value(signed)?)
}

const FINDING_BY_ID: &str = "SELECT id, fingerprint, user_id, project_id, policy_id, revision, rule, severity,
        lower(scope) AS scope_low, upper(scope) AS scope_high, input_digest, resolution, expires_at_ms,
        created_at, resolved_at FROM integrity_findings WHERE id = $1";

/// A row about to become an approval. `validate` is the same rule the table enforces, stated earlier.
#[derive(Debug, Clone)]
pub struct NewApproval {
    pub id: Uuid,
    pub artifact_digest: String,
    pub policy_digest: String,
    pub gate_report_digest: String,
    pub evaluation_run_id: Option<Uuid>,
    pub dataset_manifest_id: Option<Uuid>,
    pub effect_class: String,
    pub changes_credit: bool,
    pub changes_status: bool,
    pub changes_policy: bool,
    pub approver_kind: String,
    pub approver_id: Option<Uuid>,
    pub authorized_at_ms: i64,
    pub expires_at_ms: i64,
    pub signature: Value,
}

impl NewApproval {
    pub const DOMAIN: &'static str = "tandem-release-manifest-v1";

    pub fn validate(&self) -> Result<()> {
        check_digest("artifact_digest", &self.artifact_digest)?;
        check_digest("policy_digest", &self.policy_digest)?;
        check_digest("gate_report_digest", &self.gate_report_digest)?;
        check_envelope("signature", &self.signature, Self::DOMAIN)?;
        ensure!(
            matches!(self.effect_class.as_str(), "C0" | "C1" | "C2"),
            "effect class {} is not promotable",
            self.effect_class
        );
        ensure!(
            matches!(self.approver_kind.as_str(), "human" | "preauthorized_c0"),
            "unknown approver kind {}",
            self.approver_kind
        );
        ensure!(
            !(self.changes_credit || self.changes_status || self.changes_policy)
                || (self.approver_kind == "human" && self.approver_id.is_some()),
            "a credit, status or policy change needs a named human approver"
        );
        ensure!(
            self.expires_at_ms > self.authorized_at_ms,
            "an approval must expire after it was given"
        );
        Ok(())
    }
}

/// Record an approval. Re-approving the same evidence returns the row that already exists, with false.
pub async fn insert_approval(
    db: &PgPool,
    approval: &NewApproval,
) -> Result<(ReleaseApproval, bool)> {
    approval.validate()?;
    let inserted = sqlx::query(
        "INSERT INTO release_approvals (id, artifact_digest, policy_digest, gate_report_digest,
                evaluation_run_id, dataset_manifest_id, effect_class, changes_credit, changes_status,
                changes_policy, approver_kind, approver_id, authorized_at_ms, expires_at_ms, signature)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15)
         ON CONFLICT (artifact_digest, policy_digest, gate_report_digest) DO NOTHING",
    )
    .bind(approval.id)
    .bind(&approval.artifact_digest)
    .bind(&approval.policy_digest)
    .bind(&approval.gate_report_digest)
    .bind(approval.evaluation_run_id)
    .bind(approval.dataset_manifest_id)
    .bind(&approval.effect_class)
    .bind(approval.changes_credit)
    .bind(approval.changes_status)
    .bind(approval.changes_policy)
    .bind(&approval.approver_kind)
    .bind(approval.approver_id)
    .bind(approval.authorized_at_ms)
    .bind(approval.expires_at_ms)
    .bind(&approval.signature)
    .execute(db)
    .await?;
    let row = approval_for_evidence(
        db,
        &approval.artifact_digest,
        &approval.policy_digest,
        &approval.gate_report_digest,
    )
    .await?
    .ok_or_else(|| anyhow::anyhow!("the approval row disappeared"))?;
    Ok((row, inserted.rows_affected() == 1))
}

#[derive(Debug, Clone)]
pub struct NewCandidate {
    pub id: Uuid,
    pub artifact_digest: String,
    pub config_digest: String,
    pub parent_id: Option<Uuid>,
    pub generated_by: String,
    pub declared_class: String,
    pub config: Value,
    pub capabilities: Vec<String>,
    pub research_cycle_id: Option<Uuid>,
    pub policy_id: String,
    pub engine_version: String,
}

impl NewCandidate {
    /// A rule candidate out of the DSL validator. The config, its digest and the capability list all
    /// come from the validated type, so nothing can register a config it did not pass, and the
    /// self-label is the ceiling the configuration implies rather than a claim.
    pub fn from_rules(
        config: &crate::candidate::Config,
        artifact_digest: &str,
        generated_by: &str,
        policy_id: &str,
    ) -> Result<Self> {
        Ok(Self {
            id: Uuid::new_v4(),
            artifact_digest: artifact_digest.to_owned(),
            config_digest: config.digest()?,
            parent_id: None,
            generated_by: generated_by.to_owned(),
            declared_class: config.ceiling().as_str().to_owned(),
            config: config.to_json()?,
            capabilities: config
                .capabilities
                .iter()
                .map(|c| c.as_str().to_owned())
                .collect(),
            research_cycle_id: None,
            policy_id: policy_id.to_owned(),
            engine_version: tandem_engine::ENGINE_VERSION.to_owned(),
        })
    }

    pub fn validate(&self) -> Result<()> {
        check_digest("artifact_digest", &self.artifact_digest)?;
        check_digest("config_digest", &self.config_digest)?;
        ensure!(
            matches!(
                self.generated_by.as_str(),
                "rule_search"
                    | "parameter_sweep"
                    | "hand_written"
                    | "mutation_control"
                    | "baseline"
            ),
            "unknown generator {}",
            self.generated_by
        );
        ensure!(
            matches!(self.declared_class.as_str(), "C0" | "C1" | "C2" | "C3"),
            "declared class {} is outside the ladder",
            self.declared_class
        );
        ensure!(
            serde_json::to_vec(&self.config)?.len() <= 32_768,
            "candidate configuration exceeds 32768 bytes"
        );
        ensure!(
            !self.policy_id.is_empty() && self.policy_id.len() <= 40,
            "bad policy id"
        );
        ensure!(
            !self.engine_version.is_empty() && self.engine_version.len() <= 40,
            "bad engine version"
        );
        Ok(())
    }
}

/// Write the controller's verdict on a candidate row: the class it derived from the configuration and
/// the measured output diff, and the state the row moves to. `declared_class` is left alone, so a wrong
/// self-label stays visible next to the correct one.
pub async fn classify_candidate(
    db: &PgPool,
    id: Uuid,
    derived: crate::candidate::EffectClass,
    state: CandidateState,
) -> Result<Option<Candidate>> {
    Ok(sqlx::query_as(
        "UPDATE candidate_versions SET derived_class = $2, state = $3, updated_at = clock_timestamp()
         WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(derived.as_str())
    .bind(state.as_str())
    .fetch_optional(db)
    .await?)
}

/// Submit a candidate. The artifact digest is its identity, so a second submission of the same bytes is one row.
pub async fn insert_candidate(db: &PgPool, candidate: &NewCandidate) -> Result<(Candidate, bool)> {
    candidate.validate()?;
    let inserted = sqlx::query(
        "INSERT INTO candidate_versions (id, artifact_digest, config_digest, parent_id, generated_by,
                declared_class, state, config, capabilities, research_cycle_id, policy_id, engine_version)
         VALUES ($1,$2,$3,$4,$5,$6,'submitted',$7,$8,$9,$10,$11)
         ON CONFLICT (artifact_digest) DO NOTHING",
    )
    .bind(candidate.id)
    .bind(&candidate.artifact_digest)
    .bind(&candidate.config_digest)
    .bind(candidate.parent_id)
    .bind(&candidate.generated_by)
    .bind(&candidate.declared_class)
    .bind(&candidate.config)
    .bind(&candidate.capabilities)
    .bind(candidate.research_cycle_id)
    .bind(&candidate.policy_id)
    .bind(&candidate.engine_version)
    .execute(db)
    .await?;
    let row = candidate_by_artifact(db, &candidate.artifact_digest)
        .await?
        .ok_or_else(|| anyhow::anyhow!("the candidate row disappeared"))?;
    Ok((row, inserted.rows_affected() == 1))
}

#[derive(Debug, Clone)]
pub struct NewCycle {
    pub id: Uuid,
    pub parent_id: Option<Uuid>,
    pub objective: String,
    pub band: String,
    pub seed: i64,
    pub selection: Value,
    pub baseline_digest: String,
    pub policy_digest: String,
    pub engine_version: String,
    pub schema_version: i32,
    pub budget_cpu_ms: i64,
    pub budget_cases: i32,
}

impl NewCycle {
    /// The addendum's ceilings, stated in Rust as well as in the column checks.
    pub const MAX_BUDGET_CPU_MS: i64 = 600_000;
    pub const MAX_BUDGET_CASES: i32 = 1_000;

    /// The three bands the scheduler owes a share of the day to. An objective outside them asks a question no
    /// band account keeps.
    pub const BANDS: &'static [&'static str] = &["coverage", "integrity", "exploration"];

    /// Every question a cycle row is allowed to freeze. The first three are the bands themselves; the rest are
    /// runs asked for by name.
    pub const OBJECTIVES: &'static [&'static str] = &[
        "coverage",
        "integrity",
        "exploration",
        "counterexample_repair",
        "drift_check",
        "smoke_suite",
    ];

    pub fn validate(&self) -> Result<()> {
        check_digest("baseline_digest", &self.baseline_digest)?;
        check_digest("policy_digest", &self.policy_digest)?;
        ensure!(
            Self::OBJECTIVES.contains(&self.objective.as_str()),
            "unknown cycle objective {}",
            self.objective
        );
        ensure!(
            Self::BANDS.contains(&self.band.as_str()),
            "unknown cycle band {}",
            self.band
        );
        ensure!(
            self.budget_cpu_ms >= 1 && self.budget_cpu_ms <= Self::MAX_BUDGET_CPU_MS,
            "cycle cpu budget must be between 1 and {} ms",
            Self::MAX_BUDGET_CPU_MS
        );
        ensure!(
            self.budget_cases >= 1 && self.budget_cases <= Self::MAX_BUDGET_CASES,
            "cycle case budget must be between 1 and {}",
            Self::MAX_BUDGET_CASES
        );
        Ok(())
    }
}

/// Queue a cycle. Two schedulers asking the same frozen question enqueue one cycle, not two budgets.
pub async fn enqueue_cycle(db: &PgPool, cycle: &NewCycle) -> Result<(ResearchCycle, bool)> {
    cycle.validate()?;
    let inserted = sqlx::query(
        "INSERT INTO research_cycles (id, parent_id, objective, band, seed, selection, baseline_digest,
                policy_digest, engine_version, schema_version, budget_cpu_ms, budget_cases, state)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,'queued')
         ON CONFLICT (objective, seed, baseline_digest, policy_digest, engine_version, schema_version)
             DO NOTHING",
    )
    .bind(cycle.id)
    .bind(cycle.parent_id)
    .bind(&cycle.objective)
    .bind(&cycle.band)
    .bind(cycle.seed)
    .bind(&cycle.selection)
    .bind(&cycle.baseline_digest)
    .bind(&cycle.policy_digest)
    .bind(&cycle.engine_version)
    .bind(cycle.schema_version)
    .bind(cycle.budget_cpu_ms)
    .bind(cycle.budget_cases)
    .execute(db)
    .await?;
    let row = sqlx::query_as::<_, ResearchCycle>(
        "SELECT * FROM research_cycles WHERE objective = $1 AND seed = $2 AND baseline_digest = $3
            AND policy_digest = $4 AND engine_version = $5 AND schema_version = $6",
    )
    .bind(&cycle.objective)
    .bind(cycle.seed)
    .bind(&cycle.baseline_digest)
    .bind(&cycle.policy_digest)
    .bind(&cycle.engine_version)
    .bind(cycle.schema_version)
    .fetch_one(db)
    .await?;
    Ok((row, inserted.rows_affected() == 1))
}

/// Charge a cycle for the work it did. A stale worker, or spend past the budget, commits nothing.
pub async fn record_spend(
    db: &PgPool,
    id: Uuid,
    fence: i64,
    cpu_ms: i64,
    cases: i32,
) -> Result<bool> {
    ensure!(cpu_ms >= 0 && cases >= 0, "spend cannot be negative");
    let changed = sqlx::query(
        "UPDATE research_cycles SET spent_cpu_ms = spent_cpu_ms + $3, spent_cases = spent_cases + $4,
                updated_at = clock_timestamp()
         WHERE id = $1 AND fence = $2 AND state = 'running' AND cancelled = false
             AND spent_cpu_ms + $3 <= budget_cpu_ms AND spent_cases + $4 <= budget_cases",
    )
    .bind(id)
    .bind(fence)
    .bind(cpu_ms)
    .bind(cases)
    .execute(db)
    .await?;
    Ok(changed.rows_affected() == 1)
}

/// Why a cycle stopped short of an answer. The column takes only these strings, so a worker reports a
/// reason from this list rather than a sentence it assembled out of an error.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CycleFailure {
    /// The day's quota, or the cycle's own budget, ran out before the work did.
    BudgetExhausted,
    /// The runner exited non-zero, or produced something that was not a valid artifact.
    RunnerFailed,
    /// Isolation could not be shown, so nothing was run.
    SandboxUnavailable,
    /// The cycle was still running when its ceiling was reached.
    Timeout,
    /// The artifact contradicted a frozen input, so no result was written.
    InvariantAlarm,
    /// The scheduler paused research while this cycle held the lease.
    PausedByScheduler,
}

impl CycleFailure {
    /// Every reason the column accepts, so a caller can offer the list instead of guessing at it.
    pub const ALL: &'static [Self] = &[
        Self::BudgetExhausted,
        Self::RunnerFailed,
        Self::SandboxUnavailable,
        Self::Timeout,
        Self::InvariantAlarm,
        Self::PausedByScheduler,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::BudgetExhausted => "budget_exhausted",
            Self::RunnerFailed => "runner_failed",
            Self::SandboxUnavailable => "sandbox_unavailable",
            Self::Timeout => "timeout",
            Self::InvariantAlarm => "invariant_alarm",
            Self::PausedByScheduler => "paused_by_scheduler",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "budget_exhausted" => Some(Self::BudgetExhausted),
            "runner_failed" => Some(Self::RunnerFailed),
            "sandbox_unavailable" => Some(Self::SandboxUnavailable),
            "timeout" => Some(Self::Timeout),
            "invariant_alarm" => Some(Self::InvariantAlarm),
            "paused_by_scheduler" => Some(Self::PausedByScheduler),
            _ => None,
        }
    }
}

/// Why an operator or the scheduler stopped a cycle rather than let it finish. A different list from
/// `CycleFailure`: one is what the worker found, the other is who told it to stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cancellation {
    Operator,
    Budget,
    QueueDelay,
    StorageWatermark,
    Health,
    AuthorizationExpired,
    Deadline,
}

impl Cancellation {
    /// Every reason the column accepts, so an operator asking a cycle to stop can be told the list.
    pub const ALL: &'static [Self] = &[
        Self::Operator,
        Self::Budget,
        Self::QueueDelay,
        Self::StorageWatermark,
        Self::Health,
        Self::AuthorizationExpired,
        Self::Deadline,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Operator => "operator",
            Self::Budget => "budget",
            Self::QueueDelay => "queue_delay",
            Self::StorageWatermark => "storage_watermark",
            Self::Health => "health",
            Self::AuthorizationExpired => "authorization_expired",
            Self::Deadline => "deadline",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "operator" => Some(Self::Operator),
            "budget" => Some(Self::Budget),
            "queue_delay" => Some(Self::QueueDelay),
            "storage_watermark" => Some(Self::StorageWatermark),
            "health" => Some(Self::Health),
            "authorization_expired" => Some(Self::AuthorizationExpired),
            "deadline" => Some(Self::Deadline),
            _ => None,
        }
    }
}

/// What a worker says a cycle did, in the single write that closes it.
#[derive(Clone, Debug)]
pub struct CycleOutcome {
    /// The ceiling the worker charged, the evidence it produced if any, and why it stopped.
    pub cpu_ms: i64,
    pub cases: i32,
    /// What the cycle found. On a close that fell short, this is what it managed to measure first.
    pub result: Option<Value>,
    /// Why there is no full answer, from the closed list the column takes.
    pub failure: Option<CycleFailure>,
}

impl CycleOutcome {
    /// A cycle that ran and answered.
    pub fn completed(cpu_ms: i64, cases: i32, result: Value) -> Self {
        Self {
            cpu_ms,
            cases,
            result: Some(result),
            failure: None,
        }
    }

    /// A cycle that stopped short. What it spent is still charged, so a retry after a reclaimed lease
    /// cannot quietly get a second full budget.
    pub fn failed(cpu_ms: i64, cases: i32, failure: CycleFailure) -> Self {
        Self {
            cpu_ms,
            cases,
            result: None,
            failure: Some(failure),
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.cpu_ms >= 0 && self.cases >= 0,
            "a cycle cannot spend less than nothing"
        );
        ensure!(
            self.result.is_some() || self.failure.is_some(),
            "a cycle either reports what it found or why it did not"
        );
        if let Some(result) = &self.result {
            ensure!(result.is_object(), "cycle evidence must be a json object");
            crate::shadow::check_person_free("result", result)?;
        }
        Ok(())
    }
}

/// The states a cycle may be closed into, which is every state except the two it moves through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CycleClose {
    Completed,
    Failed,
    /// The cycle was cancelled while it ran: its partial evidence is charged and kept, and the row closes
    /// as cancelled rather than as a completion nobody asked for.
    Cancelled,
}

impl CycleClose {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

/// Close a cycle: spend, evidence and lease release in one compare-and-swap on the fence and the lease, so
/// a worker whose lease lapsed while it ran commits nothing (I32). False means the row moved out from under
/// it, or the charge would have carried it past its budget — which the column check would refuse anyway.
pub async fn commit_cycle(
    db: &PgPool,
    id: Uuid,
    fence: i64,
    close: CycleClose,
    outcome: &CycleOutcome,
) -> Result<bool> {
    outcome.validate()?;
    // The close and what it carries have to agree, so `state` alone says whether there is an answer:
    // a completed row always holds one, and a row that stopped short always names the reason it did.
    match close {
        CycleClose::Completed => ensure!(
            outcome.result.is_some() && outcome.failure.is_none(),
            "a completed cycle commits an answer and no failure"
        ),
        CycleClose::Failed => ensure!(
            outcome.failure.is_some(),
            "a failed cycle names the reason it fell short"
        ),
        CycleClose::Cancelled => ensure!(
            outcome.failure.is_none(),
            "a cancelled cycle reports the operator's reason, which is already on the row"
        ),
    }
    let CycleOutcome {
        cpu_ms,
        cases,
        result,
        failure,
    } = outcome;
    // A cancelled row is closed by its cancellation, not by the worker, so only the spend and the partial
    // evidence move; `state`, `cancelled` and `cancellation_reason` stay exactly as the operator left them.
    // The other two closes are refused while the flag stands, so a worker that ignored the stop cannot turn
    // a cancelled cycle into a completion nobody asked for.
    let sql = match close {
        CycleClose::Cancelled => {
            "
            UPDATE research_cycles SET state = 'cancelled', result = $3,
                   spent_cpu_ms = spent_cpu_ms + $4, spent_cases = spent_cases + $5,
                   lease_until = NULL, updated_at = clock_timestamp()
             WHERE id = $1 AND fence = $2 AND state = 'running' AND cancelled = true
               AND spent_cpu_ms + $4 <= budget_cpu_ms AND spent_cases + $5 <= budget_cases"
        }
        _ => {
            "
            UPDATE research_cycles SET state = $6, result = $3, failure = $7,
                   spent_cpu_ms = spent_cpu_ms + $4, spent_cases = spent_cases + $5,
                   lease_until = NULL, updated_at = clock_timestamp()
             WHERE id = $1 AND fence = $2 AND state = 'running' AND cancelled = false
               AND lease_until > clock_timestamp()
               AND spent_cpu_ms + $4 <= budget_cpu_ms AND spent_cases + $5 <= budget_cases"
        }
    };
    let changed = sqlx::query(sql)
        .bind(id)
        .bind(fence)
        .bind(result)
        .bind(cpu_ms)
        .bind(cases)
        .bind(close.as_str())
        .bind(failure.map(CycleFailure::as_str))
        .execute(db)
        .await?;
    Ok(changed.rows_affected() == 1)
}

/// Extend the lease on a cycle this worker still holds. False means it no longer does, and the run is over:
/// nothing the caller does next is allowed to reach the registry.
pub async fn renew_cycle(db: &PgPool, id: Uuid, fence: i64, seconds: i64) -> Result<bool> {
    ensure!(
        (1..=300).contains(&seconds),
        "a cycle lease is renewed by between 1 and 300 seconds"
    );
    Ok(sqlx::query(
        "UPDATE research_cycles SET lease_until = clock_timestamp() + make_interval(secs => $3),
                updated_at = clock_timestamp()
         WHERE id = $1 AND fence = $2 AND state = 'running' AND cancelled = false
             AND lease_until > clock_timestamp()",
    )
    .bind(id)
    .bind(fence)
    .bind(seconds)
    .execute(db)
    .await?
    .rows_affected()
        == 1)
}

/// The narrow read a heartbeat needs: whether the row is still this worker's to run, and how much it may
/// still spend. Flags and arithmetic only, so a poll loop never pulls a result blob it has no use for.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct CycleStatus {
    pub state: String,
    pub cancelled: bool,
    pub cpu_left_ms: i64,
    pub cases_left: i32,
}

pub async fn cycle_status(db: &PgPool, id: Uuid, fence: i64) -> Result<Option<CycleStatus>> {
    Ok(sqlx::query_as(
        "SELECT state, cancelled, budget_cpu_ms - spent_cpu_ms AS cpu_left_ms,
                budget_cases - spent_cases AS cases_left
         FROM research_cycles WHERE id = $1 AND fence = $2",
    )
    .bind(id)
    .bind(fence)
    .fetch_optional(db)
    .await?)
}

/// Ask a live cycle to stop, with a reason from the list the column allows.
///
/// A queued or paused cycle becomes `cancelled` outright, since nobody is running it. A running cycle keeps
/// its state and only gains the flag: the worker holding the fence sees it at its next heartbeat, finishes
/// the cycle and commits what it found, so cancellation costs the partial evidence nothing. That is the
/// cooperative cancellation the addendum asks for rather than a kill between two writes.
pub async fn cancel_cycle(
    db: &PgPool,
    id: Uuid,
    reason: Cancellation,
) -> Result<Option<ResearchCycle>> {
    Ok(sqlx::query_as(
        "UPDATE research_cycles
            SET cancelled = true, cancellation_reason = $2,
                state = CASE WHEN state = 'running' THEN state ELSE 'cancelled' END,
                lease_until = CASE WHEN state = 'running' THEN lease_until ELSE NULL END,
                updated_at = clock_timestamp()
         WHERE id = $1 AND state IN ('queued','running','paused') AND cancelled = false
         RETURNING *",
    )
    .bind(id)
    .bind(reason.as_str())
    .fetch_optional(db)
    .await?)
}

#[derive(Debug, Clone)]
pub struct NewCounterexample {
    pub id: Uuid,
    pub failure_digest: String,
    pub signature: String,
    pub reproduction: Value,
    pub minimized: bool,
    pub split: String,
    pub cycle_id: Option<Uuid>,
    pub expires_at_ms: i64,
}

impl NewCounterexample {
    pub fn validate(&self) -> Result<()> {
        check_digest("failure_digest", &self.failure_digest)?;
        ensure!(
            matches!(
                self.signature.as_str(),
                "arrival_order"
                    | "global_conservation"
                    | "credit_overcount"
                    | "credit_undercount"
                    | "agent_runtime"
                    | "unresolved"
                    | "budget_exhaustion"
            ),
            "unknown failure signature {}",
            self.signature
        );
        ensure!(
            matches!(
                self.split.as_str(),
                "development" | "validation" | "release" | "regression" | "held_out"
            ),
            "unknown split {}",
            self.split
        );
        // A case nobody can re-run is an anecdote, so the reproduction needs its three inputs before it is filed.
        for key in ["seed", "family", "generator_version"] {
            ensure!(
                self.reproduction.get(key).is_some(),
                "reproduction is missing \"{key}\""
            );
        }
        ensure!(
            serde_json::to_vec(&self.reproduction)?.len() <= 8_192,
            "reproduction exceeds 8192 bytes"
        );
        ensure!(
            self.expires_at_ms > 0,
            "a counterexample must expire at a positive time"
        );
        Ok(())
    }
}

/// File a minimized failure. The same failure from the same seed is one row, so a retried cycle cannot
/// inflate the queue the research loop works from.
pub async fn file_counterexample(
    db: &PgPool,
    case: &NewCounterexample,
) -> Result<Option<Counterexample>> {
    case.validate()?;
    let inserted = sqlx::query(
        "INSERT INTO counterexamples (id, failure_digest, signature, reproduction, minimized, split,
                cycle_id, expires_at_ms)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8) ON CONFLICT DO NOTHING",
    )
    .bind(case.id)
    .bind(&case.failure_digest)
    .bind(&case.signature)
    .bind(&case.reproduction)
    .bind(case.minimized)
    .bind(&case.split)
    .bind(case.cycle_id)
    .bind(case.expires_at_ms)
    .execute(db)
    .await?;
    if inserted.rows_affected() != 1 {
        return Ok(None);
    }
    read_counterexample(db, case.id).await
}

#[derive(Debug, Clone)]
pub struct NewHypothesis {
    pub id: Uuid,
    pub claim: String,
    pub cycle_id: Option<Uuid>,
    pub status: String,
    pub sample_count: i32,
    pub ci_low: Option<f64>,
    pub ci_high: Option<f64>,
    pub method: Option<String>,
    pub evidence: Value,
}

impl NewHypothesis {
    pub fn validate(&self) -> Result<()> {
        let claim = self.claim.as_str();
        ensure!(
            claim.len() >= 4
                && claim.len() <= 64
                && claim
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                && claim.chars().all(|c| {
                    c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-')
                }),
            "claim must be 4 to 64 characters of [a-z0-9._-]"
        );
        ensure!(
            matches!(
                self.status.as_str(),
                "proposed" | "testing" | "supported" | "refuted" | "inconclusive"
            ),
            "unknown hypothesis status {}",
            self.status
        );
        ensure!(
            self.method.is_none()
                || matches!(
                    self.method.as_deref().unwrap(),
                    "paired_cluster_bootstrap" | "rule_of_three" | "exact_binomial" | "none"
                ),
            "unknown inference method"
        );
        // A supported claim has to be a measurement, so the shape is checked here as well as in the table.
        ensure!(
            self.status == "proposed"
                || self.status == "testing"
                || (self.sample_count > 0 && self.method.is_some()),
            "a settled claim needs a sample count and a method"
        );
        ensure!(
            self.ci_low.is_none() || self.ci_high.is_none() || self.ci_low <= self.ci_high,
            "the interval is inverted"
        );
        Ok(())
    }
}

/// Write what was believed and what was measured. A refuted claim is stored exactly like a supported one.
pub async fn record_hypothesis(db: &PgPool, hypothesis: &NewHypothesis) -> Result<Hypothesis> {
    hypothesis.validate()?;
    sqlx::query(
        "INSERT INTO research_hypotheses (id, claim, cycle_id, status, sample_count, ci_low, ci_high,
                method, evidence, updated_at)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,clock_timestamp())
         ON CONFLICT (claim, cycle_id) DO UPDATE SET status = EXCLUDED.status,
             sample_count = EXCLUDED.sample_count, ci_low = EXCLUDED.ci_low, ci_high = EXCLUDED.ci_high,
             method = EXCLUDED.method, evidence = EXCLUDED.evidence, updated_at = clock_timestamp()",
    )
    .bind(hypothesis.id)
    .bind(&hypothesis.claim)
    .bind(hypothesis.cycle_id)
    .bind(&hypothesis.status)
    .bind(hypothesis.sample_count)
    .bind(hypothesis.ci_low)
    .bind(hypothesis.ci_high)
    .bind(&hypothesis.method)
    .bind(&hypothesis.evidence)
    .execute(db)
    .await?;
    Ok(sqlx::query_as::<_, Hypothesis>(
        "SELECT * FROM research_hypotheses WHERE claim = $1 AND cycle_id IS NOT DISTINCT FROM $2",
    )
    .bind(&hypothesis.claim)
    .bind(hypothesis.cycle_id)
    .fetch_one(db)
    .await?)
}

#[derive(Debug, Clone)]
pub struct NewSourceCapability {
    pub id: Uuid,
    pub source_kind: String,
    pub contract_version: String,
    pub supported_fields: Vec<String>,
    pub availability: String,
    pub assertion_origin: String,
    pub grant_id: Option<Uuid>,
    pub reason_code: String,
    pub observed_at_ms: i64,
}

impl NewSourceCapability {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            matches!(
                self.source_kind.as_str(),
                "device_key" | "wakatime_compat" | "adapter" | "git_host" | "program_feedback"
            ),
            "unknown source kind {}",
            self.source_kind
        );
        ensure!(
            matches!(
                self.availability.as_str(),
                "available" | "degraded" | "absent" | "unknown"
            ),
            "unknown availability {}",
            self.availability
        );
        ensure!(
            matches!(
                self.assertion_origin.as_str(),
                "transport_verified" | "provider_authenticated" | "client_reported" | "inferred"
            ),
            "unknown assertion origin {}",
            self.assertion_origin
        );
        // `client_reported` claims are never transport-verified: a source that only the client vouches for
        // cannot assert the transport said so.
        ensure!(
            self.assertion_origin != "client_reported" || self.availability != "available",
            "a client-reported source is not evidence that a field is available"
        );
        ensure!(
            !self.supported_fields.is_empty() && self.supported_fields.len() <= 24,
            "supported fields must number between 1 and 24"
        );
        Ok(())
    }
}

/// Record what a source populates. A provider that changes its fields ships a new contract version.
pub async fn record_source_capability(
    db: &PgPool,
    capability: &NewSourceCapability,
) -> Result<SourceCapability> {
    capability.validate()?;
    sqlx::query(
        "INSERT INTO source_capabilities (id, source_kind, contract_version, supported_fields, availability,
                assertion_origin, grant_id, reason_code, observed_at_ms, updated_at)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,clock_timestamp())
         ON CONFLICT (source_kind, contract_version) DO UPDATE SET
             supported_fields = EXCLUDED.supported_fields, availability = EXCLUDED.availability,
             assertion_origin = EXCLUDED.assertion_origin, grant_id = EXCLUDED.grant_id,
             reason_code = EXCLUDED.reason_code, observed_at_ms = EXCLUDED.observed_at_ms,
             updated_at = clock_timestamp()",
    )
    .bind(capability.id)
    .bind(&capability.source_kind)
    .bind(&capability.contract_version)
    .bind(&capability.supported_fields)
    .bind(&capability.availability)
    .bind(&capability.assertion_origin)
    .bind(capability.grant_id)
    .bind(&capability.reason_code)
    .bind(capability.observed_at_ms)
    .execute(db)
    .await?;
    Ok(sqlx::query_as::<_, SourceCapability>(
        "SELECT * FROM source_capabilities WHERE source_kind = $1 AND contract_version = $2",
    )
    .bind(&capability.source_kind)
    .bind(&capability.contract_version)
    .fetch_one(db)
    .await?)
}

#[derive(Debug, Clone)]
pub struct NewFinding {
    pub id: Uuid,
    pub fingerprint: String,
    pub user_id: Uuid,
    pub project_id: Option<Uuid>,
    pub policy_id: String,
    pub revision: i64,
    pub rule: String,
    pub severity: String,
    pub scope_low: i64,
    pub scope_high: i64,
    pub input_digest: String,
    pub expires_at_ms: i64,
}

/// File a data problem against the input it was found in. Replaying a revision keeps one row.
pub async fn record_finding(db: &PgPool, finding: &NewFinding) -> Result<Option<IntegrityFinding>> {
    check_digest("fingerprint", &finding.fingerprint)?;
    check_digest("input_digest", &finding.input_digest)?;
    ensure!(
        matches!(
            finding.rule.as_str(),
            "clock_skew"
                | "identity_conflict"
                | "overlap"
                | "missing_coverage"
                | "unbounded_interval"
                | "transport_mismatch"
                | "stale_reference"
                | "reconciliation_gap"
                | "schema_violation"
        ),
        "unknown integrity rule {}",
        finding.rule
    );
    ensure!(
        matches!(
            finding.severity.as_str(),
            "informational" | "material" | "blocking"
        ),
        "unknown severity {}",
        finding.severity
    );
    // The range is closed and bounded on both ends: a finding may not claim "everything after this point".
    ensure!(
        finding.scope_low < finding.scope_high && finding.scope_high > 0,
        "a finding must cover a bounded, non-empty range"
    );
    let inserted = sqlx::query(
        "INSERT INTO integrity_findings (id, fingerprint, user_id, project_id, policy_id, revision, rule,
                severity, scope, input_digest, expires_at_ms)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,int8range($9,$10,'[)'),$11,$12)
         ON CONFLICT (input_digest, revision, rule) DO NOTHING",
    )
    .bind(finding.id)
    .bind(&finding.fingerprint)
    .bind(finding.user_id)
    .bind(finding.project_id)
    .bind(&finding.policy_id)
    .bind(finding.revision)
    .bind(&finding.rule)
    .bind(&finding.severity)
    .bind(finding.scope_low)
    .bind(finding.scope_high)
    .bind(&finding.input_digest)
    .bind(finding.expires_at_ms)
    .execute(db)
    .await?;
    if inserted.rows_affected() != 1 {
        return Ok(None);
    }
    Ok(sqlx::query_as::<_, IntegrityFinding>(FINDING_BY_ID)
        .bind(finding.id)
        .fetch_optional(db)
        .await?)
}

#[derive(Debug, Clone)]
pub struct NewVerificationJob {
    pub id: Uuid,
    pub idempotency_key: String,
    pub request_digest: String,
    pub question: String,
    pub user_id: Option<Uuid>,
    pub grant_id: Option<Uuid>,
    pub scope: Value,
    pub priority: i16,
}

/// Ask a scoped verification question. The caller's idempotency key makes two submissions one job.
pub async fn submit_verification_job(
    db: &PgPool,
    job: &NewVerificationJob,
) -> Result<(VerificationJob, bool)> {
    check_digest("request_digest", &job.request_digest)?;
    ensure!(
        job.idempotency_key.len() >= 8
            && job
                .idempotency_key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-')),
        "idempotency key must be 8 to 128 characters from [A-Za-z0-9._:-]"
    );
    ensure!(
        matches!(
            job.question.as_str(),
            "coverage_gap"
                | "identity_conflict"
                | "clock_authority"
                | "reconciliation_drift"
                | "source_capability"
                | "stale_measurement"
        ),
        "unknown verification question {}",
        job.question
    );
    ensure!(
        job.scope.is_object(),
        "verification scope must be an object of bounded ids"
    );
    let inserted = sqlx::query(
        "INSERT INTO verification_jobs (id, idempotency_key, request_digest, question, user_id, grant_id,
                scope, priority, state)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,'queued') ON CONFLICT (idempotency_key) DO NOTHING",
    )
    .bind(job.id)
    .bind(&job.idempotency_key)
    .bind(&job.request_digest)
    .bind(&job.question)
    .bind(job.user_id)
    .bind(job.grant_id)
    .bind(&job.scope)
    .bind(job.priority)
    .execute(db)
    .await?;
    let row = sqlx::query_as::<_, VerificationJob>(
        "SELECT * FROM verification_jobs WHERE idempotency_key = $1",
    )
    .bind(&job.idempotency_key)
    .fetch_one(db)
    .await?;
    Ok((row, inserted.rows_affected() == 1))
}

/// A measured run, before it has a verdict. The frozen tuple (candidate, baseline, dataset, policy, metric,
/// seed) is its identity, so a rerun of the same question is one row rather than a second number.
#[derive(Debug, Clone)]
pub struct NewEvaluationRun {
    pub id: Uuid,
    pub candidate_id: Uuid,
    pub baseline_digest: String,
    pub dataset_manifest_id: Uuid,
    pub policy_digest: String,
    pub metric_definition: String,
    pub seed: i64,
    pub case_count: i32,
    pub results: Value,
    pub resource: Value,
}

impl NewEvaluationRun {
    pub const MAX_RESULTS_BYTES: usize = 65_536;
    pub const MAX_RESOURCE_BYTES: usize = 8_192;
    pub const MAX_CASES: i32 = 100_000;

    pub fn validate(&self) -> Result<()> {
        check_digest("baseline_digest", &self.baseline_digest)?;
        check_digest("policy_digest", &self.policy_digest)?;
        ensure!(
            self.metric_definition.len() >= 1
                && self.metric_definition.len() <= 40
                && self
                    .metric_definition
                    .bytes()
                    .all(|b| b.is_ascii_lowercase()
                        || b.is_ascii_digit()
                        || matches!(b, b'.' | b'_' | b'-')),
            "metric_definition must be 1 to 40 characters from [a-z0-9._-]"
        );
        ensure!(
            (0..=Self::MAX_CASES).contains(&self.case_count),
            "case_count must be between 0 and {}",
            Self::MAX_CASES
        );
        // Aggregate scores and resource counts only: the row is not allowed to carry case-level feedback
        // back to the proposer, and it is never allowed to carry a person.
        ensure!(
            self.results.is_object() && self.resource.is_object(),
            "evaluation results and resource must be objects"
        );
        let results = serde_json::to_string(&self.results)?;
        ensure!(
            results.len() <= Self::MAX_RESULTS_BYTES,
            "evaluation results are {} bytes, the row holds {}",
            results.len(),
            Self::MAX_RESULTS_BYTES
        );
        let resource = serde_json::to_string(&self.resource)?;
        ensure!(
            resource.len() <= Self::MAX_RESOURCE_BYTES,
            "evaluation resource is {} bytes, the row holds {}",
            resource.len(),
            Self::MAX_RESOURCE_BYTES
        );
        crate::shadow::check_person_free("results", &self.results)?;
        crate::shadow::check_person_free("resource", &self.resource)?;
        Ok(())
    }
}

/// Record that a measurement started. Re-submitting the same frozen question returns the row that exists.
pub async fn insert_evaluation_run(
    db: &PgPool,
    run: &NewEvaluationRun,
) -> Result<(EvaluationRun, bool)> {
    run.validate()?;
    let inserted = sqlx::query(
        "INSERT INTO evaluation_runs (id, candidate_id, baseline_digest, dataset_manifest_id, policy_digest,
                metric_definition, seed, state, results, resource, case_count)
         VALUES ($1,$2,$3,$4,$5,$6,$7,'running',$8,$9,$10)
         ON CONFLICT (candidate_id, baseline_digest, dataset_manifest_id, policy_digest, metric_definition, seed)
         DO NOTHING",
    )
    .bind(run.id)
    .bind(run.candidate_id)
    .bind(&run.baseline_digest)
    .bind(run.dataset_manifest_id)
    .bind(&run.policy_digest)
    .bind(&run.metric_definition)
    .bind(run.seed)
    .bind(&run.results)
    .bind(&run.resource)
    .bind(run.case_count)
    .execute(db)
    .await?;
    let row = evaluation_run_for(
        db,
        run.candidate_id,
        &run.baseline_digest,
        run.dataset_manifest_id,
        &run.policy_digest,
        &run.metric_definition,
        run.seed,
    )
    .await?
    .ok_or_else(|| anyhow::anyhow!("the evaluation row disappeared"))?;
    Ok((row, inserted.rows_affected() == 1))
}

async fn evaluation_run_for(
    db: &PgPool,
    candidate_id: Uuid,
    baseline_digest: &str,
    dataset_manifest_id: Uuid,
    policy_digest: &str,
    metric_definition: &str,
    seed: i64,
) -> Result<Option<EvaluationRun>> {
    Ok(sqlx::query_as(
        "SELECT * FROM evaluation_runs WHERE candidate_id = $1 AND baseline_digest = $2
            AND dataset_manifest_id = $3 AND policy_digest = $4 AND metric_definition = $5 AND seed = $6",
    )
    .bind(candidate_id)
    .bind(baseline_digest)
    .bind(dataset_manifest_id)
    .bind(policy_digest)
    .bind(metric_definition)
    .bind(seed)
    .fetch_optional(db)
    .await?)
}

pub async fn read_evaluation_run(db: &PgPool, id: Uuid) -> Result<Option<EvaluationRun>> {
    Ok(
        sqlx::query_as("SELECT * FROM evaluation_runs WHERE id = $1")
            .bind(id)
            .fetch_optional(db)
            .await?,
    )
}

/// Close a run with its verdict and the signed gate report that carries it. The artifact, candidate and
/// policy bindings come out of the registry rows rather than from the caller, so a pass signed for another
/// candidate cannot be filed here (I29). The corpus the report names is frozen into `results` at the same
/// moment, which is what a later reader verifies against: at close the corpus is the report's own claim,
/// and after it the row's.
pub async fn finish_evaluation_run(
    db: &PgPool,
    id: Uuid,
    state: &str,
    signed: &tandem_manifest::Signed,
    store: &tandem_manifest::TrustStore,
    at_ms: i64,
    ci: Option<(f64, f64)>,
) -> Result<Option<EvaluationRun>> {
    ensure!(
        matches!(
            state,
            "passed" | "failed" | "inconclusive" | "cancelled" | "invalid_dataset"
        ),
        "unknown evaluation state {state}"
    );
    let run = read_evaluation_run(db, id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("no evaluation run with that id"))?;
    if let Some((low, high)) = ci {
        ensure!(low <= high, "the confidence interval is inverted");
    }
    if state == "cancelled" || state == "invalid_dataset" {
        return Ok(sqlx::query_as(
            "UPDATE evaluation_runs SET state = $2, finished_at = clock_timestamp()
             WHERE id = $1 AND state = 'running' RETURNING *",
        )
        .bind(id)
        .bind(state)
        .fetch_optional(db)
        .await?);
    }
    let candidate = read_candidate(db, run.candidate_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("the evaluation row points at no candidate"))?;
    let report = crate::evaluation::GateReport::verify(
        signed,
        store,
        at_ms,
        &crate::evaluation::Bindings {
            artifact_digest: candidate.artifact_digest.clone(),
            policy_digest: run.policy_digest.clone(),
            candidate_digest: candidate.config_digest.clone(),
            corpus_digest: signed.body["corpus_digest"]
                .as_str()
                .unwrap_or("")
                .to_owned(),
        },
    )?;
    check_digest("corpus_digest", &report.corpus_digest)?;
    ensure!(
        report.cases as i32 == run.case_count,
        "the gate report scored {} cases and the row froze {}",
        report.cases,
        run.case_count
    );
    ensure!(
        report.seed as i64 == run.seed,
        "the gate report was run on seed {} and the row is frozen at {}",
        report.seed,
        run.seed
    );
    ensure!(
        report.baseline_digest == run.baseline_digest,
        "the gate report ran against a different baseline than the row froze"
    );
    ensure!(
        report.policy_digest == run.policy_digest
            && report.candidate_digest == candidate.config_digest,
        "the gate report was made under different inputs than this row"
    );
    let claim_is_verdict = match state {
        "passed" => report.claim == crate::evaluation::Claim::Improvement,
        "failed" => report.claim == crate::evaluation::Claim::Regression,
        _ => matches!(
            report.claim,
            crate::evaluation::Claim::Inconclusive | crate::evaluation::Claim::NoDifference
        ),
    };
    ensure!(
        claim_is_verdict,
        "a run closing as {state} cannot carry a gate report claiming {:?}",
        report.claim
    );
    Ok(sqlx::query_as(
        "UPDATE evaluation_runs SET state = $2, finished_at = clock_timestamp(), report = $3,
                report_digest = $4, signature = $5, ci_low = $6, ci_high = $7,
                results = results || jsonb_build_object('corpus_digest', $8::text)
         WHERE id = $1 AND state = 'running' RETURNING *",
    )
    .bind(id)
    .bind(state)
    .bind(&signed.body)
    .bind(report.digest()?)
    .bind(envelope(signed)?)
    .bind(ci.map(|c| c.0))
    .bind(ci.map(|c| c.1))
    .bind(&report.corpus_digest)
    .fetch_optional(db)
    .await?)
}

impl EvaluationRun {
    /// The verdict and the gate report behind it, re-verified from the row rather than from what a caller
    /// says. The artifact, candidate and policy bindings come out of the registry; the corpus digest is the
    /// one frozen into the row when the run closed.
    pub async fn verified(
        &self,
        db: &PgPool,
        store: &tandem_manifest::TrustStore,
        at_ms: i64,
    ) -> Result<crate::evaluation::GateReport> {
        let signature = self
            .signature
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("the evaluation row carries no signature"))?;
        let corpus_digest = self
            .results
            .get("corpus_digest")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("the evaluation row never froze its corpus digest"))?;
        let candidate = read_candidate(db, self.candidate_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("the evaluation row points at no candidate"))?;
        let signed: tandem_manifest::Signed = serde_json::from_value(signature.0.clone())?;
        let report = crate::evaluation::GateReport::verify(
            &signed,
            store,
            at_ms,
            &crate::evaluation::Bindings {
                artifact_digest: candidate.artifact_digest,
                policy_digest: self.policy_digest.clone(),
                candidate_digest: candidate.config_digest,
                corpus_digest: corpus_digest.to_owned(),
            },
        )?;
        ensure!(
            report.digest()? == self.report_digest.as_deref().unwrap_or(""),
            "the stored report is not the report the row digests to"
        );
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn digests_are_checked_before_they_reach_the_database() {
        assert!(check_digest("artifact", &format!("sha256:{}", "a".repeat(64))).is_ok());
        for bad in [
            "sha256:zz".to_string(),
            format!("sha512:{}", "a".repeat(64)),
            format!("sha256:{}", "A".repeat(64)),
            format!("sha256:{}", "a".repeat(63)),
            "not-a-digest".to_string(),
        ] {
            assert!(
                check_digest("artifact", &bad).is_err(),
                "accepted {bad} as a digest"
            );
        }
    }

    #[test]
    fn an_approval_only_stands_on_its_own_evidence() {
        let approval = ReleaseApproval {
            id: Uuid::new_v4(),
            artifact_digest: format!("sha256:{}", "1".repeat(64)),
            policy_digest: format!("sha256:{}", "2".repeat(64)),
            gate_report_digest: format!("sha256:{}", "3".repeat(64)),
            evaluation_run_id: None,
            dataset_manifest_id: None,
            effect_class: "C0".into(),
            changes_credit: false,
            changes_status: true,
            changes_policy: false,
            approver_kind: "human".into(),
            approver_id: Some(Uuid::new_v4()),
            authorized_at_ms: 1000,
            expires_at_ms: 2000,
            signature: Json(Value::Object(Default::default())),
            created_at: Utc::now(),
        };
        assert!(approval.needs_human());
        assert!(approval.is_current(1000));
        assert!(approval.is_current(1999));
        assert!(!approval.is_current(2000), "expiry is exclusive");
        assert!(!approval.is_current(999));
    }

    #[test]
    fn a_promotion_row_names_an_approval_and_a_digest() {
        let digest = format!("sha256:{}", "4".repeat(64));
        let entry = HistoryEntry {
            action: "promote".into(),
            from_artifact_digest: Some(digest.clone()),
            to_artifact_digest: digest.clone(),
            estimator_version: "1.1.0".into(),
            policy_digest: digest.clone(),
            approval_id: None,
            pointer_revision: 1,
            reason_code: "gate_passed".into(),
            effective_epoch_ms: 1,
        };
        assert!(
            entry.validate().is_err(),
            "a promotion without an approval must not validate"
        );
        let rollback = HistoryEntry {
            action: "rollback".into(),
            approval_id: None,
            ..entry.clone()
        };
        assert!(rollback.validate().is_ok());
        assert!(
            HistoryEntry {
                action: "reweight".into(),
                ..entry
            }
            .validate()
            .is_err()
        );
    }

    #[test]
    fn remaining_budget_never_goes_negative_on_the_reader_side() {
        let cycle = ResearchCycle {
            id: Uuid::nil(),
            parent_id: None,
            objective: "coverage".into(),
            band: "coverage".into(),
            seed: 1,
            selection: Json(Value::Object(Default::default())),
            baseline_digest: String::new(),
            policy_digest: String::new(),
            engine_version: "0.1.0".into(),
            schema_version: 1,
            state: "queued".into(),
            budget_cpu_ms: 60_000,
            budget_cases: 100,
            spent_cpu_ms: 40_000,
            spent_cases: 30,
            lease_until: None,
            fence: 0,
            attempts: 0,
            due_at: Utc::now(),
            cancelled: false,
            cancellation_reason: None,
            result: None,
            failure: None,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        };
        assert_eq!(cycle.cases_left(), 70);
        assert_eq!(cycle.cpu_left_ms(), 20_000);
    }

    /// Names from the first `CHECK (<column> IN (...))` list in the migration, as the database states them.
    fn ddl_vocabulary(ddl: &str, column: &str) -> BTreeSet<String> {
        let marker = format!("{column} IN (");
        let start = ddl
            .find(&marker)
            .unwrap_or_else(|| panic!("the migration has no closed list for {column}"));
        let rest = &ddl[start + marker.len()..];
        let end = rest
            .find(')')
            .unwrap_or_else(|| panic!("unterminated vocabulary for {column}"));
        rest[..end]
            .split(',')
            .map(|name| name.trim().trim_matches('\'').to_owned())
            .collect()
    }

    #[test]
    fn the_cycle_vocabulary_is_the_migration_vocabulary() {
        // The DDL is the authority; these enums are the same lists seen from Rust. A variant added here
        // without its CHECK, or renamed by a letter, fails this test instead of failing inside a live cycle.
        let ddl = include_str!("../../../migrations/0013_holdout_research_registry.sql");
        let names = |list: &'static [CycleFailure]| -> BTreeSet<String> {
            list.iter().map(|f| f.as_str().to_owned()).collect()
        };
        assert_eq!(names(CycleFailure::ALL), ddl_vocabulary(ddl, "failure"));
        for failure in CycleFailure::ALL {
            assert_eq!(
                CycleFailure::parse(failure.as_str()),
                Some(*failure),
                "{} does not round-trip",
                failure.as_str()
            );
        }
        assert!(CycleFailure::parse("the_child_was_tired").is_none());

        let reasons: BTreeSet<String> = Cancellation::ALL
            .iter()
            .map(|c| c.as_str().to_owned())
            .collect();
        assert_eq!(reasons, ddl_vocabulary(ddl, "cancellation_reason"));
        for reason in Cancellation::ALL {
            assert_eq!(
                Cancellation::parse(reason.as_str()),
                Some(*reason),
                "{} does not round-trip",
                reason.as_str()
            );
        }
        // A failure reason is not a cancellation reason, however similar the words are.
        assert_eq!(
            reasons.intersection(&names(CycleFailure::ALL)).count(),
            0,
            "the two lists share a name, so a caller could not tell them apart"
        );

        // Every state a cycle may be closed into exists, and the ones left over are the transit states.
        let states = ddl_vocabulary(ddl, "state");
        let closes: BTreeSet<String> = [
            CycleClose::Completed,
            CycleClose::Failed,
            CycleClose::Cancelled,
        ]
        .iter()
        .map(|c| c.as_str().to_owned())
        .collect();
        assert!(closes.is_subset(&states));
        let transit: BTreeSet<String> = states.difference(&closes).cloned().collect();
        assert_eq!(
            transit,
            ["queued", "running", "paused"]
                .iter()
                .map(|s| (*s).to_owned())
                .collect::<BTreeSet<String>>()
        );
    }
}
