// SPDX-License-Identifier: AGPL-3.0-only

//! The sandboxed research worker: it proves the ceiling before it trusts it, runs one cycle inside it, and
//! refuses to write anything down for a run whose isolation it cannot show (addendum 10.1, 11).
//!
//! Three rules make this more than "spawn the binary with a timeout".
//!
//! * The proof is measured, not configured. Before a cycle runs, the worker sandboxes a child with the same
//!   command line the cycle will get, hands it a nonce and a port the parent is listening on, and reads back
//!   what the kernel told that child: its cpu ceiling, address space, file size, descriptor count, and the
//!   cpus it was allowed to run on. A ceiling that was asked for but not applied fails the proof, and a
//!   failed proof means no run — recorded as a refusal rather than skipped.
//! * The runner is a snapshot. The bytes are copied once, at startup, and digested; every cycle mounts that
//!   copy read-only, so a deploy mid-day cannot change what a running worker executes, and the digest in a
//!   cycle's evidence names the code that actually ran.
//! * The write is one compare-and-swap. Spend, evidence and lease release land in the same statement, guarded
//!   by the fence the scheduler handed out. A worker that was paused, reclaimed or cancelled mid-run commits
//!   nothing, and its artifact is discarded rather than re-filed under someone else's number.

use crate::runner::{self, Limits, MAX_ARTIFACT_BYTES};
use crate::scheduler::{self, Dispatch, Hold, Pickup};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tandem_research::registry::{
    self, Cancellation, CycleClose, CycleFailure, CycleOutcome, ResearchCycle,
};
use tandem_research::{Artifact, Limits as Experiment, PROBE_CANARY};
use uuid::Uuid;

/// How long a proof is treated as still describing the machine. Re-proving is cheap, so the window is short:
/// a host that loses unprivileged user namespaces should not keep measuring research under an old proof.
pub const PROOF_TTL: Duration = Duration::from_secs(600);

/// The wall clock a cycle is given beyond its cpu ceiling. With one pinned core, cpu time cannot exceed wall
/// time, so this is slack for process startup rather than room to run past the ceiling.
pub const WALL_SLACK_MS: u64 = 15_000;

/// How often a running cycle charges its accrued cost, checks for cancellation and extends its lease.
pub const HEARTBEAT: Duration = Duration::from_secs(5);

/// The lease length a heartbeat asks for, matching what the scheduler gives on dispatch.
pub const LEASE_SECONDS: i64 = 30;

/// How long the worker waits for a probe to report. A probe does no work, so this only catches a sandbox
/// that never started.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(20);

/// The programs a proof depends on. A missing one is a machine that cannot enforce a ceiling, which is a
/// refusal rather than an unbounded run.
pub const TOOLS: &[&str] = &["/usr/bin/taskset", "/usr/bin/prlimit", "/usr/bin/bwrap"];

/// The runner this worker executes, kept as a private snapshot.
#[derive(Debug)]
pub struct Worker {
    directory: tempfile::TempDir,
    runner: PathBuf,
    digest: String,
}

impl Worker {
    /// Copy the runner the operator pointed at and digest the copy, so what runs is what was measured.
    pub fn snapshot(binary: &Path) -> Result<Self> {
        ensure!(
            binary.is_absolute(),
            "the runner has to be given by absolute path, so the digest names a file a reviewer could find"
        );
        let directory = tempfile::tempdir().context("could not create the worker directory")?;
        let runner = directory.path().join("tandem-research");
        std::fs::copy(binary, &runner).context("could not snapshot the research runner")?;
        let digest = runner::binary_digest(&runner)?;
        Ok(Self {
            directory,
            runner,
            digest,
        })
    }

    /// Where a cycle's scratch output goes: inside the worker's own directory, so it leaves with the worker.
    fn work_directory(&self) -> Result<tempfile::TempDir> {
        Ok(tempfile::tempdir_in(self.directory.path())?)
    }

    pub fn runner_path(&self) -> &Path {
        &self.runner
    }

    pub fn digest(&self) -> &str {
        &self.digest
    }
}

/// What a sandboxed child reported about itself. Every number here came out of the child's own `/proc`, so
/// the proof is evidence rather than an assertion the worker made about itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proof {
    /// The digest of the snapshot that ran, tying the measurement to the code.
    pub runner_digest: String,
    pub proven_at_ms: i64,
    /// The ceilings the line asked for, kept beside the ones the child read back.
    pub asked: Limits,
    pub cpu_seconds: u64,
    pub address_space_bytes: u64,
    pub file_size_bytes: u64,
    pub open_files: u64,
    pub allowed_cpus: u64,
    pub network_blocked: bool,
    pub environment_hidden: bool,
    pub host_paths_hidden: bool,
}

impl Proof {
    /// Whether this is the isolation a run may rely on. A ceiling reported *tighter* than asked is accepted
    /// — the child was bounded more than we required — and one reported wider is a refusal.
    pub fn shows(&self, limits: &Limits) -> Result<()> {
        ensure!(
            self.network_blocked,
            "the sandbox reached a port on this host"
        );
        ensure!(
            self.environment_hidden,
            "the sandbox passed our environment to the child"
        );
        ensure!(
            self.host_paths_hidden,
            "the child could still see host files"
        );
        ensure!(
            self.allowed_cpus >= 1,
            "a child with no cpu at all cannot be measured"
        );
        ensure!(
            !limits.core.is_some() || self.allowed_cpus == 1,
            "a pinned cycle has to be given one cpu, and the child counted {}",
            self.allowed_cpus
        );
        ensure!(
            self.cpu_seconds >= 1 && self.cpu_seconds <= limits.cpu_seconds,
            "the child was given {} cpu seconds against a request for {}",
            self.cpu_seconds,
            limits.cpu_seconds
        );
        ensure!(
            self.address_space_bytes >= 128 * 1024 * 1024
                && self.address_space_bytes <= limits.address_space_bytes,
            "the child was given {} bytes of address space against a request for {}",
            self.address_space_bytes,
            limits.address_space_bytes
        );
        ensure!(
            self.file_size_bytes <= limits.file_size_bytes,
            "the child may write {} bytes against a request for {}",
            self.file_size_bytes,
            limits.file_size_bytes
        );
        ensure!(
            self.open_files <= limits.open_files,
            "the child was given {} open files against a request for {}",
            self.open_files,
            limits.open_files
        );
        Ok(())
    }

    /// Whether the proof still describes the machine it was taken on.
    pub fn is_current(&self, at: DateTime<Utc>) -> bool {
        let age_ms = at.timestamp_millis() - self.proven_at_ms;
        (0..=PROOF_TTL.as_millis() as i64).contains(&age_ms)
    }

    /// The ceiling this proof was measured under, in milliseconds: the most the run may be billed for.
    pub fn cpu_ceiling_ms(&self) -> i64 {
        i64::try_from(self.cpu_seconds.saturating_mul(1_000)).unwrap_or(i64::MAX)
    }
}

/// Show that this machine can enforce `limits`, or say why it cannot. Nothing in the worker runs a cycle
/// before this returns Ok.
pub async fn prove(worker: &Worker, limits: &Limits) -> Result<Proof> {
    limits.validate()?;
    ensure!(
        cfg!(target_os = "linux"),
        "isolation cannot be shown on a machine that is not Linux"
    );
    for tool in TOOLS {
        ensure!(
            tool == &"/usr/bin/taskset" && limits.core.is_none() || Path::new(tool).exists(),
            "{tool} is missing, so the research ceilings could not be enforced"
        );
    }
    // A listener the parent holds open: a child that can reach it is not network-isolated, and no output the
    // child prints can make that port not have existed.
    let listener =
        std::net::TcpListener::bind("127.0.0.1:0").context("could not open a probe port")?;
    let port = listener
        .local_addr()
        .context("could not read the probe port")?
        .port();
    let nonce = probe_nonce();
    let work = worker.work_directory()?;
    let mut command = runner::sandbox(worker.runner_path(), work.path(), limits)?;
    // The canary is set deliberately. `--clearenv` is what is supposed to stop it crossing; if the child sees
    // it, the sandbox passes secrets through, and the database URL would follow the same path.
    command
        .env(PROBE_CANARY, "must-not-cross")
        .args([
            "probe",
            "--nonce",
            &nonce,
            "--port",
            &port.to_string(),
            "--output",
            "/out/proof.json",
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let output = match tokio::time::timeout(PROBE_TIMEOUT, command.output()).await {
        Ok(result) => result.context("could not start the sandboxed probe")?,
        Err(_) => anyhow::bail!(
            "the sandboxed probe did not finish in {} seconds",
            PROBE_TIMEOUT.as_secs()
        ),
    };
    drop(listener);
    ensure!(
        output.status.success(),
        "the sandboxed probe exited with {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    );
    let report = read_report(&work.path().join("proof.json"), &nonce)?;
    let ceiling = |field: &str| -> Result<u64> {
        report[field].as_u64().with_context(|| {
            format!("the child reported no numeric {field}, which means nothing was limiting it")
        })
    };
    let flag = |field: &str| -> Result<bool> {
        report[field]
            .as_bool()
            .with_context(|| format!("the child said nothing about {field}"))
    };
    let proof = Proof {
        runner_digest: worker.digest().to_owned(),
        proven_at_ms: Utc::now().timestamp_millis(),
        asked: *limits,
        cpu_seconds: ceiling("cpu_seconds")?,
        address_space_bytes: ceiling("address_space_bytes")?,
        file_size_bytes: ceiling("file_size_bytes")?,
        open_files: ceiling("open_files")?,
        allowed_cpus: ceiling("allowed_cpus")?,
        network_blocked: flag("network_blocked")?,
        environment_hidden: flag("environment_hidden")?,
        host_paths_hidden: flag("host_paths_hidden")?,
    };
    proof.shows(limits)?;
    Ok(proof)
}

/// Sixty-four hex characters from two v4 uuids. The child cannot know it before the exec, and a report
/// without it is not the report this worker asked for.
fn probe_nonce() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

/// The report the probe was asked to write into its mount. The nonce is what makes this unfakeable: a file
/// inside the directory the worker mounted, naming a nonce issued after the mount existed, can only have been
/// written by the process that was sandboxed.
fn read_report(path: &Path, nonce: &str) -> Result<Value> {
    let meta = std::fs::symlink_metadata(path)
        .context("the probe left no report in the directory the worker mounted")?;
    ensure!(
        meta.is_file(),
        "the probe report is not a regular file, so the worker will not read it"
    );
    ensure!(
        meta.len() <= 64 * 1024,
        "a probe report is a handful of numbers, not {} bytes",
        meta.len()
    );
    let report: Value =
        serde_json::from_slice(&std::fs::read(path)?).context("the probe report is not json")?;
    ensure!(
        report["probe_version"] == json!(1),
        "unknown probe report version {:?}",
        report["probe_version"]
    );
    ensure!(
        report["nonce"] == json!(nonce),
        "the probe report carries a nonce the worker never issued"
    );
    Ok(report)
}

/// What one cycle cost and left behind, including the runs that were refused and the closes that were not
/// accepted. This is what the operator sees; the registry row is what the next reader sees.
#[derive(Clone, Debug, Serialize)]
pub struct CycleReport {
    pub id: Uuid,
    pub band: String,
    pub objective: String,
    pub fence: i64,
    /// `completed`, `failed`, `cancelled` — or `uncommitted` when the row moved out from under the run.
    pub state: String,
    pub failure: Option<CycleFailure>,
    pub charged_cpu_ms: i64,
    pub charged_cases: i32,
    pub artifact_digest: Option<String>,
    pub proof: Option<Proof>,
    /// Why a refusal refused, in the worker's words rather than the registry's closed vocabulary.
    pub refusal: Option<String>,
    /// Whether the registry accepted the close. False means this run has no effect on anything.
    pub committed: bool,
}

impl CycleReport {
    fn new(pickup: &Pickup) -> Self {
        Self {
            id: pickup.id,
            band: pickup.band.clone(),
            objective: pickup.objective.clone(),
            fence: pickup.fence,
            state: "failed".into(),
            failure: None,
            charged_cpu_ms: 0,
            charged_cases: 0,
            artifact_digest: None,
            proof: None,
            refusal: None,
            committed: false,
        }
    }
}

/// How a cycle's case budget becomes the experiment the runner is asked to do. A pair is a case and its
/// control, so a cycle allowed 1 000 cases may run 500 pairs. The check that the plan fits the budget is
/// stated here rather than trusted, so an over-budget cycle is refused before a child is started.
pub fn experiment_for(cycle: &ResearchCycle, cases_left: i32) -> Result<Experiment> {
    let affordable = cycle.cases_left().min(cases_left);
    ensure!(
        affordable >= 2,
        "there is room for {} cases, which is not a case and its control",
        affordable
    );
    let pairs = (affordable as i64 / 2).clamp(1, 500);
    let experiment = Experiment {
        pairs: pairs as u32,
        oracle_calls: (pairs * 16).clamp(1, 20_000) as u32,
        reduction_calls: 128,
    };
    experiment.validate()?;
    ensure!(
        i64::from(experiment.pairs) * 2 <= i64::from(affordable),
        "the planned run would spend {} cases against a budget of {affordable}",
        experiment.pairs * 2
    );
    Ok(experiment)
}

/// The checks an artifact has to pass before it is evidence for this cycle: its own integrity, and that it
/// answers the question the row froze rather than a similar one. A mismatch is an alarm, not a retry: the
/// frozen inputs and the measurement disagree, and that is an operator question.
pub fn check_artifact(
    cycle: &ResearchCycle,
    experiment: &Experiment,
    artifact: &Artifact,
) -> Result<()> {
    artifact.verify_integrity()?;
    ensure!(
        artifact.report.synthetic_only,
        "a research cycle may only measure synthetic cases"
    );
    ensure!(
        artifact.report.seed == cycle.seed as u64,
        "the artifact answers seed {} for a cycle frozen at {}",
        artifact.report.seed,
        cycle.seed
    );
    ensure!(
        artifact.report.limits == *experiment,
        "the artifact was run with limits the cycle did not ask for"
    );
    ensure!(
        artifact.report.engine_version == cycle.engine_version,
        "the artifact measures engine {} for a cycle frozen at {}",
        artifact.report.engine_version,
        cycle.engine_version
    );
    ensure!(
        artifact.report.policy_digest == cycle.policy_digest,
        "the artifact was measured under a different policy than the cycle froze"
    );
    ensure!(
        i64::from(artifact.report.schema_version) == i64::from(cycle.schema_version),
        "the artifact is schema {} for a cycle frozen at {}",
        artifact.report.schema_version,
        cycle.schema_version
    );
    let cases = artifact.report.cases.len() as i32;
    ensure!(
        cases <= cycle.budget_cases && i64::from(cases) <= i64::from(experiment.pairs) * 2,
        "the artifact holds {cases} cases for a cycle allowed {}",
        cycle.budget_cases
    );
    ensure!(
        artifact.report.oracle_calls <= experiment.oracle_calls,
        "the artifact used {} oracle calls against a ceiling of {}",
        artifact.report.oracle_calls,
        experiment.oracle_calls
    );
    Ok(())
}

/// How the run ended. Each variant has its own commit, because the reason a cycle stopped is the thing a
/// later reader needs in order to use or discard what it produced.
enum Stopped {
    Finished(std::process::ExitStatus),
    WallClock,
    Exhausted,
    Cancelled,
    Lost,
}

fn elapsed_ms(started: Instant) -> i64 {
    i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX)
}

/// Record a cycle the worker decided not to run. A refusal is a row, not a log line: a machine that lost its
/// namespaces should show up as a count of cycles that never happened.
async fn refuse(
    db: &PgPool,
    pickup: &Pickup,
    failure: CycleFailure,
    reason: String,
    proof: Option<Proof>,
) -> Result<CycleReport> {
    let committed = registry::commit_cycle(
        db,
        pickup.id,
        pickup.fence,
        CycleClose::Failed,
        &CycleOutcome::failed(0, 0, failure),
    )
    .await?;
    Ok(CycleReport {
        failure: Some(failure),
        refusal: Some(reason),
        committed,
        proof,
        ..CycleReport::new(pickup)
    })
}

/// One fenced close, and the report that describes it.
#[allow(clippy::too_many_arguments)]
async fn close(
    db: &PgPool,
    pickup: &Pickup,
    proof: Proof,
    cycle_close: CycleClose,
    outcome: CycleOutcome,
    state: &str,
    failure: Option<CycleFailure>,
    refusal: Option<String>,
) -> Result<CycleReport> {
    let CycleOutcome {
        cpu_ms,
        cases,
        result,
        ..
    } = &outcome;
    let committed =
        registry::commit_cycle(db, pickup.id, pickup.fence, cycle_close, &outcome).await?;
    Ok(CycleReport {
        state: if committed {
            state.into()
        } else {
            "uncommitted".into()
        },
        failure,
        charged_cpu_ms: *cpu_ms,
        charged_cases: *cases,
        artifact_digest: result
            .as_ref()
            .and_then(|r| r.get("artifact_digest"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        refusal,
        committed,
        proof: Some(proof),
        ..CycleReport::new(pickup)
    })
}

/// What a cycle that fell short still records about itself: the plan it was working, the time it used and
/// the sandbox it used it in. Negative outcomes are rows too, and a row carrying only a reason cannot be
/// re-derived by anyone reading it a month later.
fn shortfall(experiment: &Experiment, proof: &Proof, wall_ms: i64, ceiling_ms: i64) -> Value {
    json!({
        "fell_short": true,
        "pairs_planned": experiment.pairs,
        "wall_ms": wall_ms,
        "cpu_ceiling_ms": ceiling_ms,
        "sandbox": proof,
    })
}

/// Run the cycle the scheduler just handed over. Every branch ends in one fenced write, including the
/// branches that decide not to run anything.
pub async fn run_cycle(db: &PgPool, worker: &Worker, pickup: &Pickup) -> Result<CycleReport> {
    let cycle = registry::read_cycle(db, pickup.id)
        .await?
        .context("the dispatched cycle has no row")?;
    ensure!(
        cycle.fence == pickup.fence,
        "the fence moved between the dispatch and the run"
    );

    // Refuse before running: nothing past this point may start a child it cannot bound.
    let left = scheduler::remaining(db).await?;
    let cpu_ms = cycle.cpu_left_ms().min(left.cpu_ms);
    let cases_left = cycle
        .cases_left()
        .min(i32::try_from(left.cases).unwrap_or(i32::MAX));
    // A row whose own budget cannot hold a case and its control is a broken question, whatever the day has
    // left. That is an alarm about the registry, not an empty budget, and the two read differently later.
    if cycle.cases_left() < 2 {
        return refuse(
            db,
            pickup,
            CycleFailure::InvariantAlarm,
            format!(
                "the row froze {} cases, which is not a case and its control",
                cycle.cases_left()
            ),
            None,
        )
        .await;
    }
    if cpu_ms < 1 || cases_left < 2 {
        return refuse(
            db,
            pickup,
            CycleFailure::BudgetExhausted,
            "the day's quota, or this cycle's own budget, has no room left for a run".into(),
            None,
        )
        .await;
    }
    let limits = Limits::for_cycle(cpu_ms);
    let experiment = match experiment_for(&cycle, cases_left) {
        Ok(experiment) => experiment,
        Err(error) => {
            return refuse(
                db,
                pickup,
                CycleFailure::InvariantAlarm,
                error.to_string(),
                None,
            )
            .await;
        }
    };
    // Measured against the clock as it is now, not the tick's time: taking a proof means starting a
    // sandbox, which can legitimately outlast the instant the tick was read at.
    let proof = match prove(worker, &limits).await {
        Ok(proof) if proof.is_current(Utc::now()) => proof,
        Ok(_) => {
            return refuse(
                db,
                pickup,
                CycleFailure::SandboxUnavailable,
                "the isolation proof is older than it claims".into(),
                None,
            )
            .await;
        }
        Err(error) => {
            return refuse(
                db,
                pickup,
                CycleFailure::SandboxUnavailable,
                error.to_string(),
                None,
            )
            .await;
        }
    };
    let work = worker.work_directory()?;
    let mut command = match runner::sandbox(worker.runner_path(), work.path(), &limits) {
        Ok(command) => command,
        Err(error) => {
            return refuse(
                db,
                pickup,
                CycleFailure::SandboxUnavailable,
                error.to_string(),
                Some(proof),
            )
            .await;
        }
    };
    command.args([
        "run",
        "--seed",
        &cycle.seed.to_string(),
        "--pairs",
        &experiment.pairs.to_string(),
        "--oracle-calls",
        &experiment.oracle_calls.to_string(),
        "--reduction-calls",
        &experiment.reduction_calls.to_string(),
        "--output",
        "/out/report.json",
    ]);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            return refuse(
                db,
                pickup,
                CycleFailure::SandboxUnavailable,
                format!("the sandbox could not start: {error}"),
                Some(proof),
            )
            .await;
        }
    };

    // The kernel's cpu ceiling is the hard stop; the wall clock deadline is the belt behind it.
    let ceiling_ms = proof.cpu_ceiling_ms();
    let started = Instant::now();
    let deadline = tokio::time::Instant::now()
        + Duration::from_millis(limits.cpu_seconds * 1_000 + WALL_SLACK_MS);
    let mut heartbeat = tokio::time::interval(HEARTBEAT);
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut charged: i64 = 0;
    let stopped = loop {
        tokio::select! {
            status = child.wait() => break Stopped::Finished(status?),
            _ = tokio::time::sleep_until(deadline) => {
                child.kill().await.ok();
                break Stopped::WallClock;
            }
            _ = heartbeat.tick() => {
                let status = registry::cycle_status(db, pickup.id, pickup.fence).await?;
                match status {
                    // The fence moved. Whoever holds the row now owns whatever this run produces.
                    None => {
                        child.kill().await.ok();
                        break Stopped::Lost;
                    }
                    Some(status) if status.cancelled => {
                        child.kill().await.ok();
                        break Stopped::Cancelled;
                    }
                    Some(status) => {
                        // Charge as we go, under the same fence. A worker killed between two heartbeats
                        // loses at most one heartbeat of accounting, so the day's total cannot drift upward
                        // without anyone noticing.
                        let accrued = elapsed_ms(started).min(ceiling_ms);
                        if accrued > charged
                            && !registry::record_spend(db, pickup.id, pickup.fence, accrued - charged, 0)
                                .await?
                        {
                            child.kill().await.ok();
                            break Stopped::Lost;
                        }
                        charged = charged.max(accrued);
                        if status.cpu_left_ms <= 0 {
                            child.kill().await.ok();
                            break Stopped::Exhausted;
                        }
                        if !registry::renew_cycle(db, pickup.id, pickup.fence, LEASE_SECONDS).await? {
                            child.kill().await.ok();
                            break Stopped::Lost;
                        }
                    }
                }
            }
        }
    };

    // With one pinned core, cpu time cannot exceed wall time, so the elapsed figure is an upper bound on what
    // the day owes this cycle. A kill at the ceiling bills the ceiling.
    let wall_ms = elapsed_ms(started);
    let owed = wall_ms.min(ceiling_ms).max(charged);
    let remainder = owed - charged;
    let refusal = match stopped {
        Stopped::Lost => {
            return Ok(CycleReport {
                state: "uncommitted".into(),
                charged_cpu_ms: charged,
                refusal: Some(
                    "the lease moved while the cycle ran, so the result was discarded".into(),
                ),
                proof: Some(proof),
                ..CycleReport::new(pickup)
            });
        }
        Stopped::WallClock => {
            let outcome = CycleOutcome {
                cpu_ms: remainder,
                cases: 0,
                result: Some(shortfall(&experiment, &proof, wall_ms, ceiling_ms)),
                failure: Some(CycleFailure::Timeout),
            };
            return Ok(close(
                db,
                pickup,
                proof,
                CycleClose::Failed,
                outcome,
                "failed",
                Some(CycleFailure::Timeout),
                Some(format!(
                    "the cycle was still running after {wall_ms} ms of wall clock"
                )),
            )
            .await?);
        }
        Stopped::Exhausted => {
            let outcome = CycleOutcome {
                cpu_ms: remainder,
                cases: 0,
                result: Some(shortfall(&experiment, &proof, wall_ms, ceiling_ms)),
                failure: Some(CycleFailure::BudgetExhausted),
            };
            return Ok(close(
                db,
                pickup,
                proof,
                CycleClose::Failed,
                outcome,
                "failed",
                Some(CycleFailure::BudgetExhausted),
                Some("the cycle reached its own cpu budget".into()),
            )
            .await?);
        }
        Stopped::Cancelled => {
            // Partial evidence, kept: the spend is charged and the row stays cancelled, because the operator
            // stopped it rather than the measurement finishing.
            let outcome = CycleOutcome {
                cpu_ms: remainder,
                cases: 0,
                result: Some(json!({
                    "cancelled_during_run": true,
                    "pairs_planned": experiment.pairs,
                    "wall_ms": wall_ms,
                    "runner_digest": proof.runner_digest,
                })),
                failure: None,
            };
            return Ok(close(
                db,
                pickup,
                proof,
                CycleClose::Cancelled,
                outcome,
                "cancelled",
                None,
                Some("the cycle was cancelled mid-run; its partial evidence was charged".into()),
            )
            .await?);
        }
        Stopped::Finished(status) if !status.success() => {
            // A child killed by its own cpu ceiling exits non-zero at about the ceiling. That is a timeout,
            // not a crash, and the difference matters to whoever reads the row.
            let failure = if wall_ms >= ceiling_ms {
                CycleFailure::Timeout
            } else {
                CycleFailure::RunnerFailed
            };
            (
                failure,
                format!("the runner exited with {status} after {wall_ms} ms"),
                0,
            )
        }
        Stopped::Finished(_) => match runner::load(&work.path().join("report.json")) {
            Ok(artifact) => match check_artifact(&cycle, &experiment, &artifact) {
                Ok(()) => {
                    let cases = artifact.report.cases.len() as i32;
                    let counterexamples = artifact
                        .report
                        .cases
                        .iter()
                        .filter(|case| !matches!(case.verdict, tandem_research::Verdict::Pass))
                        .count();
                    let result = json!({
                        "artifact_digest": artifact.digest,
                        "engine_version": artifact.report.engine_version,
                        "schema_version": artifact.report.schema_version,
                        "seed": artifact.report.seed,
                        "pairs": artifact.report.limits.pairs,
                        "cases": cases,
                        "oracle_calls": artifact.report.oracle_calls,
                        "completion": artifact.report.completion,
                        "counterexamples": counterexamples,
                        "candidates": artifact.report.development_candidates.len(),
                        "wall_ms": wall_ms,
                        "cpu_charged_ms": owed,
                        "sandbox": proof,
                    });
                    return Ok(close(
                        db,
                        pickup,
                        proof,
                        CycleClose::Completed,
                        CycleOutcome::completed(remainder, cases, result),
                        "completed",
                        None,
                        None,
                    )
                    .await?);
                }
                Err(error) => (
                    CycleFailure::InvariantAlarm,
                    format!("invariant alarm: {error}"),
                    0,
                ),
            },
            Err(error) => (
                CycleFailure::RunnerFailed,
                format!("the runner's artifact was not usable: {error}"),
                0,
            ),
        },
    };
    let (failure, reason, cases) = refusal;
    let outcome = CycleOutcome {
        cpu_ms: remainder,
        cases,
        result: Some(shortfall(&experiment, &proof, wall_ms, ceiling_ms)),
        failure: Some(failure),
    };
    close(
        db,
        pickup,
        proof,
        CycleClose::Failed,
        outcome,
        "failed",
        Some(failure),
        Some(reason),
    )
    .await
}

/// One look at the queue: decide, then run what was handed over.
pub enum Tick {
    Ran(CycleReport),
    Held(Hold),
    OverBudget,
    Idle,
    /// Dispatch handed over a cycle whose fence had already moved by the time the worker read it.
    Stale(Uuid),
}

pub async fn tick(db: &PgPool, worker: &Worker, at: DateTime<Utc>) -> Result<Tick> {
    Ok(match scheduler::dispatch(db, at).await? {
        Dispatch::Held(hold) => Tick::Held(hold),
        Dispatch::OverBudget => Tick::OverBudget,
        Dispatch::Idle => Tick::Idle,
        Dispatch::Runs(pickup) => match run_cycle(db, worker, &pickup).await {
            Ok(report) => Tick::Ran(report),
            Err(error) if error.to_string().contains("fence moved") => Tick::Stale(pickup.id),
            Err(error) => return Err(error),
        },
    })
}

/// Where a pass stopped, so a caller can tell "nothing waiting" from "not allowed to run".
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoppedAt {
    NothingLeft,
    OverBudget,
    Held(Hold),
    Cap,
}

pub struct Drain {
    pub reports: Vec<CycleReport>,
    pub stopped: StoppedAt,
}

/// Take cycles until the queue is empty, research is held back, or `cap` have run. A pass is bounded, so a
/// queue that is refilled faster than it drains still hands the machine back.
pub async fn drain(db: &PgPool, worker: &Worker, cap: u32) -> Result<Drain> {
    ensure!(
        cap >= 1,
        "a pass has to be allowed to take at least one cycle"
    );
    let mut reports = Vec::new();
    let stopped = loop {
        match tick(db, worker, Utc::now()).await? {
            Tick::Ran(report) => {
                // A run that committed nothing will not commit on a second attempt either; stop rather
                // than spin on a row that is no longer ours.
                let keep_going = report.committed;
                reports.push(report);
                if !keep_going {
                    break StoppedAt::Cap;
                }
                if reports.len() as u32 >= cap {
                    break StoppedAt::Cap;
                }
            }
            Tick::Held(hold) => break StoppedAt::Held(hold),
            Tick::OverBudget => break StoppedAt::OverBudget,
            Tick::Idle => break StoppedAt::NothingLeft,
            Tick::Stale(_) => break StoppedAt::Cap,
        }
    };
    Ok(Drain { reports, stopped })
}

/// Ask a cycle to stop, with the reason the operator gave. The holder sees the flag at its next heartbeat and
/// closes the row with what it found, so cancellation is cooperative rather than a kill between two writes.
pub async fn cancel(db: &PgPool, id: Uuid, reason: Cancellation) -> Result<Option<ResearchCycle>> {
    registry::cancel_cycle(db, id, reason).await
}

/// The line a cycle would be run in, for an operator who wants to read the sandbox before trusting a cycle to
/// it. This is the same string [`prove`] measured, not a paraphrase of it.
pub fn planned_line(limits: &Limits, runner: &Path, work: &Path) -> Result<String> {
    ensure!(
        limits.file_size_bytes <= MAX_ARTIFACT_BYTES,
        "a sandbox may not be allowed to write more than an artifact can hold"
    );
    let (program, argv) = runner::sandbox_line(runner, work, limits)?;
    Ok(format!("{program} {}", argv.join(" ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits(cpu_seconds: u64) -> Limits {
        Limits {
            cpu_seconds,
            ..Limits::CYCLE
        }
    }

    fn proof(limits: &Limits) -> Proof {
        Proof {
            runner_digest: format!("sha256:{}", "a".repeat(64)),
            proven_at_ms: Utc::now().timestamp_millis(),
            asked: *limits,
            cpu_seconds: limits.cpu_seconds,
            address_space_bytes: limits.address_space_bytes,
            file_size_bytes: limits.file_size_bytes,
            open_files: limits.open_files,
            allowed_cpus: 1,
            network_blocked: true,
            environment_hidden: true,
            host_paths_hidden: true,
        }
    }

    #[test]
    fn a_proof_only_covers_the_ceiling_it_measured() {
        let limits = limits(60);
        assert!(proof(&limits).shows(&limits).is_ok());
        // Tighter than asked is still bounded, and the run is billed against the ceiling it got.
        assert!(
            Proof {
                cpu_seconds: 30,
                ..proof(&limits)
            }
            .shows(&limits)
            .is_ok()
        );
        for wider in [
            Proof {
                network_blocked: false,
                ..proof(&limits)
            },
            Proof {
                environment_hidden: false,
                ..proof(&limits)
            },
            Proof {
                host_paths_hidden: false,
                ..proof(&limits)
            },
            Proof {
                allowed_cpus: 4,
                ..proof(&limits)
            },
            Proof {
                allowed_cpus: 0,
                ..proof(&limits)
            },
            Proof {
                cpu_seconds: 61,
                ..proof(&limits)
            },
            Proof {
                cpu_seconds: 0,
                ..proof(&limits)
            },
            Proof {
                address_space_bytes: limits.address_space_bytes + 1,
                ..proof(&limits)
            },
            Proof {
                address_space_bytes: 1024 * 1024,
                ..proof(&limits)
            },
            Proof {
                file_size_bytes: limits.file_size_bytes + 1,
                ..proof(&limits)
            },
            Proof {
                open_files: limits.open_files + 1,
                ..proof(&limits)
            },
        ] {
            let error = wider
                .shows(&limits)
                .expect_err("a leak or a wider ceiling has to be refused");
            assert!(
                error.to_string().len() > 20,
                "a refusal has to say what it refused: {error}"
            );
        }
    }

    #[test]
    fn a_stale_proof_is_not_a_proof() {
        let held = proof(&limits(60));
        let at = Utc::now();
        assert!(held.is_current(at));
        let ttl = i64::try_from(PROOF_TTL.as_millis()).unwrap();
        let mut stale = Proof {
            proven_at_ms: at.timestamp_millis() - ttl - 1,
            ..held.clone()
        };
        assert!(!stale.is_current(at));
        // A proof from in front of the clock is not current either.
        stale.proven_at_ms = at.timestamp_millis() + ttl + 1;
        assert!(!stale.is_current(at));
    }

    #[test]
    fn a_measured_ceiling_is_the_billing_ceiling() {
        assert_eq!(proof(&limits(60)).cpu_ceiling_ms(), 60_000);
        assert_eq!(proof(&limits(1)).cpu_ceiling_ms(), 1_000);
        assert_eq!(proof(&limits(600)).cpu_ceiling_ms(), 600_000);
    }

    #[test]
    fn a_case_budget_becomes_pairs_that_fit_inside_it() {
        let mut cycle = cycle();
        let planned = experiment_for(&cycle, 1_000).unwrap();
        assert_eq!(planned.pairs, 500);
        assert_eq!(planned.oracle_calls, 8_000);
        assert_eq!(planned.reduction_calls, 128);
        assert!(planned.validate().is_ok());
        // The day's remainder, not the row's budget, is the ceiling that counts.
        assert_eq!(experiment_for(&cycle, 40).unwrap().pairs, 20);
        assert_eq!(experiment_for(&cycle, 3).unwrap().pairs, 1);
        // An odd case count leaves a case unspent rather than rounding up past the budget.
        assert!(i64::from(experiment_for(&cycle, 999).unwrap().pairs) * 2 <= 999);
        // A spend already on the row comes off it.
        cycle.spent_cases = 990;
        assert_eq!(experiment_for(&cycle, 1_000).unwrap().pairs, 5);
        // Two cases is the smallest run that measures anything: a case and its control.
        assert_eq!(experiment_for(&cycle, 2).unwrap().pairs, 1);
        cycle.spent_cases = 999;
        assert!(experiment_for(&cycle, 1_000).is_err());
        for cases in [0, 1, 1_000] {
            let error = experiment_for(&cycle, cases).unwrap_err();
            assert!(
                error.to_string().contains("case and its control"),
                "{error}"
            );
        }
    }

    #[test]
    fn the_smallest_cycle_the_registry_accepts_still_runs_a_pair() {
        let mut cycle = cycle();
        cycle.budget_cases = 1;
        cycle.budget_cpu_ms = 1;
        // One case cannot be measured against a control, so the plan is refused rather than rounded up.
        assert!(experiment_for(&cycle, 1).is_err());
        cycle.budget_cases = 2;
        assert_eq!(experiment_for(&cycle, 1_000).unwrap().pairs, 1);
    }

    fn cycle() -> ResearchCycle {
        ResearchCycle {
            id: Uuid::nil(),
            parent_id: None,
            objective: "coverage".into(),
            band: "coverage".into(),
            seed: 7,
            selection: sqlx::types::Json(json!({})),
            baseline_digest: String::new(),
            // The row freezes the policy the measurement has to have been made under, which is the same
            // strict policy the runner uses: a cycle enqueued under another one is an alarm, not a result.
            policy_digest: tandem_engine::Policy::strict().digest(),
            engine_version: tandem_engine::ENGINE_VERSION.into(),
            schema_version: 1,
            state: "running".into(),
            budget_cpu_ms: 600_000,
            budget_cases: 1_000,
            spent_cpu_ms: 0,
            spent_cases: 0,
            lease_until: None,
            fence: 1,
            attempts: 1,
            due_at: Utc::now(),
            cancelled: false,
            cancellation_reason: None,
            result: None,
            failure: None,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    #[test]
    fn an_artifact_is_checked_against_the_question_the_row_froze() {
        let experiment = Experiment {
            pairs: 4,
            oracle_calls: 64,
            reduction_calls: 8,
        };
        let row = cycle();
        let artifact =
            Artifact::new(tandem_research::run(row.seed as u64, experiment).unwrap()).unwrap();
        assert!(check_artifact(&row, &experiment, &artifact).is_ok());

        let wrong_question = ResearchCycle {
            seed: row.seed + 1,
            ..row.clone()
        };
        assert!(check_artifact(&wrong_question, &experiment, &artifact).is_err());
        // A cycle frozen under a different policy is an alarm, not a result to file.
        let wrong_policy = ResearchCycle {
            policy_digest: format!("sha256:{}", "9".repeat(64)),
            ..row.clone()
        };
        assert!(check_artifact(&wrong_policy, &experiment, &artifact).is_err());
        assert!(
            check_artifact(
                &row,
                &Experiment {
                    pairs: 8,
                    ..experiment
                },
                &artifact
            )
            .is_err()
        );
        assert!(
            check_artifact(
                &ResearchCycle {
                    engine_version: "0.0.0".into(),
                    ..row.clone()
                },
                &experiment,
                &artifact
            )
            .is_err()
        );
        // A row allowed fewer cases than the artifact holds cannot accept it.
        assert!(
            check_artifact(
                &ResearchCycle {
                    budget_cases: 2,
                    ..row.clone()
                },
                &experiment,
                &artifact
            )
            .is_err()
        );
        let tampered = Artifact {
            digest: format!("sha256:{}", "b".repeat(64)),
            ..artifact.clone()
        };
        assert!(check_artifact(&row, &experiment, &tampered).is_err());
        let unsynthetic = Artifact {
            report: tandem_research::Report {
                synthetic_only: false,
                ..artifact.report.clone()
            },
            digest: artifact.digest.clone(),
        };
        assert!(check_artifact(&row, &experiment, &unsynthetic).is_err());
    }

    #[test]
    fn a_probe_report_has_to_be_the_one_this_worker_asked_for() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("proof.json");
        let nonce = probe_nonce();
        assert_eq!(nonce.len(), 64);
        assert!(nonce.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(nonce, probe_nonce());
        // No file at all: the child wrote nothing into the mount.
        assert!(read_report(&path, &nonce).is_err());
        std::fs::write(&path, b"not json").unwrap();
        assert!(read_report(&path, &nonce).is_err());
        std::fs::write(
            &path,
            json!({"probe_version": 2, "nonce": nonce}).to_string(),
        )
        .unwrap();
        assert!(read_report(&path, &nonce).is_err());
        std::fs::write(
            &path,
            json!({"probe_version": 1, "nonce": probe_nonce()}).to_string(),
        )
        .unwrap();
        assert!(read_report(&path, &nonce).is_err());
        std::fs::write(
            &path,
            json!({"probe_version": 1, "nonce": nonce}).to_string(),
        )
        .unwrap();
        assert!(read_report(&path, &nonce).is_ok());
        // A number where a ceiling belongs is not a ceiling.
        let full = json!({
            "probe_version": 1, "nonce": nonce,
            "cpu_seconds": 60, "address_space_bytes": 1024, "file_size_bytes": 1024,
            "open_files": 64, "allowed_cpus": 1,
            "network_blocked": true, "environment_hidden": true, "host_paths_hidden": true,
        });
        std::fs::write(&path, full.to_string()).unwrap();
        let report = read_report(&path, &nonce).unwrap();
        let proof = Proof {
            runner_digest: format!("sha256:{}", "a".repeat(64)),
            proven_at_ms: Utc::now().timestamp_millis(),
            asked: limits(60),
            cpu_seconds: report["cpu_seconds"].as_u64().unwrap(),
            address_space_bytes: report["address_space_bytes"].as_u64().unwrap(),
            file_size_bytes: report["file_size_bytes"].as_u64().unwrap(),
            open_files: report["open_files"].as_u64().unwrap(),
            allowed_cpus: report["allowed_cpus"].as_u64().unwrap(),
            network_blocked: report["network_blocked"].as_bool().unwrap(),
            environment_hidden: report["environment_hidden"].as_bool().unwrap(),
            host_paths_hidden: report["host_paths_hidden"].as_bool().unwrap(),
        };
        assert_eq!(proof.cpu_seconds, 60);
        #[cfg(unix)]
        {
            let link = directory.path().join("link.json");
            std::os::unix::fs::symlink("/etc/passwd", &link).unwrap();
            assert!(read_report(&link, &nonce).is_err());
        }
    }

    #[test]
    fn the_planned_line_is_the_line_the_proof_measured() {
        let limits = limits(120);
        let line = planned_line(
            &limits,
            Path::new("/worker/tandem-research"),
            Path::new("/worker/scratch"),
        )
        .unwrap();
        // No `--` after the core: util-linux taskset would try to exec a program called `--`.
        assert!(line.starts_with("/usr/bin/taskset -c 0 /usr/bin/prlimit"));
        assert!(line.contains("--cpu=120"), "{line}");
        assert!(line.contains(&format!("--fsize={}", limits.file_size_bytes)));
        assert!(line.contains("--ro-bind /worker/tandem-research /runner"));
        assert!(line.contains("--bind /worker/scratch /out"));
        assert!(line.contains("/usr/bin/bwrap --unshare-all"));
        // A ceiling wider than the artifact ceiling would let a run write past what intake can read.
        assert!(
            planned_line(
                &Limits {
                    file_size_bytes: MAX_ARTIFACT_BYTES * 2,
                    ..limits
                },
                Path::new("/worker/tandem-research"),
                Path::new("/worker/scratch"),
            )
            .is_err()
        );
    }

    #[test]
    fn a_snapshot_refuses_a_relative_runner_because_no_digest_could_name_it() {
        let error = Worker::snapshot(Path::new("tandem-research")).unwrap_err();
        assert!(error.to_string().contains("absolute path"), "{error}");
        // A snapshot of a file that exists is digested, whatever it contains: the refusal to run an
        // unprovable sandbox happens at proof time, not here.
        let directory = tempfile::tempdir().unwrap();
        let stand_in = directory.path().join("not-a-runner");
        std::fs::write(&stand_in, b"#!/bin/sh\nexit 9\n").unwrap();
        let worker = Worker::snapshot(&stand_in).unwrap();
        assert_eq!(worker.digest(), runner::binary_digest(&stand_in).unwrap());
        assert!(worker.runner_path().is_absolute());
        // Scratch lives inside the snapshot directory, so dropping the worker takes the outputs with it.
        let work = worker.work_directory().unwrap();
        assert_eq!(work.path().parent().unwrap(), worker.directory.path());
    }

    #[tokio::test]
    async fn a_run_that_cannot_be_proven_is_refused() {
        let directory = tempfile::tempdir().unwrap();
        let stand_in = directory.path().join("not-a-runner");
        std::fs::write(&stand_in, b"not an executable file at all").unwrap();
        let worker = Worker::snapshot(&stand_in).unwrap();
        // Whatever the machine, the proof either measures the ceilings or the worker is told why not. A text
        // file cannot be exec'd inside the mount, so this must be an error rather than a silent pass.
        let error = prove(&worker, &Limits::CYCLE).await.unwrap_err();
        assert!(!error.to_string().is_empty());
    }

    #[test]
    fn the_worker_never_asks_for_a_ceiling_the_quota_does_not_allow() {
        // Both ceilings a worker can use are inside the addendum's constraints, and nothing wider is.
        assert!(Limits::DEVELOPMENT.validate().is_ok());
        assert!(Limits::CYCLE.validate().is_ok());
        assert_eq!(Limits::CYCLE.cpu_seconds, 600);
        assert_eq!(Limits::CYCLE.address_space_bytes, 1024 * 1024 * 1024);
        assert_eq!(Limits::CYCLE.file_size_bytes, MAX_ARTIFACT_BYTES);
        assert_eq!(Limits::CYCLE.core, Some(0));
        for cpu_ms in [1, 999, 1_000, 600_000, 7_200_000] {
            let limits = Limits::for_cycle(cpu_ms);
            assert!(limits.validate().is_ok(), "{cpu_ms}");
            assert!(limits.cpu_seconds <= Limits::CYCLE.cpu_seconds);
            assert!(proof(&limits).shows(&limits).is_ok());
        }
    }
}
