// SPDX-License-Identifier: AGPL-3.0-only

use sqlx::PgPool;
use tandem_research::{Artifact, Limits, run};
use tandem_research_jobs::{
    Failure, MIGRATOR, Manifest, cancel, claim, complete, fail, get, renew, submit,
};
use uuid::Uuid;

fn manifest(seed: u64) -> Manifest {
    Manifest::new(
        seed,
        Limits {
            pairs: 5,
            oracle_calls: 100,
            reduction_calls: 0,
        },
        format!("sha256:{}", "0".repeat(64)),
    )
    .unwrap()
}

async fn expire(db: &PgPool, id: Uuid) {
    sqlx::query("UPDATE development_jobs SET lease_until = clock_timestamp() - interval '1 second' WHERE id = $1")
        .bind(id).execute(db).await.unwrap();
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn duplicate_manifests_and_concurrent_claims_are_idempotent(db: PgPool) {
    let (a, b) = tokio::join!(submit(&db, manifest(1)), submit(&db, manifest(1)));
    let id = a.unwrap();
    assert_eq!(id, b.unwrap());
    let (a, b) = tokio::join!(claim(&db), claim(&db));
    let claims: Vec<_> = [a.unwrap(), b.unwrap()].into_iter().flatten().collect();
    assert_eq!(claims.len(), 1);
    assert_eq!(claims[0].id, id);
    assert_eq!(get(&db, id).await.unwrap().attempts, 1);
    assert!(renew(&db, &claims[0]).await.unwrap());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn expired_workers_cannot_renew_or_publish_after_reclaim(db: PgPool) {
    let id = submit(&db, manifest(2)).await.unwrap();
    let old = claim(&db).await.unwrap().unwrap();
    expire(&db, id).await;
    assert!(!renew(&db, &old).await.unwrap());
    let current = claim(&db).await.unwrap().unwrap();
    assert!(current.fence > old.fence);
    let artifact = Artifact::new(run(2, current.manifest.limits).unwrap()).unwrap();
    assert!(!complete(&db, &old, artifact.clone()).await.unwrap());
    assert!(!fail(&db, &old, Failure::RunnerFailed).await.unwrap());
    assert!(complete(&db, &current, artifact.clone()).await.unwrap());
    assert!(!complete(&db, &current, artifact.clone()).await.unwrap());
    let job = get(&db, id).await.unwrap();
    assert_eq!(job.state, "completed");
    assert_eq!(job.artifact.unwrap().0, artifact);
    let attempts: Vec<(String, Option<i32>)> = sqlx::query_as("SELECT outcome, observed_oracle_calls FROM development_attempts WHERE job_id = $1 ORDER BY fence")
        .bind(id).fetch_all(&db).await.unwrap();
    assert_eq!(attempts[0], ("lease_expired".into(), None));
    assert_eq!(attempts[1].0, "completed");
    assert!(attempts[1].1.is_some());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn cancellation_blocks_renewal_finalization_and_resubmission(db: PgPool) {
    let id = submit(&db, manifest(3)).await.unwrap();
    let lease = claim(&db).await.unwrap().unwrap();
    assert!(cancel(&db, id).await.unwrap());
    assert!(!cancel(&db, id).await.unwrap());
    assert!(!renew(&db, &lease).await.unwrap());
    assert!(!fail(&db, &lease, Failure::RunnerFailed).await.unwrap());
    assert!(claim(&db).await.unwrap().is_none());
    assert_eq!(submit(&db, manifest(3)).await.unwrap(), id);
    assert_eq!(get(&db, id).await.unwrap().state, "cancelled");
    let calls: Option<i32> = sqlx::query_scalar(
        "SELECT observed_oracle_calls FROM development_attempts WHERE job_id = $1",
    )
    .bind(id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert!(calls.is_none());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn exhausted_attempts_and_deadlines_are_terminal(db: PgPool) {
    let id = submit(&db, manifest(4)).await.unwrap();
    for expected in 1..=3 {
        let lease = claim(&db).await.unwrap().unwrap();
        assert_eq!(lease.fence, expected);
        expire(&db, id).await;
    }
    assert!(claim(&db).await.unwrap().is_none());
    let job = get(&db, id).await.unwrap();
    assert_eq!(job.attempts, 3);
    assert_eq!(job.failure.as_deref(), Some("attempts_exhausted"));
    let reserved: i64 = sqlx::query_scalar(
        "SELECT sum(reserved_oracle_calls) FROM development_attempts WHERE job_id = $1",
    )
    .bind(id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(reserved, 600);
    let next = submit(&db, manifest(5)).await.unwrap();
    sqlx::query("UPDATE development_jobs SET deadline = clock_timestamp() - interval '1 second' WHERE id = $1")
        .bind(next).execute(&db).await.unwrap();
    assert!(claim(&db).await.unwrap().is_none());
    assert_eq!(
        get(&db, next).await.unwrap().failure.as_deref(),
        Some("deadline")
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn invalid_results_do_not_commit_and_failures_are_not_retried(db: PgPool) {
    let id = submit(&db, manifest(6)).await.unwrap();
    let lease = claim(&db).await.unwrap().unwrap();
    let wrong = Artifact::new(run(7, lease.manifest.limits).unwrap()).unwrap();
    assert!(complete(&db, &lease, wrong).await.is_err());
    let mut tampered = Artifact::new(run(6, lease.manifest.limits).unwrap()).unwrap();
    tampered.report.oracle_calls += 1;
    assert!(complete(&db, &lease, tampered).await.is_err());
    assert!(fail(&db, &lease, Failure::InvalidArtifact).await.unwrap());
    assert!(claim(&db).await.unwrap().is_none());
    assert_eq!(
        get(&db, id).await.unwrap().failure.as_deref(),
        Some("invalid_artifact")
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn cancellation_and_completion_commit_only_one_terminal_state(db: PgPool) {
    for seed in 10..20 {
        let id = submit(&db, manifest(seed)).await.unwrap();
        let lease = claim(&db).await.unwrap().unwrap();
        let artifact = Artifact::new(run(seed, lease.manifest.limits).unwrap()).unwrap();
        let (cancelled, completed) = tokio::join!(cancel(&db, id), complete(&db, &lease, artifact));
        assert_ne!(cancelled.unwrap(), completed.unwrap());
        let job = get(&db, id).await.unwrap();
        assert!(matches!(job.state.as_str(), "cancelled" | "completed"));
        assert_eq!(job.artifact.is_some(), job.state == "completed");
        let outcome: String =
            sqlx::query_scalar("SELECT outcome FROM development_attempts WHERE job_id = $1")
                .bind(id)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(outcome, job.state);
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_changed_manifest_or_expired_lease_cannot_finalize(db: PgPool) {
    let id = submit(&db, manifest(30)).await.unwrap();
    let lease = claim(&db).await.unwrap().unwrap();
    let mut changed = lease.clone();
    changed.manifest.seed = 31;
    let artifact = Artifact::new(run(31, changed.manifest.limits).unwrap()).unwrap();
    assert!(!complete(&db, &changed, artifact).await.unwrap());
    expire(&db, id).await;
    let artifact = Artifact::new(run(30, lease.manifest.limits).unwrap()).unwrap();
    assert!(!complete(&db, &lease, artifact).await.unwrap());
    assert_eq!(get(&db, id).await.unwrap().state, "running");
}

#[test]
fn invalid_manifests_are_rejected_without_work() {
    let mut invalid = manifest(1);
    invalid.limits.pairs = 501;
    assert!(invalid.validate().is_err());
    let mut invalid = manifest(1);
    invalid.runner_digest = "not-a-digest".into();
    assert!(invalid.validate().is_err());
    let mut invalid = manifest(1);
    invalid.engine_version = "unapproved".into();
    assert!(invalid.validate().is_err());
    assert_eq!(manifest(1).digest().unwrap(), manifest(1).digest().unwrap());
    assert_ne!(manifest(1).digest().unwrap(), manifest(2).digest().unwrap());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_database_holding_participants_is_refused(db: PgPool) {
    // One migration chain means the product's tables exist in a research database whether or not anyone
    // has ever signed in. An empty schema passes; a single member stops the run.
    tandem_research_jobs::ensure_research_database(&db)
        .await
        .expect("a fresh research database is a research database");
    sqlx::query("INSERT INTO users (id, handle) VALUES ($1, 'someone')")
        .bind(Uuid::new_v4())
        .execute(&db)
        .await
        .unwrap();
    let err = tandem_research_jobs::ensure_research_database(&db)
        .await
        .expect_err("a database with a member in it is not a research database");
    assert!(err.to_string().contains("participant users rows"), "{err}");
}
