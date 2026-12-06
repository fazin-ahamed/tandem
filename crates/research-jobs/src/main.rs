// SPDX-License-Identifier: AGPL-3.0-only

use anyhow::{Context, Result, anyhow};
use clap::{Parser, Subcommand};
use sqlx::postgres::PgPoolOptions;
use std::{path::PathBuf, time::Duration};
use tandem_research::{Limits, registry};
use tandem_research_jobs::{
    MIGRATOR, Manifest, cancel, claim, ensure_research_database, evidence, get, runner, submit,
    worker,
};
use uuid::Uuid;

#[derive(Parser)]
#[command(
    about = "Finite synthetic development jobs; no participant data, independent validation or release authority."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    Migrate,
    Submit {
        #[arg(long)]
        seed: u64,
        #[arg(long)]
        runner: PathBuf,
        #[arg(long, default_value_t = 32)]
        pairs: u32,
        #[arg(long, default_value_t = 2048)]
        oracle_calls: u32,
        #[arg(long, default_value_t = 128)]
        reduction_calls: u32,
    },
    Work {
        #[arg(long)]
        runner: PathBuf,
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=32))]
        jobs: u32,
    },
    Status {
        id: Uuid,
    },
    Cancel {
        id: Uuid,
    },
    /// Show the sandbox a research cycle would run in, measured rather than asserted.
    Prove {
        #[arg(long)]
        runner: PathBuf,
    },
    /// Run research cycles: prove isolation, run one cycle inside it, file the artifact, repeat.
    Research {
        #[arg(long)]
        runner: PathBuf,
        #[arg(long, default_value_t = 4, value_parser = clap::value_parser!(u32).range(1..=12))]
        cycles: u32,
    },
    /// Queue a cycle for the research worker to pick up.
    Enqueue {
        #[arg(long, value_parser = clap::builder::PossibleValuesParser::new(registry::NewCycle::BANDS.iter().copied()))]
        band: String,
        #[arg(long, default_value = "coverage", value_parser = clap::builder::PossibleValuesParser::new(registry::NewCycle::OBJECTIVES.iter().copied()))]
        objective: String,
        #[arg(long)]
        seed: i64,
        /// The ceiling on cpu the cycle may spend, in whole seconds, up to the addendum's ten minutes.
        #[arg(long, default_value_t = 600, value_parser = clap::value_parser!(i64).range(1..=registry::NewCycle::MAX_BUDGET_CPU_MS / 1000))]
        cpu_seconds: i64,
        #[arg(long, default_value_t = 1000, value_parser = clap::value_parser!(i32).range(2..=i64::from(registry::NewCycle::MAX_BUDGET_CASES)))]
        cases: i32,
        /// The dataset the cycle draws its cases from. Frozen into the row, because a cycle that does not say
        /// what it measured against cannot be re-derived.
        #[arg(long)]
        dataset: String,
        /// The baseline this cycle is judged against. Defaults to the dataset it reads.
        #[arg(long)]
        baseline: Option<String>,
    },
    /// Ask a cycle to stop. A running cycle keeps its fence and commits what it found.
    StopCycle {
        id: Uuid,
        #[arg(long, default_value = "operator")]
        reason: String,
    },
    /// Build the evidence pack for one candidate artifact: what research ran, what it cost, what an
    /// independent evaluator measured, and what is still missing. Reads the registry and writes nothing.
    Evidence {
        #[arg(long)]
        artifact: String,
        /// JSON array of trusted keys, in the shape the registry holds them.
        #[arg(long)]
        trust: Option<PathBuf>,
        /// A public key to trust, as hex. Repeatable.
        #[arg(long)]
        key: Vec<String>,
    },
}

/// The trust store for one command, from a file of keys, keys given on the line, or both. A pack verified
/// against an empty store reports every signature as broken, which is the honest answer and not a pass.
fn trusted_store(trust: Option<&PathBuf>, keys: &[String]) -> Result<tandem_manifest::TrustStore> {
    let mut store = match trust {
        Some(path) => {
            let text = std::fs::read_to_string(path)
                .with_context(|| format!("could not read the trust file at {}", path.display()))?;
            let listed = serde_json::from_str::<Vec<tandem_manifest::sign::TrustedKey>>(&text)?;
            tandem_manifest::TrustStore::from_keys(listed).map_err(anyhow::Error::from)?
        }
        None => tandem_manifest::TrustStore::empty(),
    };
    for key in keys {
        let key =
            tandem_manifest::VerifyingKey::from_hex(key.trim()).map_err(anyhow::Error::from)?;
        store
            .add(&key, "given on the command line", 0, None)
            .map_err(anyhow::Error::from)?;
    }
    Ok(store)
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let url = std::env::var("TANDEM_RESEARCH_DATABASE_URL")
        .context("set TANDEM_RESEARCH_DATABASE_URL to a dedicated research database; DATABASE_URL is never inherited")?;
    let db = PgPoolOptions::new()
        .max_connections(3)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&url)
        .await?;
    ensure_research_database(&db).await?;
    match cli.command {
        Command::Migrate => {
            MIGRATOR.run(&db).await?;
            println!("Research-only schema migrated.");
        }
        Command::Submit {
            seed,
            runner,
            pairs,
            oracle_calls,
            reduction_calls,
        } => {
            let manifest = Manifest::new(
                seed,
                Limits {
                    pairs,
                    oracle_calls,
                    reduction_calls,
                },
                runner::binary_digest(&runner)?,
            )?;
            println!("{}", submit(&db, manifest).await?);
        }
        Command::Work { runner, jobs } => {
            for _ in 0..jobs {
                let Some(lease) = claim(&db).await? else {
                    println!("No eligible development jobs.");
                    break;
                };
                let committed = tokio::select! {
                    result = runner::execute(&db, &lease, &runner) => result?,
                    signal = tokio::signal::ctrl_c() => {
                        signal?;
                        anyhow::bail!("worker interrupted; unfinished attempts can be reclaimed after their lease expires");
                    }
                };
                let job = get(&db, lease.id).await?;
                println!(
                    "{}: {}; committed={committed}; reason={}",
                    job.id,
                    job.state,
                    job.failure.as_deref().unwrap_or("none")
                );
            }
            println!("Synthetic development only; no independent validation or production change.");
        }
        Command::Status { id } => {
            println!("{}", serde_json::to_string_pretty(&get(&db, id).await?)?)
        }
        Command::Cancel { id } => println!("cancelled={}", cancel(&db, id).await?),
        Command::Prove { runner: binary } => {
            let worker = worker::Worker::snapshot(&binary)?;
            let proof = worker::prove(&worker, &runner::Limits::CYCLE).await?;
            println!("{}", serde_json::to_string_pretty(&proof)?);
            println!(
                "One cycle may now be run in this sandbox: the ceilings above are the ones a child measured on itself."
            );
        }
        Command::Research {
            runner: binary,
            cycles,
        } => {
            let worker = worker::Worker::snapshot(&binary)?;
            let drain = worker::drain(&db, &worker, cycles).await?;
            for report in &drain.reports {
                println!(
                    "{}: {} band={} charged={}ms cases={} committed={}{}",
                    report.id,
                    report.state,
                    report.band,
                    report.charged_cpu_ms,
                    report.charged_cases,
                    report.committed,
                    report
                        .refusal
                        .as_deref()
                        .map(|reason| format!(" reason={reason}"))
                        .unwrap_or_default()
                );
            }
            println!(
                "{} cycle(s) attempted; the pass stopped because {:?}.",
                drain.reports.len(),
                drain.stopped
            );
            println!("Synthetic research only; no participant data and no release authority.");
        }
        Command::Enqueue {
            band,
            objective,
            seed,
            cpu_seconds,
            cases,
            dataset,
            baseline,
        } => {
            // Frozen from the engine that will answer, so the artifact the worker files agrees with the row
            // instead of the row being edited later to match it.
            let cycle = registry::NewCycle {
                id: Uuid::new_v4(),
                parent_id: None,
                objective,
                band,
                seed,
                selection: serde_json::json!({ "dataset": dataset }),
                baseline_digest: baseline.unwrap_or_else(|| dataset.clone()),
                policy_digest: tandem_engine::Policy::strict().digest(),
                engine_version: tandem_engine::ENGINE_VERSION.into(),
                schema_version: tandem_research::REPORT_SCHEMA_VERSION as i32,
                budget_cpu_ms: cpu_seconds * 1_000,
                budget_cases: cases,
            };
            let (row, inserted) = registry::enqueue_cycle(&db, &cycle).await?;
            println!(
                "{}: {} {} cycle at seed {seed}, budget={}ms/{} cases, dataset={dataset}",
                row.id,
                if inserted { "queued" } else { "already queued" },
                row.band,
                row.budget_cpu_ms,
                row.budget_cases,
            );
            println!(
                "Synthetic research only; a cycle the worker cannot isolate is refused, not run."
            );
        }
        Command::Evidence {
            artifact,
            trust,
            key,
        } => {
            let store = trusted_store(trust.as_ref(), &key)?;
            let pack = evidence::build(
                &db,
                &store,
                &artifact,
                chrono::Utc::now().timestamp_millis(),
            )
            .await?;
            println!("{}", pack.to_json()?);
            let blocking = pack.blocking();
            println!(
                "{} of {} checks passed; the pack is {} and {}.",
                pack.checks.len() - blocking.len(),
                pack.checks.len(),
                pack.digest()?,
                if blocking.is_empty() {
                    "complete: nothing it reports is unexplained".to_owned()
                } else {
                    format!(
                        "not ready: {}",
                        blocking
                            .iter()
                            .map(|check| check.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                }
            );
            println!(
                "A pack is evidence for a reviewer, not release authority; the controller decides from the rows."
            );
        }
        Command::StopCycle { id, reason } => {
            let reason = registry::Cancellation::parse(&reason)
                .ok_or_else(|| anyhow!("unknown cancellation reason {reason}"))?;
            match worker::cancel(&db, id, reason).await? {
                Some(cycle) => println!(
                    "{} is {}; reason={}; fence={}",
                    cycle.id,
                    cycle.state,
                    reason.as_str(),
                    cycle.fence
                ),
                None => println!("{id} was not queued, running or paused, and nothing changed"),
            }
        }
    }
    Ok(())
}
