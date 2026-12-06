// SPDX-License-Identifier: AGPL-3.0-only

//! The worker against Postgres: what it refuses, what it charges, and what it is allowed to write.
//!
//! None of these tests need a working sandbox. The point of the refusal paths is that they run *before* a
//! child is spawned, so a runner that cannot execute reaches every one of them. The one case that does need
//! bubblewrap, prlimit and taskset is the end-to-end run at the bottom, and it is `#[ignore]`d so a machine
//! without them still passes.

use chrono::{DateTime, Duration, Utc};
use serde_json::json;
use sqlx::PgPool;
use std::path::{Path, PathBuf};
use tandem_research::{
    MIGRATOR,
    registry::{self, NewCycle},
};
use tandem_research_jobs::scheduler::{self, DAILY_CPU_MS, Dispatch};
use tandem_research_jobs::worker::{self, Worker};
use uuid::Uuid;

fn digest(which: char) -> String {
    format!("sha256:{}", which.to_string().repeat(64))
}

/// A cycle the registry accepts, with the addendum's ceilings well above what a test run needs.
fn cycle(seed: i64, budget_cpu_ms: i64, budget_cases: i32) -> NewCycle {
    NewCycle {
        id: Uuid::new_v4(),
        parent_id: None,
        objective: "coverage".into(),
        band: "coverage".into(),
        seed,
        selection: json!({ "families": ["quiet_reading"], "dataset": digest('7') }),
        baseline_digest: digest('8'),
        policy_digest: digest('9'),
        engine_version: "3.1.0".into(),
        schema_version: 3,
        budget_cpu_ms,
        budget_cases,
    }
}

/// A tick time past every `due_at` written above, so a cycle is eligible on the first look.
fn now() -> DateTime<Utc> {
    Utc::now() + Duration::seconds(60)
}

/// A worker whose runner is a text file. The digest is real, the binary is not, and every check the worker
/// makes before it can exec a child is reachable this way.
fn broken_worker() -> Worker {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("not-a-runner");
    std::fs::write(&source, b"this file is not an executable\n").unwrap();
    // The directory has to outlive the snapshot, so it is leaked rather than dropped.
    let worker = Worker::snapshot(&source).unwrap();
    std::mem::forget(directory);
    worker
}

/// The row the registry kept, which is the only record an operator will have later.
async fn row(db: &PgPool, id: Uuid) -> registry::ResearchCycle {
    registry::read_cycle(db, id)
        .await
        .unwrap()
        .expect("the cycle has a row")
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_sandbox_that_cannot_be_proven_leaves_a_row_saying_so(db: PgPool) {
    let queued = registry::enqueue_cycle(&db, &cycle(101, 60_000, 20))
        .await
        .unwrap()
        .0
        .id;
    let Dispatch::Runs(pickup) = scheduler::dispatch(&db, now()).await.unwrap() else {
        panic!("a queued cycle with a whole day left should be dispatched");
    };
    assert_eq!(pickup.id, queued);

    let report = worker::run_cycle(&db, &broken_worker(), &pickup)
        .await
        .unwrap();
    // The refusal is the record: a row, in the closed vocabulary, with nothing charged.
    assert_eq!(report.state, "failed");
    assert!(report.committed, "the refusal itself has to be durable");
    assert_eq!(report.charged_cpu_ms, 0);
    assert_eq!(report.charged_cases, 0);
    assert!(report.artifact_digest.is_none());
    assert!(report.proof.is_none());
    assert!(
        report
            .refusal
            .as_deref()
            .is_some_and(|reason| !reason.is_empty()),
        "a refusal that does not say why is not an audit trail"
    );
    let kept = row(&db, queued).await;
    assert_eq!(kept.state, "failed");
    assert_eq!(kept.failure.as_deref(), Some("sandbox_unavailable"));
    assert_eq!((kept.spent_cpu_ms, kept.spent_cases), (0, 0));
    assert!(kept.result.is_none());
    assert!(kept.lease_until.is_none());

    // A refused cycle is finished work: it is not handed back out, and it cost the day nothing.
    assert!(matches!(
        scheduler::dispatch(&db, now()).await.unwrap(),
        Dispatch::Idle
    ));
    assert_eq!(
        scheduler::remaining(&db).await.unwrap().cpu_ms,
        DAILY_CPU_MS
    );
}

/// Charge a closed cycle to the day. A commit does this in the same write that closes the row; the fillers
/// here only exist to move the day's total.
async fn charge(db: &PgPool, id: Uuid, cpu_ms: i64, cases: i32) {
    sqlx::query(
        "UPDATE research_cycles SET state = 'completed', spent_cpu_ms = $2, spent_cases = $3
         WHERE id = $1",
    )
    .bind(id)
    .bind(cpu_ms)
    .bind(cases)
    .execute(db)
    .await
    .unwrap();
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_run_with_no_room_left_is_refused_before_a_child_starts(db: PgPool) {
    // A cycle already leased, so its refusal has a fence to land on.
    let leased = registry::enqueue_cycle(&db, &cycle(202, 60_000, 20))
        .await
        .unwrap()
        .0
        .id;
    let Dispatch::Runs(pickup) = scheduler::dispatch(&db, now()).await.unwrap() else {
        panic!("a cycle queued against a whole day should be dispatched");
    };
    assert_eq!(pickup.id, leased);

    // The day empties while that worker is still deciding.
    for index in 0..11 {
        let spent = registry::enqueue_cycle(&db, &cycle(210 + index, 600_000, 1_000))
            .await
            .unwrap()
            .0
            .id;
        charge(&db, spent, 600_000, 1_000).await;
    }
    let last = registry::enqueue_cycle(&db, &cycle(221, 600_000, 999))
        .await
        .unwrap()
        .0
        .id;
    charge(&db, last, 500, 999).await;
    let live = scheduler::remaining(&db).await.unwrap();
    assert_eq!((live.cpu_ms, live.cases), (DAILY_CPU_MS - 6_600_500, 1));

    // One case of room is not a case and its control, so no child is spawned and no sandbox is claimed.
    let report = worker::run_cycle(&db, &broken_worker(), &pickup)
        .await
        .unwrap();
    assert!(
        report.committed,
        "the holder of a fence may always record its own refusal: {:?}",
        report.refusal
    );
    assert_eq!(report.charged_cpu_ms, 0);
    assert!(
        report.proof.is_none(),
        "a cycle that cannot be afforded is never proven"
    );
    let kept = row(&db, leased).await;
    assert_eq!(kept.state, "failed");
    assert_eq!(kept.failure.as_deref(), Some("budget_exhausted"));
    assert_eq!((kept.spent_cpu_ms, kept.spent_cases), (0, 0));
    assert!(kept.lease_until.is_none());

    // A queue with work in it and a day with no room in it is a budget answer, not a lease.
    let waiting = registry::enqueue_cycle(&db, &cycle(203, 60_000, 20))
        .await
        .unwrap()
        .0
        .id;
    assert!(matches!(
        scheduler::dispatch(&db, now()).await.unwrap(),
        Dispatch::OverBudget
    ));
    let untouched = row(&db, waiting).await;
    assert_eq!(untouched.state, "queued");
    assert_eq!(untouched.fence, 0);
    assert_eq!(untouched.attempts, 0);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_budget_with_no_control_case_is_an_alarm_not_a_run(db: PgPool) {
    // One case is a legal budget and an unanswerable experiment: with no control, nothing it "found" means.
    let queued = registry::enqueue_cycle(&db, &cycle(301, 60_000, 1))
        .await
        .unwrap()
        .0
        .id;
    let Dispatch::Runs(pickup) = scheduler::dispatch(&db, now()).await.unwrap() else {
        panic!("a one-case cycle is affordable, so it is dispatched");
    };
    let report = worker::run_cycle(&db, &broken_worker(), &pickup)
        .await
        .unwrap();
    assert!(report.committed);
    assert_eq!(report.charged_cpu_ms, 0);
    assert!(
        report
            .refusal
            .as_deref()
            .is_some_and(|reason| reason.contains("control"))
    );
    let kept = row(&db, queued).await;
    assert_eq!(kept.state, "failed");
    assert_eq!(kept.failure.as_deref(), Some("invariant_alarm"));
    // The scheduler's refusal never reached the proof stage, so no sandbox was ever claimed.
    assert!(report.proof.is_none());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_stale_pickup_writes_nothing_and_says_so(db: PgPool) {
    let queued = registry::enqueue_cycle(&db, &cycle(401, 60_000, 20))
        .await
        .unwrap()
        .0
        .id;
    let Dispatch::Runs(pickup) = scheduler::dispatch(&db, now()).await.unwrap() else {
        panic!("the cycle should be dispatched");
    };
    // Another worker reclaims the lease while this one is still holding its pickup.
    sqlx::query("UPDATE research_cycles SET fence = fence + 1 WHERE id = $1")
        .bind(queued)
        .execute(&db)
        .await
        .unwrap();
    let err = worker::run_cycle(&db, &broken_worker(), &pickup)
        .await
        .expect_err("a pickup whose fence moved cannot be run");
    assert!(err.to_string().contains("fence"));
    // The row moved on, uncharged and still running under the new fence.
    let kept = row(&db, queued).await;
    assert_eq!(kept.state, "running");
    assert_eq!(kept.fence, pickup.fence + 1);
    assert_eq!((kept.spent_cpu_ms, kept.spent_cases), (0, 0));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_closed_cycle_moves_the_day_and_the_operator_can_stop_one(db: PgPool) {
    let before = scheduler::remaining(&db).await.unwrap();
    let queued = registry::enqueue_cycle(&db, &cycle(501, 60_000, 20))
        .await
        .unwrap()
        .0
        .id;
    let Dispatch::Runs(pickup) = scheduler::dispatch(&db, now()).await.unwrap() else {
        panic!("the cycle should be dispatched");
    };

    // A close is what charges the day: the write and the spend are the same statement.
    assert!(
        registry::commit_cycle(
            &db,
            pickup.id,
            pickup.fence,
            registry::CycleClose::Completed,
            &registry::CycleOutcome::completed(30_000, 12, json!({ "cases": 12 }))
        )
        .await
        .unwrap()
    );
    let after = scheduler::remaining(&db).await.unwrap();
    assert_eq!(before.cpu_ms - after.cpu_ms, 30_000);
    assert_eq!(before.cases - after.cases, 12);
    let kept = row(&db, queued).await;
    assert_eq!(kept.state, "completed");
    assert!(kept.lease_until.is_none());

    // A second cycle, stopped by the operator while it ran: the flag lands, the row keeps its holder.
    let live = registry::enqueue_cycle(&db, &cycle(502, 60_000, 20))
        .await
        .unwrap()
        .0
        .id;
    let running = scheduler::dispatch(&db, now()).await.unwrap();
    let Dispatch::Runs(second) = running else {
        panic!("the second cycle should be dispatched");
    };
    assert_eq!(second.id, live);
    let stopped = worker::cancel(&db, live, registry::Cancellation::Operator)
        .await
        .unwrap()
        .expect("a running cycle can be asked to stop");
    assert_eq!(stopped.state, "running");
    assert!(stopped.cancelled);
    assert_eq!(
        stopped.cancellation_reason.as_deref(),
        Some("operator"),
        "the reason is filed with the flag, as the column requires"
    );
    // Nothing to stop a second time: it is already cancelled.
    assert!(
        worker::cancel(&db, live, registry::Cancellation::Deadline)
            .await
            .unwrap()
            .is_none()
    );
    // The holder sees the flag on its next heartbeat and closes the cycle with what it measured.
    let status = registry::cycle_status(&db, live, second.fence)
        .await
        .unwrap()
        .expect("the holder still has its fence");
    assert!(status.cancelled);
    assert!(
        registry::commit_cycle(
            &db,
            live,
            second.fence,
            registry::CycleClose::Cancelled,
            &registry::CycleOutcome::completed(
                5_000,
                2,
                json!({ "cancelled_during_run": true, "wall_ms": 5_000 })
            )
        )
        .await
        .unwrap()
    );
    let closed = row(&db, live).await;
    assert_eq!(closed.state, "cancelled");
    assert_eq!(closed.cancellation_reason.as_deref(), Some("operator"));
    assert_eq!((closed.spent_cpu_ms, closed.spent_cases), (5_000, 2));
    assert_eq!(
        scheduler::remaining(&db).await.unwrap().cpu_ms,
        before.cpu_ms - 35_000,
        "a stopped cycle still pays for what it spent"
    );
}

/// The proof, the sandbox line and one real cycle, end to end. Needs bubblewrap, prlimit and taskset, and
/// the `tandem-research` binary: `TANDEM_RESEARCH_RUNNER=/path/to/tandem-research cargo test -- --ignored`.
#[cfg(target_os = "linux")]
#[sqlx::test(migrator = "MIGRATOR")]
#[ignore = "requires Linux user namespaces, bubblewrap, prlimit and taskset"]
async fn a_real_cycle_is_proved_run_and_filed(db: PgPool) {
    let runner = std::env::var("TANDEM_RESEARCH_RUNNER")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            Path::new(env!("CARGO_BIN_EXE_tandem-research-jobs"))
                .parent()
                .expect("the built binaries share a directory")
                .join("tandem-research")
        });
    assert!(
        runner.exists(),
        "set TANDEM_RESEARCH_RUNNER to the built tandem-research binary; looked at {runner:?}"
    );
    let worker = Worker::snapshot(&runner).unwrap();

    // The ceilings a cycle will get, measured on this machine rather than assumed about it.
    let limits = tandem_research_jobs::runner::Limits::for_cycle(60_000);
    let proof = worker::prove(&worker, &limits)
        .await
        .expect("isolation should be provable on a research host");
    assert_eq!(proof.allowed_cpus, 1, "one vCPU is the whole point");
    assert!(proof.network_blocked && proof.environment_hidden && proof.host_paths_hidden);
    assert_eq!(proof.cpu_seconds, limits.cpu_seconds);
    assert!(proof.address_space_bytes <= limits.address_space_bytes);
    assert!(proof.is_current(Utc::now()));
    assert!(worker.digest().starts_with("sha256:"));

    // A cycle frozen at exactly what this engine and policy produce, because the artifact has to agree with
    // the row rather than the other way round.
    let queued = registry::enqueue_cycle(
        &db,
        &NewCycle {
            policy_digest: tandem_engine::Policy::strict().digest(),
            engine_version: tandem_engine::ENGINE_VERSION.into(),
            schema_version: 1,
            ..cycle(601, 60_000, 20)
        },
    )
    .await
    .unwrap()
    .0
    .id;
    let Dispatch::Runs(pickup) = scheduler::dispatch(&db, now()).await.unwrap() else {
        panic!("the cycle should be dispatched");
    };
    let report = worker::run_cycle(&db, &worker, &pickup).await.unwrap();
    assert!(report.committed, "refused: {:?}", report.refusal.as_deref());
    assert_eq!(report.state, "completed");
    assert!(report.artifact_digest.is_some());
    let kept = row(&db, queued).await;
    assert_eq!(kept.state, "completed");
    assert!(
        kept.spent_cpu_ms > 0,
        "a run that did nothing costs nothing"
    );
    assert!(kept.spent_cpu_ms <= kept.budget_cpu_ms);
    assert!(kept.spent_cases <= kept.budget_cases);
    let result = kept.result.expect("a completed cycle has evidence").0;
    assert_eq!(result["seed"], json!(kept.seed));
    assert_eq!(
        result["artifact_digest"],
        json!(report.artifact_digest.unwrap())
    );
    assert_eq!(result["sandbox"]["allowed_cpus"], json!(1));

    // The row's own account of what it ran reproduces: the artifact digest is the answer's, not a claim.
    let counts = registry::registry_counts(&db).await.unwrap();
    assert_eq!(counts["cycles"]["completed"], json!(1));
}
