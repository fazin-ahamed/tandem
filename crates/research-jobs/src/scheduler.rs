// SPDX-License-Identifier: AGPL-3.0-only

//! The research scheduler: which cycle runs next, how much of the day it may still take, and when research
//! steps back so that ingestion, reads and SSE keep the machine (addendum 6.6, 11, 11.1).
//!
//! Three rules hold this together.
//!
//! * Research is a guest. The coverage-integrity-exploration floors (40/40/20) decide *which* waiting cycle
//!   runs, never *whether* research runs at all: a production reading past its pause threshold stops dispatch
//!   outright, and it has to come back inside a lower resume threshold before work restarts. That gap is the
//!   hysteresis, and without it a queue sitting on the line would make research stutter on every tick.
//! * The state lives in Postgres, in the one-row `research_scheduler` table and in the cycles themselves. A
//!   worker may be killed and replaced by nothing but a new connection: the next tick continues, and a cycle
//!   whose lease lapsed is reclaimed under a higher fence rather than run twice.
//! * A budget is a ceiling on work that has not started yet. Spending is read from the cycles that ran today,
//!   so a restart cannot lose the count, and a cycle is only handed out if its whole declared budget still
//!   fits what is left of the day.

use anyhow::{Result, anyhow, ensure};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::collections::BTreeMap;
use tandem_research::registry;
use uuid::Uuid;

/// The share of dispatch each band is owed, in percent. Floors rather than targets: a band that is behind gets
/// picked ahead of one that is not, and a band that is ahead never takes work from one that is behind.
pub const FLOORS: [(&str, u32); 3] = [("coverage", 40), ("integrity", 40), ("exploration", 20)];

/// What one day of research may cost, all bands together: the addendum's initial quota of 2 CPU-hours a day,
/// and the case ceiling that follows from it (2 h ÷ 10 min cycles × 1 000 cases). `NewCycle`'s own ceilings are
/// per cycle, so a day holds at most twelve of the largest cycles the registry will accept.
pub const DAILY_CPU_MS: i64 = 7_200_000;
pub const DAILY_CASES: i64 = 12_000;

/// How long a dispatched cycle is leased before another worker may reclaim it.
pub const LEASE_SECONDS: i64 = 30;

/// `research_cycles.attempts` caps at three, the same ceiling the development queue gives a job. A cycle that
/// has used them up is left alone and reported, not run a fourth time.
pub const MAX_ATTEMPTS: i16 = 3;

/// The pause and resume lines. Each resume threshold is strictly lower than its pause threshold.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Thresholds {
    pub queue_delay_pause_ms: i64,
    pub queue_delay_resume_ms: i64,
    pub storage_pause_pct: i16,
    pub storage_resume_pct: i16,
    pub health_pause_failures: i16,
    pub health_resume_failures: i16,
}

impl Thresholds {
    /// Thirty seconds of ingestion backlog stops research and ten does not restart it; ninety percent full
    /// stops it and eighty restarts it; three failed health checks stop it and a clean report restarts it.
    pub const STANDARD: Self = Self {
        queue_delay_pause_ms: 30_000,
        queue_delay_resume_ms: 10_000,
        storage_pause_pct: 90,
        storage_resume_pct: 80,
        health_pause_failures: 3,
        health_resume_failures: 0,
    };

    /// A pause line that no resume line can undo is how research ends up stopped forever, so the ordering is
    /// checked rather than assumed.
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.queue_delay_resume_ms < self.queue_delay_pause_ms
                && self.storage_resume_pct < self.storage_pause_pct
                && self.health_resume_failures < self.health_pause_failures,
            "each resume threshold has to sit below the pause threshold it releases"
        );
        ensure!(
            self.queue_delay_pause_ms > 0
                && (0..=100).contains(&self.storage_pause_pct)
                && self.health_pause_failures > 0,
            "the pause thresholds have to be real readings"
        );
        Ok(())
    }
}

impl Default for Thresholds {
    fn default() -> Self {
        Self::STANDARD
    }
}

/// One look at the production system, as three bounded numbers. A health failure is counted, not described:
/// there is no room in here for a log line or a query.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reading {
    /// How far behind the oldest event waiting to be reconciled is, in milliseconds.
    pub queue_delay_ms: i64,
    pub storage_used_pct: i16,
    /// Consecutive failed health checks. Zero means the last one passed.
    pub health_failures: i16,
}

impl Reading {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.queue_delay_ms >= 0,
            "a queue cannot be behind by less than nothing"
        );
        ensure!(
            (0..=100).contains(&self.storage_used_pct),
            "storage use is a percentage"
        );
        ensure!(
            self.health_failures >= 0,
            "a failure count cannot be negative"
        );
        Ok(())
    }
}

/// Why research is waiting. `Operator` is the one the scheduler may never clear on its own (I30).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Hold {
    Operator,
    QueueDelay,
    StorageWatermark,
    Health,
}

impl Hold {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Operator => "operator",
            Self::QueueDelay => "queue_delay",
            Self::StorageWatermark => "storage_watermark",
            Self::Health => "health",
        }
    }

    pub fn parse(value: &str) -> Result<Self> {
        Ok(match value {
            "operator" => Self::Operator,
            "queue_delay" => Self::QueueDelay,
            "storage_watermark" => Self::StorageWatermark,
            "health" => Self::Health,
            other => return Err(anyhow!("unknown scheduler hold {other}")),
        })
    }

    /// The automatic holds, in the order they are considered. An operator hold is not a gauge reading.
    pub const AUTOMATIC: [Self; 3] = [Self::QueueDelay, Self::StorageWatermark, Self::Health];
}

/// The hold in force after one reading, given the hold before it. A condition still holds work back if it is
/// past its pause line, or if it is the hold already in force and has not come back inside its resume line.
pub fn next_hold(current: Option<Hold>, reading: &Reading, limits: &Thresholds) -> Option<Hold> {
    let holding = |hold: Hold| {
        tripped(hold, reading, limits)
            || (current == Some(hold) && !recovered(hold, reading, limits))
    };
    Hold::AUTOMATIC.into_iter().find(|hold| holding(*hold))
}

fn tripped(hold: Hold, reading: &Reading, limits: &Thresholds) -> bool {
    match hold {
        Hold::QueueDelay => reading.queue_delay_ms >= limits.queue_delay_pause_ms,
        Hold::StorageWatermark => reading.storage_used_pct >= limits.storage_pause_pct,
        Hold::Health => reading.health_failures >= limits.health_pause_failures,
        Hold::Operator => false,
    }
}

fn recovered(hold: Hold, reading: &Reading, limits: &Thresholds) -> bool {
    match hold {
        Hold::QueueDelay => reading.queue_delay_ms <= limits.queue_delay_resume_ms,
        Hold::StorageWatermark => reading.storage_used_pct <= limits.storage_resume_pct,
        Hold::Health => reading.health_failures <= limits.health_resume_failures,
        Hold::Operator => false,
    }
}

/// The band that is owed the next cycle, given how many each band has been handed. Kept in integer arithmetic
/// so the choice is exact; ties go to the order in `FLOORS`, which makes a whole run reproducible.
pub fn owed_band(given: &BTreeMap<&'static str, u64>) -> Option<&'static str> {
    owed_among(given, &FLOORS.map(|(band, _)| band))
}

/// The same choice among the bands that actually have work waiting. A band owed a cycle with nothing queued in
/// it does not get to hold the queue open.
fn owed_among(
    given: &BTreeMap<&'static str, u64>,
    candidates: &[&'static str],
) -> Option<&'static str> {
    let total: u64 = FLOORS
        .iter()
        .map(|(band, _)| given.get(band).copied().unwrap_or(0))
        .sum();
    let mut best: Option<(&'static str, i64)> = None;
    for band in candidates {
        if !FLOORS.iter().any(|(name, _)| name == band) {
            continue;
        }
        let shortfall = shortfall(given, band, total);
        if best.is_none_or(|(_, owed)| shortfall > owed) {
            best = Some((band, shortfall));
        }
    }
    best.map(|(band, _)| band)
}

fn shortfall(given: &BTreeMap<&'static str, u64>, band: &'static str, total: u64) -> i64 {
    let floor = FLOORS
        .iter()
        .find(|(name, _)| *name == band)
        .map(|(_, floor)| *floor as i64)
        .unwrap_or(0);
    let count = given.get(band).copied().unwrap_or(0) as i64;
    floor * total as i64 - count * 100
}

/// What a tick decided.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dispatch {
    /// A cycle a worker may run now, under the fence it just took.
    Runs(Pickup),
    /// Research is stepping back, and the reason it says it is.
    Held(Hold),
    /// Work is waiting, but no waiting cycle fits what is left of the day.
    OverBudget,
    /// Nothing is waiting.
    Idle,
}

/// A cycle handed to a worker. The fence is the token: everything the worker reports back must carry it, and a
/// worker still holding an older fence is a stale worker (I32, M66).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Pickup {
    pub id: Uuid,
    pub band: String,
    pub objective: String,
    pub fence: i64,
    pub budget_cpu_ms: i64,
    pub budget_cases: i32,
    /// True when this cycle was already running under a lease that lapsed.
    pub reclaimed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, sqlx::FromRow)]
pub struct Control {
    pub operator_hold: bool,
    pub auto_hold: bool,
    pub auto_hold_reason: Option<String>,
    pub observed_queue_delay_ms: Option<i64>,
    pub observed_storage_used_pct: Option<i16>,
    pub consecutive_health_failures: i16,
    pub paused: bool,
    pub updated_at: DateTime<Utc>,
}

impl Control {
    /// The hold in force, with an operator's stop ahead of any gauge.
    pub fn hold(&self) -> Option<Hold> {
        if self.operator_hold {
            return Some(Hold::Operator);
        }
        self.automatic()
    }

    pub fn automatic(&self) -> Option<Hold> {
        self.auto_hold
            .then(|| {
                self.auto_hold_reason
                    .as_deref()
                    .and_then(|reason| Hold::parse(reason).ok())
            })
            .flatten()
    }
}

/// The switchboard row.
pub async fn control(db: &PgPool) -> Result<Control> {
    Ok(
        sqlx::query_as("SELECT * FROM research_scheduler WHERE id = 1")
            .fetch_one(db)
            .await?,
    )
}

/// Stop or start research on an operator's word. This is the research switch only: nothing here pauses
/// ingestion, a read or a stream (I30, I41).
pub async fn operator_hold(db: &PgPool, on: bool) -> Result<Control> {
    let changed = sqlx::query(
        "UPDATE research_scheduler SET operator_hold = $1, updated_at = clock_timestamp() WHERE id = 1",
    )
    .bind(on)
    .execute(db)
    .await?;
    ensure!(
        changed.rows_affected() == 1,
        "the scheduler row is not there"
    );
    control(db).await
}

/// Take a reading and write what it means. Returns the automatic hold in force afterwards, which is not the
/// same as whether research is paused: an operator hold survives every reading that follows it.
pub async fn observe(db: &PgPool, reading: &Reading, limits: &Thresholds) -> Result<Option<Hold>> {
    reading.validate()?;
    limits.validate()?;
    let now = next_hold(control(db).await?.automatic(), reading, limits);
    let changed = sqlx::query(
        "UPDATE research_scheduler SET auto_hold = $1, auto_hold_reason = $2,
                 observed_queue_delay_ms = $3, observed_storage_used_pct = $4,
                 consecutive_health_failures = $5, updated_at = clock_timestamp()
         WHERE id = 1",
    )
    .bind(now.is_some())
    .bind(now.map(Hold::as_str))
    .bind(reading.queue_delay_ms)
    .bind(reading.storage_used_pct)
    .bind(reading.health_failures)
    .execute(db)
    .await?;
    ensure!(
        changed.rows_affected() == 1,
        "the scheduler row is not there"
    );
    Ok(now)
}

/// How many cycles each band has been handed today. A cycle reclaimed under a new fence has been attempted
/// twice but is still one cycle, so the count is over rows, not over dispatches.
async fn given_today(db: &PgPool) -> Result<BTreeMap<&'static str, u64>> {
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT band, count(*)::bigint FROM research_cycles
         WHERE attempts > 0 AND created_at >= date_trunc('day', clock_timestamp())
         GROUP BY band",
    )
    .fetch_all(db)
    .await?;
    let mut out: BTreeMap<&'static str, u64> = BTreeMap::new();
    for band in FLOORS {
        out.insert(band.0, 0);
    }
    for (band, count) in rows {
        if let Some((known, _)) = FLOORS.iter().find(|(name, _)| *name == band.as_str()) {
            out.insert(known, count as u64);
        }
    }
    Ok(out)
}

/// What a tick decided, and the day's remaining ceilings, for a worker that wants to know before it asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Remaining {
    pub cpu_ms: i64,
    pub cases: i64,
}

/// What is left of the day, once the cycles that have already run today are taken off the ceiling. Never
/// negative: an operator who lowers a ceiling elsewhere still sees zero here, not a number that lies.
pub async fn remaining(db: &PgPool) -> Result<Remaining> {
    Ok(Remaining {
        cpu_ms: (DAILY_CPU_MS - registry::spent_cpu_today_ms(db).await?).max(0),
        cases: (DAILY_CASES - registry::spent_cases_today(db).await?).max(0),
    })
}

/// One tick of the scheduler: decide, then lease, in that order. A tick that finds research held back or the day
/// spent writes nothing, so a pause costs no work and a racing worker cannot overshoot the budget.
pub async fn dispatch(db: &PgPool, at: DateTime<Utc>) -> Result<Dispatch> {
    let switch = control(db).await?;
    if let Some(hold) = switch.hold() {
        return Ok(Dispatch::Held(hold));
    }
    let left = remaining(db).await?;
    let waiting = waiting(db, at, left).await?;
    if waiting.is_empty() {
        // Cycles may well be due and simply not affordable: that is a budget answer, not an idle one.
        let due: i64 = sqlx::query_scalar(
            "SELECT count(*)::bigint FROM research_cycles
              WHERE cancelled = false AND (
                    (state = 'queued' AND due_at <= $1)
                 OR (state = 'running' AND lease_until <= $1 AND attempts < $2)
                  )",
        )
        .bind(at)
        .bind(MAX_ATTEMPTS)
        .fetch_one(db)
        .await?;
        return Ok(if due > 0 {
            Dispatch::OverBudget
        } else {
            Dispatch::Idle
        });
    }
    let mut present: Vec<&'static str> = waiting;
    present.sort_unstable();
    present.dedup();
    let given = given_today(db).await?;
    let owed = owed_among(&given, &present).ok_or_else(|| anyhow!("no band is waiting"))?;
    lease(db, owed, at, left).await
}

/// The bands with work a tick could take right now: due, not cancelled, not given up on, and affordable inside
/// what is left of the day.
async fn waiting(db: &PgPool, at: DateTime<Utc>, left: Remaining) -> Result<Vec<&'static str>> {
    let rows: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT band FROM research_cycles
          WHERE cancelled = false AND budget_cpu_ms <= $2 AND budget_cases::bigint <= $3
            AND (
                 (state = 'queued' AND due_at <= $1)
              OR (state = 'running' AND lease_until <= $1 AND attempts < $4)
            )",
    )
    .bind(at)
    .bind(left.cpu_ms)
    .bind(left.cases)
    .bind(MAX_ATTEMPTS)
    .fetch_all(db)
    .await?;
    Ok(rows
        .iter()
        .filter_map(|band| {
            FLOORS
                .iter()
                .map(|(name, _)| *name)
                .find(|name| *name == band.as_str())
        })
        .collect())
}

/// Take the oldest due cycle in the band and put a fence under it. `SKIP LOCKED` is what lets two workers tick
/// at the same moment and still be handed two different cycles.
async fn lease(
    db: &PgPool,
    band: &'static str,
    at: DateTime<Utc>,
    left: Remaining,
) -> Result<Dispatch> {
    let picked: Option<(Uuid, String, String, i64, i64, i32, i16)> = sqlx::query_as(
        "WITH pick AS (
             SELECT id FROM research_cycles
              WHERE band = $1 AND cancelled = false AND budget_cpu_ms <= $4 AND budget_cases::bigint <= $5
                AND (
                     (state = 'queued' AND due_at <= $2)
                  OR (state = 'running' AND lease_until <= $2 AND attempts < $6)
                )
              ORDER BY due_at, created_at, id
              FOR UPDATE SKIP LOCKED
              LIMIT 1
         )
         UPDATE research_cycles c
            SET state = 'running', fence = c.fence + 1, attempts = c.attempts + 1,
                lease_until = $2 + make_interval(secs => $3), updated_at = $2
           FROM pick
          WHERE c.id = pick.id
          RETURNING c.id, c.band, c.objective, c.fence, c.budget_cpu_ms, c.budget_cases, c.attempts",
    )
    .bind(band)
    .bind(at)
    .bind(LEASE_SECONDS)
    .bind(left.cpu_ms)
    .bind(left.cases)
    .bind(MAX_ATTEMPTS)
    .fetch_optional(db)
    .await?;
    Ok(match picked {
        Some((id, band, objective, fence, budget_cpu_ms, budget_cases, attempts)) => {
            Dispatch::Runs(Pickup {
                id,
                band,
                objective,
                fence,
                budget_cpu_ms,
                budget_cases,
                reclaimed: attempts > 1,
            })
        }
        // Another worker took it between the count and the lease. The next tick will see it running.
        None => Dispatch::Idle,
    })
}

/// What an operator needs to see about the scheduler: the holds, the gauges behind them, the day's budget, and
/// the queue each band is waiting in. Aggregates and bounded numbers only, and no member is named by any of it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Report {
    pub paused: bool,
    pub hold: Option<Hold>,
    pub operator_hold: bool,
    pub auto_hold: Option<Hold>,
    pub gauges: Gauges,
    pub ceilings: Ceilings,
    pub spent_today: Spend,
    pub remaining: Remaining,
    pub waiting: BTreeMap<String, i64>,
    pub running: i64,
    /// Running, but its lease lapsed after three attempts: the scheduler will not take it again, and an
    /// operator has to decide what it becomes.
    pub abandoned: i64,
    pub owed_band: Option<&'static str>,
    pub floors: [(&'static str, u32); 3],
    pub lease_seconds: i64,
    pub max_attempts: i16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Gauges {
    pub queue_delay_ms: Option<i64>,
    pub storage_used_pct: Option<i16>,
    pub health_failures: i16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Ceilings {
    pub daily_cpu_ms: i64,
    pub daily_cases: i64,
    pub queue_delay_pause_ms: i64,
    pub queue_delay_resume_ms: i64,
    pub storage_pause_pct: i16,
    pub storage_resume_pct: i16,
    pub health_pause_failures: i16,
    pub health_resume_failures: i16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Spend {
    pub cpu_ms: i64,
    pub cases: i64,
}

pub async fn report(db: &PgPool, limits: &Thresholds) -> Result<Report> {
    limits.validate()?;
    let switch = control(db).await?;
    let spent = Spend {
        cpu_ms: registry::spent_cpu_today_ms(db).await?,
        cases: registry::spent_cases_today(db).await?,
    };
    let given = given_today(db).await?;
    let waiting: Vec<(String, i64)> = sqlx::query_as(
        "SELECT band, count(*)::bigint FROM research_cycles
         WHERE state = 'queued' AND cancelled = false GROUP BY band",
    )
    .fetch_all(db)
    .await?;
    let running: i64 = sqlx::query_scalar(
        "SELECT count(*)::bigint FROM research_cycles WHERE state = 'running' AND cancelled = false",
    )
    .fetch_one(db)
    .await?;
    let abandoned: i64 = sqlx::query_scalar(
        "SELECT count(*)::bigint FROM research_cycles
          WHERE state = 'running' AND cancelled = false AND lease_until <= clock_timestamp()
            AND attempts >= $1",
    )
    .bind(MAX_ATTEMPTS)
    .fetch_one(db)
    .await?;
    let mut map: BTreeMap<String, i64> = BTreeMap::new();
    for band in FLOORS {
        map.insert(band.0.to_string(), 0);
    }
    for (band, count) in &waiting {
        if let Some((name, _)) = FLOORS.iter().find(|(name, _)| *name == band.as_str()) {
            map.insert(name.to_string(), *count);
        }
    }
    Ok(Report {
        paused: switch.paused,
        hold: switch.hold(),
        operator_hold: switch.operator_hold,
        auto_hold: switch.automatic(),
        gauges: Gauges {
            queue_delay_ms: switch.observed_queue_delay_ms,
            storage_used_pct: switch.observed_storage_used_pct,
            health_failures: switch.consecutive_health_failures,
        },
        ceilings: Ceilings {
            daily_cpu_ms: DAILY_CPU_MS,
            daily_cases: DAILY_CASES,
            queue_delay_pause_ms: limits.queue_delay_pause_ms,
            queue_delay_resume_ms: limits.queue_delay_resume_ms,
            storage_pause_pct: limits.storage_pause_pct,
            storage_resume_pct: limits.storage_resume_pct,
            health_pause_failures: limits.health_pause_failures,
            health_resume_failures: limits.health_resume_failures,
        },
        spent_today: spent,
        remaining: Remaining {
            cpu_ms: (DAILY_CPU_MS - spent.cpu_ms).max(0),
            cases: (DAILY_CASES - spent.cases).max(0),
        },
        waiting: map,
        running,
        abandoned,
        owed_band: owed_band(&given),
        floors: FLOORS,
        lease_seconds: LEASE_SECONDS,
        max_attempts: MAX_ATTEMPTS,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const L: Thresholds = Thresholds::STANDARD;

    fn reading(delay: i64, used: i16, failures: i16) -> Reading {
        Reading {
            queue_delay_ms: delay,
            storage_used_pct: used,
            health_failures: failures,
        }
    }

    fn counts(coverage: u64, integrity: u64, exploration: u64) -> BTreeMap<&'static str, u64> {
        [
            ("coverage", coverage),
            ("integrity", integrity),
            ("exploration", exploration),
        ]
        .into_iter()
        .collect()
    }

    #[test]
    fn a_pause_needs_the_line_crossed_and_a_resume_needs_the_other_one() {
        assert_eq!(next_hold(None, &reading(1_000, 10, 0), &L), None);
        assert_eq!(
            next_hold(None, &reading(30_000, 10, 0), &L),
            Some(Hold::QueueDelay)
        );
        assert_eq!(
            next_hold(None, &reading(0, 90, 0), &L),
            Some(Hold::StorageWatermark)
        );
        assert_eq!(next_hold(None, &reading(0, 10, 3), &L), Some(Hold::Health));
        // Between the two lines an existing hold keeps holding: that gap is the whole point.
        assert_eq!(
            next_hold(Some(Hold::QueueDelay), &reading(20_000, 10, 0), &L),
            Some(Hold::QueueDelay)
        );
        // The same reading with no hold in force is no hold.
        assert_eq!(next_hold(None, &reading(20_000, 10, 0), &L), None);
        // Below the resume line it lets go.
        assert_eq!(
            next_hold(Some(Hold::QueueDelay), &reading(9_000, 10, 0), &L),
            None
        );
        assert_eq!(next_hold(Some(Hold::Health), &reading(0, 10, 0), &L), None);
        // A worse condition taking over changes the reason, not the answer.
        assert_eq!(
            next_hold(Some(Hold::Health), &reading(31_000, 95, 4), &L),
            Some(Hold::QueueDelay)
        );
        assert_eq!(
            next_hold(Some(Hold::Health), &reading(0, 95, 4), &L),
            Some(Hold::StorageWatermark)
        );
        // Health is the only hold one good check cannot clear.
        assert_eq!(
            next_hold(Some(Hold::Health), &reading(0, 10, 2), &L),
            Some(Hold::Health)
        );
    }

    #[test]
    fn thresholds_that_cannot_release_what_they_stop_are_refused() {
        assert!(L.validate().is_ok());
        assert!(
            Thresholds {
                queue_delay_resume_ms: 30_000,
                ..Thresholds::STANDARD
            }
            .validate()
            .is_err()
        );
        assert!(
            Thresholds {
                storage_resume_pct: 95,
                ..Thresholds::STANDARD
            }
            .validate()
            .is_err()
        );
        assert!(
            Thresholds {
                queue_delay_pause_ms: 0,
                ..Thresholds::STANDARD
            }
            .validate()
            .is_err()
        );
        assert!(
            Thresholds {
                health_pause_failures: 0,
                health_resume_failures: -1,
                ..Thresholds::STANDARD
            }
            .validate()
            .is_err()
        );
    }

    #[test]
    fn the_floors_hold_over_ten_cycles() {
        let mut given = counts(0, 0, 0);
        let mut seen = counts(0, 0, 0);
        for _ in 0..10 {
            let band = owed_band(&given).unwrap();
            *given.get_mut(band).unwrap() += 1;
            *seen.get_mut(band).unwrap() += 1;
        }
        assert_eq!(seen, counts(4, 4, 2));
        // A band ahead of its floor cannot take the next cycle from one behind.
        assert_eq!(owed_band(&counts(4, 4, 0)), Some("exploration"));
        assert_eq!(owed_band(&counts(0, 0, 0)), Some("coverage"));
        // The most overdue band is the one furthest below its floor in cycles, so the 40s lead the 20 when a
        // single band has run away with the queue: exploration is served once integrity is level again.
        assert_eq!(owed_band(&counts(9, 1, 0)), Some("integrity"));
        assert_eq!(owed_band(&counts(0, 9, 0)), Some("coverage"));
        assert_eq!(owed_band(&counts(0, 0, 9)), Some("coverage"));
    }

    #[test]
    fn the_sequence_is_reproducible_and_only_depends_on_the_counts() {
        let run = |steps: usize| {
            let mut given = counts(0, 0, 0);
            let mut out = Vec::new();
            for _ in 0..steps {
                let band = owed_band(&given).unwrap();
                *given.get_mut(band).unwrap() += 1;
                out.push(band);
            }
            out
        };
        assert_eq!(run(15), run(15));
        assert_eq!(
            run(10),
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
            ]
        );
    }

    #[test]
    fn a_band_with_nothing_waiting_cannot_hold_the_queue_open() {
        // Exploration has never run, but there is no exploration work: the other two take turns.
        let given = counts(1, 1, 0);
        assert_eq!(owed_band(&given), Some("exploration"));
        assert_eq!(
            owed_among(&given, &["coverage", "integrity"]),
            Some("coverage")
        );
        assert_eq!(owed_among(&given, &[]), None);
        // A band the scheduler has never heard of is not a candidate.
        assert_eq!(owed_among(&given, &["marketing"]), None);
    }

    #[test]
    fn hold_names_round_trip_and_an_operator_is_not_a_gauge() {
        for hold in [
            Hold::Operator,
            Hold::QueueDelay,
            Hold::StorageWatermark,
            Hold::Health,
        ] {
            assert_eq!(Hold::parse(hold.as_str()).unwrap(), hold);
        }
        assert!(Hold::parse("because_i_said_so").is_err());
        // The database vocabulary and the Rust one are the same list.
        assert_eq!(
            Hold::AUTOMATIC.map(Hold::as_str),
            ["queue_delay", "storage_watermark", "health"]
        );
        // A gauge never names the operator hold, however bad the reading is.
        assert_eq!(
            next_hold(Some(Hold::Operator), &reading(999_999, 100, 99), &L),
            Some(Hold::QueueDelay)
        );
    }

    #[test]
    fn the_day_is_stated_in_the_same_units_as_a_cycle() {
        // Two CPU-hours, and a day of nothing but the largest cycle the registry will accept.
        assert_eq!(DAILY_CPU_MS, 2 * 3_600_000);
        assert_eq!(DAILY_CPU_MS % registry::NewCycle::MAX_BUDGET_CPU_MS, 0);
        assert_eq!(
            DAILY_CASES,
            (DAILY_CPU_MS / registry::NewCycle::MAX_BUDGET_CPU_MS) as i64
                * registry::NewCycle::MAX_BUDGET_CASES as i64
        );
        assert_eq!(FLOORS.map(|(_, floor)| floor).iter().sum::<u32>(), 100);
    }

    #[test]
    fn a_reading_that_is_not_a_number_is_refused() {
        assert!(reading(0, 0, 0).validate().is_ok());
        assert!(reading(-1, 0, 0).validate().is_err());
        assert!(reading(0, 101, 0).validate().is_err());
        assert!(reading(0, 0, -1).validate().is_err());
    }
}
