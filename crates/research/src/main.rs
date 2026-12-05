// SPDX-License-Identifier: AGPL-3.0-only

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use tandem_research::{Artifact, Limits, run};

const MAX_ARTIFACT_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Parser)]
#[command(
    about = "Local synthetic experiments; no participant data, provider calls or policy deployment."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    Run {
        #[arg(long)]
        seed: u64,
        #[arg(long, default_value_t = 32)]
        pairs: u32,
        #[arg(long, default_value_t = 2048)]
        oracle_calls: u32,
        #[arg(long, default_value_t = 128)]
        reduction_calls: u32,
        #[arg(long)]
        output: PathBuf,
    },
    Verify {
        artifact: PathBuf,
    },
    Temporal {
        input: PathBuf,
        #[arg(long)]
        output: PathBuf,
        #[arg(long, default_value_t = 1_000_000)]
        edge_visits: u32,
        #[arg(long, default_value_t = 100)]
        timeout_ms: u64,
    },
}

fn save(path: &Path, value: &impl serde::Serialize) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(value)?;
    ensure!(
        bytes.len() as u64 <= MAX_ARTIFACT_BYTES,
        "artifact exceeds size limit"
    );
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(&bytes)?;
    file.as_file().sync_all()?;
    file.persist_noclobber(path)
        .context("could not publish artifact without overwriting an existing file")?;
    #[cfg(unix)]
    File::open(parent)?.sync_all()?;
    Ok(())
}

fn load(path: &Path) -> Result<Artifact> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_ARTIFACT_BYTES + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_ARTIFACT_BYTES,
        "artifact exceeds size limit"
    );
    let value: serde_json::Value = serde_json::from_slice(&bytes)?;
    let artifact: Artifact = serde_json::from_value(value.clone())?;
    ensure!(
        serde_json::to_value(&artifact)? == value,
        "artifact contains unknown or noncanonical fields"
    );
    Ok(artifact)
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Run {
            seed,
            pairs,
            oracle_calls,
            reduction_calls,
            output,
        } => {
            let artifact = Artifact::new(run(
                seed,
                Limits {
                    pairs,
                    oracle_calls,
                    reduction_calls,
                },
            )?)?;
            save(&output, &artifact)?;
            println!(
                "{:?}: {} cases, {} oracle calls; {}",
                artifact.report.completion,
                artifact.report.cases.len(),
                artifact.report.oracle_calls,
                output.display()
            );
            println!(
                "Synthetic development checks only; no independent validation or production change."
            );
        }
        Command::Verify { artifact } => {
            let loaded = load(&artifact)?;
            loaded.verify()?;
            println!("Reproduced {}", loaded.digest);
        }
        Command::Temporal {
            input,
            output,
            edge_visits,
            timeout_ms,
        } => {
            let mut bytes = Vec::new();
            File::open(input)?.take(1_048_577).read_to_end(&mut bytes)?;
            ensure!(
                bytes.len() <= 1_048_576,
                "temporal input exceeds size limit"
            );
            let network = serde_json::from_slice(&bytes)?;
            let report = tandem_research::temporal::analyze(
                network,
                tandem_research::temporal::Limits {
                    edge_visits,
                    timeout_ms,
                },
            )?;
            save(&output, &report)?;
            println!(
                "Admitted synthetic premises: {:?}; including reported clocks: {:?}",
                report.admitted.result, report.including_reported_clocks.result
            );
            println!(
                "Conditional synthetic diagnostics only; no verified chronology, human attribution or production change."
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artifacts_round_trip_without_overwriting_existing_evidence() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("report.json");
        let artifact = Artifact::new(
            run(
                0,
                Limits {
                    pairs: 5,
                    ..Limits::default()
                },
            )
            .unwrap(),
        )
        .unwrap();
        save(&path, &artifact).unwrap();
        assert_eq!(load(&path).unwrap(), artifact);
        assert!(save(&path, &artifact).is_err());
        assert_eq!(load(&path).unwrap(), artifact);
    }

    #[test]
    fn unknown_nested_fields_cannot_survive_artifact_verification() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("report.json");
        let artifact = Artifact::new(
            run(
                0,
                Limits {
                    pairs: 1,
                    ..Limits::default()
                },
            )
            .unwrap(),
        )
        .unwrap();
        let mut value = serde_json::to_value(artifact).unwrap();
        value["report"]["cases"][0]["evaluation"]["ledger"]["untrusted_claim"] =
            serde_json::json!("extra");
        std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
        assert!(load(&path).is_err());
    }

    #[test]
    fn malformed_and_oversized_artifacts_are_rejected() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("report.json");
        std::fs::write(&path, b"{\"digest\":").unwrap();
        assert!(load(&path).is_err());
        File::create(&path)
            .unwrap()
            .set_len(MAX_ARTIFACT_BYTES + 1)
            .unwrap();
        assert!(load(&path).is_err());
    }
}
