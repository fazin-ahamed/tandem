// SPDX-License-Identifier: AGPL-3.0-only

//! The scheduler against Postgres: what a tick decides, what a lease means, and what an operator can see.

use chrono::{DateTime, Duration, Utc};
use serde_json::json;
use sqlx::PgPool;
use std::collections::BTreeMap;
use tandem_research::{
    MIGRATOR,
    registry::{self, NewCycle},
};
use tandem_research_jobs::scheduler::{
    self, DAILY_CASES, DAILY_CPU_MS, Dispatch, FLOORS, Hold, LEASE_SECONDS, MAX_ATTEMPTS, Reading,
    Remaining, Thresholds,
};
use uuid::Uuid;

fn digest(which: char) -> String {
    format!("sha256:{}", which.to_string().repeat(64))
}

/// A cycle the registry will accept, waiting in `band` from the moment it was made.
fn cycle(band: &str, seed: i64) -> NewCycle {
    NewCycle {
        id: Uuid::new_v4(),
        parent_id: None,
        objective: band.into(),
        band: band.into(),
        seed,
        selection: json!({ "families": ["quiet_reading"], "dataset": digest('7') }),
        baseline_digest: digest('8'),
        policy_digest: digest('9'),
        engine_version: "3.1.0".into(),
        schema_version: 3,
        budget_cpu_ms: 10_000,
        budget_cases: 10,
    }
}

/// Queue one cycle per band named, each a different frozen question.
async fn enqueue(db: &PgPool, bands: &[&str]) -> Vec<Uuid> {
    let mut ids = Vec::new();
    for (offset, band) in bands.iter().enumerate() {
        let seed = 1_000 + offset as i64 + band.len() as i64 * 100;
        let (row, inserted) = registry::enqueue_cycle(db, &cycle(band, seed))
            .await
            .unwrap();
        assert!(inserted, "the {band} cycle should be new");
        assert_eq!(row.state, "queued");
        ids.push(row.id);
    }
    ids
}

/// A tick time past every `due_at` written above, so a cycle is eligible on the first look.
fn now() -> DateTime<Utc> {
    Utc::now() + Duration::seconds(60)
}

/// What a cycle has already cost the day, once it is finished. Written directly: the point here is the day's
/// total, and the registry's own spend call needs a live fence to say it.
async fn spend(db: &PgPool, ids: &[Uuid], cpu_ms: i64, cases: i32) {
    for id in ids {
        sqlx::query(
            "UPDATE research_cycles SET state = 'completed', spent_cpu_ms = $2, spent_cases = $3,
                    attempts = 1, lease_until = NULL, updated_at = clock_timestamp()
             WHERE id = $1",
        )
        .bind(id)
        .bind(cpu_ms)
        .bind(cases)
        .execute(db)
        .await
        .unwrap();
    }
}

async fn expire_lease(db: &PgPool, id: Uuid) {
    sqlx::query("UPDATE research_cycles SET lease_until = clock_timestamp() - interval '1 second' WHERE id = $1")
        .bind(id)
        .execute(db)
        .await
        .unwrap();
}

const CLEAN: Reading = Reading {
    queue_delay_ms: 0,
    storage_used_pct: 10,
    health_failures: 0,
};

const L: Thresholds = Thresholds::STANDARD;

fn picked(what: Dispatch) -> Uuid {
    match what {
        Dispatch::Runs(pickup) => pickup.id,
        other => panic!("expected a dispatched cycle, got {other:?}"),
    }
}

async fn dispatched(db: &PgPool) -> BTreeMap<&'static str, u64> {
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT band, count(*)::bigint FROM research_cycles WHERE attempts > 0 GROUP BY band",
    )
    .fetch_all(db)
    .await
    .unwrap();
    let mut out: BTreeMap<&'static str, u64> = FLOORS.iter().map(|(b, _)| (*b, 0)).collect();
    for (band, n) in rows {
        if let Some((known, _)) = FLOORS.iter().find(|(b, _)| *b == band.as_str()) {
            out.insert(known, n as u64);
        }
    }
    out
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_queued_cycle_runs_once_and_a_tick_that_found_nothing_writes_nothing(db: PgPool) {
    assert_eq!(scheduler::control(&db).await.unwrap().hold(), None);
    assert_eq!(
        scheduler::dispatch(&db, now()).await.unwrap(),
        Dispatch::Idle
    );

    enqueue(&db, &["coverage"]).await;
    let Dispatch::Runs(first) = scheduler::dispatch(&db, now()).await.unwrap() else {
        panic!("a due cycle should run");
    };
    assert_eq!(first.band, "coverage");
    assert_eq!(first.fence, 1);
    assert!(!first.reclaimed);
    assert_eq!(first.budget_cpu_ms, 10_000);
    assert_eq!(first.budget_cases, 10);

    // The lease is live, so the same cycle is not handed out twice and there is nothing else to run.
    assert_eq!(
        scheduler::dispatch(&db, now()).await.unwrap(),
        Dispatch::Idle
    );
    let row: (String, i64, i16, DateTime<Utc>) = sqlx::query_as(
        "SELECT state, fence, attempts, lease_until FROM research_cycles WHERE id = $1",
    )
    .bind(first.id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(row.0, "running");
    assert_eq!((row.1, row.2), (1, 1));
    assert!(row.3 > now(), "the lease was set from the tick time");
    assert!(row.3 - now() <= Duration::seconds(LEASE_SECONDS));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_reading_holds_research_and_only_the_lower_line_releases_it(db: PgPool) {
    enqueue(&db, &["coverage", "integrity"]).await;
    assert!(matches!(
        scheduler::dispatch(&db, now()).await.unwrap(),
        Dispatch::Runs(_)
    ));

    // Thirty seconds of ingestion backlog is the pause line, and it stops the next tick.
    assert_eq!(
        scheduler::observe(
            &db,
            &Reading {
                queue_delay_ms: 31_000,
                ..CLEAN
            },
            &L
        )
        .await
        .unwrap(),
        Some(Hold::QueueDelay)
    );
    assert_eq!(
        scheduler::dispatch(&db, now()).await.unwrap(),
        Dispatch::Held(Hold::QueueDelay)
    );
    // The queue is better but not inside the resume line, so research still does not run.
    assert_eq!(
        scheduler::observe(
            &db,
            &Reading {
                queue_delay_ms: 20_000,
                ..CLEAN
            },
            &L
        )
        .await
        .unwrap(),
        Some(Hold::QueueDelay)
    );
    assert_eq!(
        scheduler::dispatch(&db, now()).await.unwrap(),
        Dispatch::Held(Hold::QueueDelay)
    );
    // Under the resume line it lets go, and the held cycles were never cancelled or lost.
    assert_eq!(
        scheduler::observe(&db, &CLEAN, &L).await.unwrap(),
        None,
        "the reading itself is clean now"
    );
    let switch = scheduler::control(&db).await.unwrap();
    assert!(!switch.paused);
    assert_eq!(switch.automatic(), None);
    assert_eq!(switch.observed_queue_delay_ms, Some(0));
    assert!(matches!(
        scheduler::dispatch(&db, now()).await.unwrap(),
        Dispatch::Runs(_)
    ));

    // A pause costs no work: both cycles are still there, and the second one is the one still owed.
    let states: Vec<(String, bool)> =
        sqlx::query_as("SELECT state, cancelled FROM research_cycles ORDER BY band")
            .fetch_all(&db)
            .await
            .unwrap();
    assert_eq!(states.len(), 2, "nothing was dropped for being held");
    assert!(states.iter().all(|(_, cancelled)| !cancelled));
    assert!(
        states.iter().all(|(state, _)| state == "running"),
        "the held cycle ran as soon as the queue came back: {states:?}"
    );
    assert_eq!(
        scheduler::dispatch(&db, now()).await.unwrap(),
        Dispatch::Idle
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_operator_stop_wins_and_survives_every_clean_reading(db: PgPool) {
    enqueue(&db, &["exploration"]).await;
    let switch = scheduler::operator_hold(&db, true).await.unwrap();
    assert!(switch.operator_hold && switch.paused);

    // A clean set of gauges does not restart what an operator stopped (I30).
    assert_eq!(scheduler::observe(&db, &CLEAN, &L).await.unwrap(), None);
    assert_eq!(
        scheduler::dispatch(&db, now()).await.unwrap(),
        Dispatch::Held(Hold::Operator)
    );
    let switch = scheduler::control(&db).await.unwrap();
    assert!(
        switch.paused,
        "the operator hold alone keeps research stopped"
    );
    assert_eq!(switch.hold(), Some(Hold::Operator));
    assert_eq!(switch.automatic(), None);
    assert_eq!(
        scheduler::report(&db, &L).await.unwrap().hold,
        Some(Hold::Operator)
    );

    // An automatic hold found while stopped is recorded but stays behind the operator's word.
    scheduler::observe(
        &db,
        &Reading {
            health_failures: 5,
            ..CLEAN
        },
        &L,
    )
    .await
    .unwrap();
    assert_eq!(
        scheduler::dispatch(&db, now()).await.unwrap(),
        Dispatch::Held(Hold::Operator)
    );
    assert_eq!(
        scheduler::control(&db).await.unwrap().automatic(),
        Some(Hold::Health)
    );

    // The operator lifts the stop; the health hold it learned about is its own decision to make.
    scheduler::operator_hold(&db, false).await.unwrap();
    assert_eq!(
        scheduler::dispatch(&db, now()).await.unwrap(),
        Dispatch::Held(Hold::Health)
    );
    scheduler::observe(&db, &CLEAN, &L).await.unwrap();
    assert!(picked(scheduler::dispatch(&db, now()).await.unwrap()) != Uuid::nil());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_lapsed_lease_is_reclaimed_under_a_higher_fence(db: PgPool) {
    let ids = enqueue(&db, &["coverage"]).await;
    let first = match scheduler::dispatch(&db, now()).await.unwrap() {
        Dispatch::Runs(pickup) => pickup,
        other => panic!("{other:?}"),
    };
    assert_eq!(first.id, ids[0]);

    // The worker dies with the lease still held. A new tick takes the cycle back.
    expire_lease(&db, first.id).await;
    let second = match scheduler::dispatch(&db, now()).await.unwrap() {
        Dispatch::Runs(pickup) => pickup,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        second.id, first.id,
        "the same cycle, not a second copy of it"
    );
    assert!(second.reclaimed);
    assert!(
        second.fence > first.fence,
        "the fence only ever moves forward"
    );
    let row: (i64, i16) =
        sqlx::query_as("SELECT fence, attempts FROM research_cycles WHERE id = $1")
            .bind(first.id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(row, (2, 2));
    // One cycle, one row: a reclaim is not new work and does not count twice against the floors.
    assert_eq!(dispatched(&db).await.get("coverage").copied(), Some(1));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn two_workers_ticking_at_the_same_moment_are_handed_different_cycles(db: PgPool) {
    let ids = enqueue(&db, &["coverage", "coverage", "coverage"]).await;
    for id in &ids {
        sqlx::query("UPDATE research_cycles SET due_at = clock_timestamp() - interval '1 hour' WHERE id = $1")
            .bind(id)
            .execute(&db)
            .await
            .unwrap();
    }
    let (a, b) = tokio::join!(
        scheduler::dispatch(&db, now()),
        scheduler::dispatch(&db, now())
    );
    let taken: Vec<Uuid> = [a.unwrap(), b.unwrap()]
        .into_iter()
        .filter_map(|d| match d {
            Dispatch::Runs(pickup) => Some(pickup.id),
            _ => None,
        })
        .collect();
    assert_eq!(taken.len(), 2, "both workers should be given work");
    assert_ne!(
        taken[0], taken[1],
        "one cycle cannot be leased to two workers"
    );
    assert!(ids.contains(&taken[0]) && ids.contains(&taken[1]));

    // One cycle is left of the three, and it is the one neither tick was given.
    let third = picked(scheduler::dispatch(&db, now()).await.unwrap());
    assert!(![taken[0], taken[1]].contains(&third));
    assert_eq!(
        scheduler::dispatch(&db, now()).await.unwrap(),
        Dispatch::Idle
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_floors_decide_which_waiting_band_runs(db: PgPool) {
    // Plenty of work in every band, so a tick always has a choice to make.
    let bands: Vec<&str> = ["coverage", "integrity", "exploration"]
        .iter()
        .flat_map(|band| std::iter::repeat_n(*band, 6))
        .collect();
    for (offset, band) in bands.iter().enumerate() {
        let cycle = NewCycle {
            band: (*band).into(),
            objective: (*band).into(),
            ..cycle(band, offset as i64)
        };
        registry::enqueue_cycle(&db, &cycle).await.unwrap();
    }

    let mut sequence = Vec::new();
    for _ in 0..10 {
        let Dispatch::Runs(pickup) = scheduler::dispatch(&db, now()).await.unwrap() else {
            panic!("tick {} found no work", sequence.len() + 1);
        };
        sequence.push(pickup.band);
    }
    assert_eq!(
        sequence,
        [
            "coverage",
            "integrity",
            "exploration",
            "coverage",
            "integrity",
            "coverage",
            "integrity",
            "exploration",
            "coverage",
            "integrity",
        ],
        "40/40/20, with no band starved"
    );
    let given = dispatched(&db).await;
    assert_eq!(given.get("coverage").copied(), Some(4), "{given:?}");
    assert_eq!(given.get("integrity").copied(), Some(4));
    assert_eq!(given.get("exploration").copied(), Some(2));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_day_that_cannot_afford_the_work_is_said_out_loud(db: PgPool) {
    assert_eq!(
        scheduler::remaining(&db).await.unwrap(),
        Remaining {
            cpu_ms: DAILY_CPU_MS,
            cases: DAILY_CASES
        },
        "a fresh day is the whole ceiling"
    );

    // Spend the day down to 4 s of CPU and 4 cases, using cycles of the largest size the registry accepts.
    let mut filled = Vec::new();
    for n in 0..(DAILY_CPU_MS / registry::NewCycle::MAX_BUDGET_CPU_MS) {
        let band = FLOORS[n as usize % FLOORS.len()].0;
        let cycle = NewCycle {
            budget_cpu_ms: DAILY_CPU_MS / 12,
            budget_cases: 1_000,
            ..cycle(band, 500 + n)
        };
        filled.push(registry::enqueue_cycle(&db, &cycle).await.unwrap().0.id);
    }
    assert_eq!(filled.len(), 12);
    let (eleven, last) = filled.split_at(11);
    for id in eleven {
        spend(&db, &[*id], DAILY_CPU_MS / 12, 1_000).await;
    }
    spend(&db, last, DAILY_CPU_MS / 12 - 4_000, 996).await;
    assert_eq!(
        scheduler::remaining(&db).await.unwrap(),
        Remaining {
            cpu_ms: 4_000,
            cases: 4
        },
        "twelve maximum cycles are exactly the day"
    );

    // A cycle that costs more than that waits, and the tick says the budget is why rather than that it found
    // nothing to do.
    let queued = enqueue(&db, &["coverage"]).await;
    assert_eq!(
        scheduler::dispatch(&db, now()).await.unwrap(),
        Dispatch::OverBudget
    );
    assert!(
        !scheduler::control(&db).await.unwrap().paused,
        "a spent day is not a hold, and the report must not say it is"
    );

    // The same cycle, made small enough to fit, runs at once: the ceiling gated it, not the query.
    sqlx::query("UPDATE research_cycles SET budget_cpu_ms = 4_000, budget_cases = 4 WHERE id = $1")
        .bind(queued[0])
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        picked(scheduler::dispatch(&db, now()).await.unwrap()),
        queued[0]
    );

    // With the last of the day spent, a queue of real work cannot be afforded at all.
    spend(&db, last, DAILY_CPU_MS / 12, 1_000).await;
    enqueue(&db, &["integrity"]).await;
    assert_eq!(
        scheduler::remaining(&db).await.unwrap(),
        Remaining {
            cpu_ms: 0,
            cases: 0
        }
    );
    assert_eq!(
        scheduler::dispatch(&db, now()).await.unwrap(),
        Dispatch::OverBudget
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_cycle_given_up_on_is_reported_and_never_run_again(db: PgPool) {
    let ids = enqueue(&db, &["coverage"]).await;
    sqlx::query("UPDATE research_cycles SET state = 'running', attempts = $2, lease_until = clock_timestamp() - interval '1 second' WHERE id = $1")
        .bind(ids[0])
        .bind(MAX_ATTEMPTS)
        .execute(&db)
        .await
        .unwrap();

    // Three attempts is the ceiling the queue itself sets, so the scheduler leaves it for an operator.
    assert_eq!(
        scheduler::dispatch(&db, now()).await.unwrap(),
        Dispatch::Idle
    );
    let report = scheduler::report(&db, &L).await.unwrap();
    assert_eq!(report.abandoned, 1, "{report:?}");
    assert_eq!(report.running, 1);
    assert_eq!(report.waiting.get("coverage").copied(), Some(0));
    assert_eq!(report.hold, None);

    // Cancelling it by hand takes it out of the scheduler's way.
    sqlx::query("UPDATE research_cycles SET cancelled = true, cancellation_reason = 'operator', state = 'cancelled' WHERE id = $1")
        .bind(ids[0])
        .execute(&db)
        .await
        .unwrap();
    let report = scheduler::report(&db, &L).await.unwrap();
    assert_eq!((report.running, report.abandoned), (0, 0));
    assert!(!report.paused);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_report_is_the_switchboard_the_gauges_and_the_day(db: PgPool) {
    enqueue(
        &db,
        &["coverage", "integrity", "exploration", "exploration"],
    )
    .await;
    scheduler::observe(
        &db,
        &Reading {
            storage_used_pct: 95,
            ..CLEAN
        },
        &L,
    )
    .await
    .unwrap();
    let report = scheduler::report(&db, &L).await.unwrap();
    assert!(report.paused);
    assert_eq!(report.hold, Some(Hold::StorageWatermark));
    assert_eq!(report.auto_hold, Some(Hold::StorageWatermark));
    assert!(!report.operator_hold);
    assert_eq!(report.gauges.storage_used_pct, Some(95));
    assert_eq!(report.gauges.queue_delay_ms, Some(0));
    assert_eq!(report.gauges.health_failures, 0);
    assert_eq!(report.ceilings.daily_cpu_ms, DAILY_CPU_MS);
    assert_eq!(
        report.ceilings.queue_delay_resume_ms,
        L.queue_delay_resume_ms
    );
    assert_eq!(report.remaining.cpu_ms, DAILY_CPU_MS);
    assert_eq!(report.floors, FLOORS);
    assert_eq!(report.lease_seconds, LEASE_SECONDS);
    assert_eq!(report.max_attempts, MAX_ATTEMPTS);
    assert_eq!(report.owed_band, Some("coverage"), "nothing has run yet");
    assert_eq!(
        report.waiting.values().copied().sum::<i64>(),
        4,
        "{:?}",
        report.waiting
    );
    assert_eq!(report.waiting.get("exploration").copied(), Some(2));
    assert_eq!(report.waiting.get("integrity").copied(), Some(1));
    assert_eq!(report.spent_today.cpu_ms, 0);

    // A band with work waiting but no cycles run yet is still the one owed the next cycle.
    let json = serde_json::to_value(&report).unwrap();
    assert_eq!(json["hold"], "storage_watermark");
    assert_eq!(json["waiting"]["exploration"], 2);
    assert!(
        json.get("member_id").is_none(),
        "the report names no member"
    );
    assert!(json["floors"].is_array());

    // An operator hold is reported as the hold in force, over the gauge that is also tripped.
    scheduler::operator_hold(&db, true).await.unwrap();
    let report = scheduler::report(&db, &L).await.unwrap();
    assert_eq!(report.hold, Some(Hold::Operator));
    assert_eq!(report.auto_hold, Some(Hold::StorageWatermark));
    assert!(report.operator_hold && report.paused);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn impossible_thresholds_are_refused_before_they_cannot_release(db: PgPool) {
    assert!(scheduler::observe(&db, &CLEAN, &L).await.unwrap().is_none());
    assert!(
        scheduler::observe(
            &db,
            &CLEAN,
            &Thresholds {
                queue_delay_resume_ms: 99_999,
                ..L
            }
        )
        .await
        .is_err()
    );
    assert!(
        scheduler::report(
            &db,
            &Thresholds {
                storage_pause_pct: 200,
                ..L
            }
        )
        .await
        .is_err()
    );
    assert!(
        scheduler::observe(
            &db,
            &Reading {
                queue_delay_ms: -5,
                ..CLEAN
            },
            &L
        )
        .await
        .is_err()
    );
    // A refused reading changes nothing: the switchboard still says what the last good one said.
    let switch = scheduler::control(&db).await.unwrap();
    assert_eq!(switch.automatic(), None);
    assert_eq!(switch.observed_storage_used_pct, Some(10));
}
