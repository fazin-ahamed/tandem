// SPDX-License-Identifier: AGPL-3.0-only

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use sqlx::postgres::PgPoolOptions;
use std::{path::PathBuf, time::Duration};
use tandem_research::Limits;
use tandem_research_jobs::{MIGRATOR, Manifest, cancel, claim, get, runner, submit};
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
    let production: bool = sqlx::query_scalar(
        "SELECT to_regclass('public.events') IS NOT NULL OR to_regclass('public.users') IS NOT NULL")
        .fetch_one(&db).await?;
    ensure!(
        !production,
        "refusing to use a participant database for research"
    );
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
    }
    Ok(())
}
