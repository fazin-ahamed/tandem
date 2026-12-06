// SPDX-License-Identifier: AGPL-3.0-only

use crate::{Failure, Lease, fail, finish, renew, verify_artifact};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::{fs::File, io::Read, path::Path, process::Stdio, time::Duration};
use tandem_research::Artifact;
use tokio::process::Command;

/// The most a single artifact may hold. `intake::Budget` reads the same number, so the listing check and the
/// reader cannot disagree about what is too big.
pub const MAX_ARTIFACT_BYTES: u64 = 16 * 1024 * 1024;

pub fn binary_digest(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = [0_u8; 65_536];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    Ok(format!("sha256:{:x}", hash.finalize()))
}

fn sandbox(binary: &Path, output: &Path) -> Result<Command> {
    ensure!(
        cfg!(target_os = "linux"),
        "the research runner requires Linux isolation"
    );
    let mut command = Command::new("/usr/bin/prlimit");
    command
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    command.args([
        "--as=536870912",
        "--cpu=30",
        "--fsize=16777216",
        "--nofile=64",
        "--",
        "/usr/bin/bwrap",
        "--unshare-all",
        "--unshare-user",
        "--die-with-parent",
        "--new-session",
        "--disable-userns",
        "--cap-drop",
        "ALL",
        "--clearenv",
    ]);
    for directory in ["/usr/lib", "/usr/lib64", "/lib", "/lib64"] {
        if Path::new(directory).exists() {
            command.args(["--ro-bind", directory, directory]);
        }
    }
    command
        .arg("--ro-bind")
        .arg(binary)
        .arg("/runner")
        .arg("--bind")
        .arg(output)
        .arg("/out")
        .args([
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--tmpfs",
            "/tmp",
            "--setenv",
            "HOME",
            "/nonexistent",
            "--setenv",
            "TMPDIR",
            "/tmp",
            "--chdir",
            "/out",
            "--",
            "/runner",
        ]);
    Ok(command)
}

fn load(path: &Path) -> Result<Artifact> {
    ensure!(
        std::fs::symlink_metadata(path)?.file_type().is_file(),
        "artifact must be a regular file"
    );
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
        "unknown artifact fields"
    );
    Ok(artifact)
}

pub async fn execute(db: &PgPool, lease: &Lease, binary: &Path) -> Result<bool> {
    lease.manifest.validate()?;
    let staging = tempfile::tempdir()?;
    let snapshot = staging.path().join("runner");
    std::fs::copy(binary, &snapshot).context("could not snapshot research runner")?;
    if binary_digest(&snapshot)? != lease.manifest.runner_digest {
        return fail(db, lease, Failure::RunnerMismatch).await;
    }
    if !renew(db, lease).await? {
        return Ok(false);
    }
    let output = tempfile::tempdir()?;
    let mut command = match sandbox(&snapshot, output.path()) {
        Ok(command) => command,
        Err(_) => return fail(db, lease, Failure::SandboxUnavailable).await,
    };
    command.args([
        "run",
        "--seed",
        &lease.manifest.seed.to_string(),
        "--pairs",
        &lease.manifest.limits.pairs.to_string(),
        "--oracle-calls",
        &lease.manifest.limits.oracle_calls.to_string(),
        "--reduction-calls",
        &lease.manifest.limits.reduction_calls.to_string(),
        "--output",
        "/out/report.json",
    ]);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(_) => return fail(db, lease, Failure::SandboxUnavailable).await,
    };
    let execution = async {
        let mut heartbeat = tokio::time::interval(Duration::from_secs(5));
        loop {
            tokio::select! {
                status = child.wait() => return Ok::<_, anyhow::Error>(Some(status?)),
                _ = heartbeat.tick() => {
                    if !renew(db, lease).await? {
                        return Ok(None);
                    }
                }
            }
        }
    };
    let status = match tokio::time::timeout(Duration::from_secs(60), execution).await {
        Ok(Ok(Some(status))) => status,
        Ok(Ok(None)) => {
            child.kill().await?;
            return Ok(false);
        }
        Ok(Err(error)) => {
            child.kill().await?;
            return Err(error);
        }
        Err(_) => {
            child.kill().await?;
            return fail(db, lease, Failure::Timeout).await;
        }
    };
    if !status.success() {
        return fail(db, lease, Failure::RunnerFailed).await;
    }
    let artifact = match load(&output.path().join("report.json")) {
        Ok(artifact) => artifact,
        Err(_) => return fail(db, lease, Failure::InvalidArtifact).await,
    };
    if verify_artifact(lease, &artifact).is_err() {
        return fail(db, lease, Failure::InvalidArtifact).await;
    }
    finish(db, lease, Some(artifact), None).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_and_oversized_results_are_rejected() {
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

    #[cfg(unix)]
    #[test]
    fn symlink_results_are_rejected() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("report.json");
        std::os::unix::fs::symlink("/etc/passwd", &path).unwrap();
        assert!(load(&path).is_err());
    }

    #[test]
    #[ignore = "invoked only inside the isolation test"]
    fn isolated_probe() {
        let port = std::env::args()
            .find_map(|arg| arg.strip_prefix("port=").map(str::to_owned))
            .unwrap();
        let address = format!("127.0.0.1:{port}").parse().unwrap();
        assert!(
            std::net::TcpStream::connect_timeout(&address, Duration::from_millis(100)).is_err()
        );
        assert!(std::env::var_os("RESEARCH_SECRET_CANARY").is_none());
        assert!(!Path::new("/etc/passwd").exists());
        assert!(!Path::new("/home").exists());
        assert!(!Path::new("/usr/bin").exists());
        std::fs::write("/out/probe-passed", b"isolated").unwrap();
    }

    #[tokio::test]
    #[ignore = "requires Linux user namespaces, bubblewrap and prlimit"]
    async fn sandbox_blocks_host_network_files_and_inherited_environment() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let output = tempfile::tempdir().unwrap();
        let executable = std::env::current_exe().unwrap();
        let mut command = sandbox(&executable, output.path()).unwrap();
        command.env("RESEARCH_SECRET_CANARY", "must-not-reach-runner");
        command.args([
            "--exact",
            "runner::tests::isolated_probe",
            "--ignored",
            "--nocapture",
            "--",
            &format!("port={}", listener.local_addr().unwrap().port()),
        ]);
        let result = command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .await
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(
            std::fs::read(output.path().join("probe-passed")).unwrap(),
            b"isolated"
        );
    }
}
