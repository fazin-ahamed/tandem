// SPDX-License-Identifier: AGPL-3.0-only

use anyhow::{Result, ensure};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, types::Json};
use tandem_engine::{ENGINE_VERSION, Policy};
use tandem_research::{Artifact, Limits};
use uuid::Uuid;

pub mod evidence;
pub mod intake;
pub mod release;
pub mod runner;
pub mod scheduler;
pub mod worker;

/// One migration chain for the whole research database. sqlx refuses to run a migrator over a schema that
/// carries versions it does not know, so the queue's tables live in the repository chain beside the registry
/// tables a worker reads, so a dedicated research database gets both from a single `migrate`, and a second
/// chain would leave the worker unable to see either.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

/// Refuse a database that holds participant rows.
///
/// The migration chain is one chain, so a research database carries the product's tables whether it has
/// ever seen a person or not: existence is not the test, a row is. A dedicated research database passes,
/// and anything holding members stops here rather than at a query that could have read them.
pub async fn ensure_research_database(db: &PgPool) -> Result<()> {
    for (table, present, populated) in [
        (
            "users",
            "SELECT to_regclass('public.users') IS NOT NULL",
            "SELECT EXISTS (SELECT 1 FROM public.users LIMIT 1)",
        ),
        (
            "events",
            "SELECT to_regclass('public.events') IS NOT NULL",
            "SELECT EXISTS (SELECT 1 FROM public.events LIMIT 1)",
        ),
    ] {
        if !sqlx::query_scalar::<_, bool>(present).fetch_one(db).await? {
            continue;
        }
        ensure!(
            !sqlx::query_scalar::<_, bool>(populated)
                .fetch_one(db)
                .await?,
            "refusing to research against a database holding participant {table} rows; point \
             TANDEM_RESEARCH_DATABASE_URL at a dedicated research database"
        );
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub version: u32,
    pub seed: u64,
    pub limits: Limits,
    pub runner_digest: String,
    pub engine_version: String,
    pub policy_digest: String,
}

impl Manifest {
    pub fn new(seed: u64, limits: Limits, runner_digest: String) -> Result<Self> {
        let manifest = Self {
            version: 1,
            seed,
            limits,
            runner_digest,
            engine_version: ENGINE_VERSION.into(),
            policy_digest: Policy::strict().digest(),
        };
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn validate(&self) -> Result<()> {
        self.limits.validate()?;
        ensure!(self.version == 1, "unsupported development manifest");
        ensure!(
            self.engine_version == ENGINE_VERSION,
            "engine version mismatch"
        );
        ensure!(
            self.policy_digest == Policy::strict().digest(),
            "policy mismatch"
        );
        let digest = self.runner_digest.strip_prefix("sha256:").unwrap_or("");
        ensure!(
            digest.len() == 64
                && digest
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            "invalid runner digest"
        );
        Ok(())
    }

    pub fn digest(&self) -> Result<String> {
        self.validate()?;
        let mut hash = Sha256::new();
        hash.update(b"tandem-development-job-v1\0");
        hash.update(serde_json::to_vec(self)?);
        Ok(format!("sha256:{:x}", hash.finalize()))
    }
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct Job {
    pub id: Uuid,
    pub manifest: Json<Manifest>,
    pub manifest_digest: String,
    pub state: String,
    pub attempts: i32,
    pub fence: i64,
    pub lease_until: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub deadline: DateTime<Utc>,
    pub artifact: Option<Json<Artifact>>,
    pub failure: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Lease {
    pub id: Uuid,
    pub fence: i64,
    pub manifest: Manifest,
}

#[derive(Clone, Copy, Debug)]
pub enum Failure {
    RunnerFailed,
    InvalidArtifact,
    SandboxUnavailable,
    RunnerMismatch,
    Timeout,
}

impl Failure {
    fn as_str(self) -> &'static str {
        match self {
            Self::RunnerFailed => "runner_failed",
            Self::InvalidArtifact => "invalid_artifact",
            Self::SandboxUnavailable => "sandbox_unavailable",
            Self::RunnerMismatch => "runner_mismatch",
            Self::Timeout => "timeout",
        }
    }
}

pub async fn submit(db: &PgPool, manifest: Manifest) -> Result<Uuid> {
    let digest = manifest.digest()?;
    sqlx::query("INSERT INTO development_jobs (id, manifest, manifest_digest) VALUES ($1,$2,$3) ON CONFLICT (manifest_digest) DO NOTHING")
        .bind(Uuid::new_v4()).bind(Json(manifest)).bind(&digest).execute(db).await?;
    Ok(
        sqlx::query_scalar("SELECT id FROM development_jobs WHERE manifest_digest = $1")
            .bind(digest)
            .fetch_one(db)
            .await?,
    )
}

pub async fn get(db: &PgPool, id: Uuid) -> Result<Job> {
    Ok(
        sqlx::query_as("SELECT * FROM development_jobs WHERE id = $1")
            .bind(id)
            .fetch_one(db)
            .await?,
    )
}

pub async fn claim(db: &PgPool) -> Result<Option<Lease>> {
    let mut tx = db.begin().await?;
    let expired: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE development_jobs SET state = 'failed', failure = CASE WHEN deadline <= clock_timestamp() THEN 'deadline' ELSE 'attempts_exhausted' END,
             lease_until = NULL, updated_at = clock_timestamp()
         WHERE id IN (
             SELECT id FROM development_jobs WHERE state IN ('queued','running')
             AND (deadline <= clock_timestamp() OR (attempts >= 3 AND lease_until <= clock_timestamp()))
             ORDER BY created_at, id LIMIT 32 FOR UPDATE SKIP LOCKED
         ) RETURNING id")
        .fetch_all(&mut *tx).await?;
    sqlx::query("UPDATE development_attempts a SET finished_at = clock_timestamp(), outcome = CASE WHEN j.failure = 'deadline' THEN 'deadline' ELSE 'lease_expired' END FROM development_jobs j WHERE a.job_id = j.id AND a.job_id = ANY($1) AND a.finished_at IS NULL")
        .bind(&expired).execute(&mut *tx).await?;
    let job: Option<Job> = sqlx::query_as(
        "SELECT * FROM development_jobs WHERE deadline > clock_timestamp() AND attempts < 3
         AND (state = 'queued' OR (state = 'running' AND lease_until <= clock_timestamp()))
         ORDER BY created_at, id LIMIT 1 FOR UPDATE SKIP LOCKED",
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(job) = job else {
        tx.commit().await?;
        return Ok(None);
    };
    ensure!(
        job.manifest.0.digest()? == job.manifest_digest,
        "stored manifest mismatch"
    );
    sqlx::query("UPDATE development_attempts SET finished_at = clock_timestamp(), outcome = 'lease_expired' WHERE job_id = $1 AND finished_at IS NULL")
        .bind(job.id).execute(&mut *tx).await?;
    let fence: i64 = sqlx::query_scalar(
        "UPDATE development_jobs SET state = 'running', attempts = attempts + 1, fence = fence + 1,
         lease_until = least(deadline, clock_timestamp() + interval '30 seconds'), updated_at = clock_timestamp()
         WHERE id = $1 RETURNING fence")
        .bind(job.id).fetch_one(&mut *tx).await?;
    sqlx::query(
        "INSERT INTO development_attempts (job_id, fence, reserved_oracle_calls) VALUES ($1,$2,$3)",
    )
    .bind(job.id)
    .bind(fence)
    .bind((job.manifest.limits.oracle_calls * 2) as i32)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Some(Lease {
        id: job.id,
        fence,
        manifest: job.manifest.0,
    }))
}

pub async fn renew(db: &PgPool, lease: &Lease) -> Result<bool> {
    Ok(sqlx::query(
        "UPDATE development_jobs SET lease_until = least(deadline, clock_timestamp() + interval '30 seconds'), updated_at = clock_timestamp()
         WHERE id = $1 AND fence = $2 AND state = 'running' AND lease_until > clock_timestamp() AND deadline > clock_timestamp()")
        .bind(lease.id).bind(lease.fence).execute(db).await?.rows_affected() == 1)
}

pub async fn cancel(db: &PgPool, id: Uuid) -> Result<bool> {
    let mut tx = db.begin().await?;
    let changed = sqlx::query(
        "UPDATE development_jobs SET state = 'cancelled', lease_until = NULL, updated_at = clock_timestamp()
         WHERE id = $1 AND state IN ('queued','running')")
        .bind(id).execute(&mut *tx).await?.rows_affected() == 1;
    if changed {
        sqlx::query("UPDATE development_attempts SET finished_at = clock_timestamp(), outcome = 'cancelled' WHERE job_id = $1 AND finished_at IS NULL")
            .bind(id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(changed)
}

pub async fn complete(db: &PgPool, lease: &Lease, artifact: Artifact) -> Result<bool> {
    verify_artifact(lease, &artifact)?;
    finish(db, lease, Some(artifact), None).await
}

fn verify_artifact(lease: &Lease, artifact: &Artifact) -> Result<()> {
    ensure!(
        artifact.report.seed == lease.manifest.seed
            && artifact.report.limits == lease.manifest.limits,
        "artifact does not match frozen job"
    );
    ensure!(
        artifact.report.policy_digest == lease.manifest.policy_digest,
        "artifact policy mismatch"
    );
    artifact.verify()
}

pub async fn fail(db: &PgPool, lease: &Lease, reason: Failure) -> Result<bool> {
    finish(db, lease, None, Some(reason)).await
}

async fn finish(
    db: &PgPool,
    lease: &Lease,
    artifact: Option<Artifact>,
    failure: Option<Failure>,
) -> Result<bool> {
    let mut tx = db.begin().await?;
    let state = if artifact.is_some() {
        "completed"
    } else {
        "failed"
    };
    // The reservation covers the experiment and its deterministic development replay.
    let calls = artifact
        .as_ref()
        .map(|a| (a.report.oracle_calls * 2) as i32);
    let changed = sqlx::query(
        "UPDATE development_jobs SET state = $3, artifact = $4, failure = $5, lease_until = NULL, updated_at = clock_timestamp()
         WHERE id = $1 AND fence = $2 AND state = 'running' AND lease_until > clock_timestamp() AND deadline > clock_timestamp()
         AND manifest_digest = $6")
        .bind(lease.id).bind(lease.fence).bind(state).bind(artifact.map(Json))
        .bind(failure.map(Failure::as_str)).bind(lease.manifest.digest()?).execute(&mut *tx).await?.rows_affected() == 1;
    if changed {
        sqlx::query("UPDATE development_attempts SET finished_at = clock_timestamp(), outcome = $3, observed_oracle_calls = $4 WHERE job_id = $1 AND fence = $2")
            .bind(lease.id).bind(lease.fence).bind(state).bind(calls).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(changed)
}
