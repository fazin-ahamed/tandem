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

/// What the sandbox is asked to enforce, and therefore what a probe has to report back for the isolation to
/// count as shown. The numbers are the addendum's initial operating constraints (1 vCPU, 512 MiB–1 GiB, one
/// ten-minute cycle), stated once so a development job and a research cycle cannot drift apart from them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    /// Whole CPU seconds, because `RLIMIT_CPU` counts in seconds. A child that reaches it is signalled.
    pub cpu_seconds: u64,
    pub address_space_bytes: u64,
    pub file_size_bytes: u64,
    pub open_files: u64,
    /// The cpu the child is pinned to. `None` leaves it unpinned, which no research worker asks for.
    pub core: Option<u8>,
}

impl Limits {
    /// The development job's ceiling. Its lease is 30 seconds, so nothing may outlive the lease.
    pub const DEVELOPMENT: Self = Self {
        cpu_seconds: 30,
        address_space_bytes: 512 * 1024 * 1024,
        file_size_bytes: MAX_ARTIFACT_BYTES,
        open_files: 64,
        core: Some(0),
    };

    /// The largest ceiling a cycle may claim: ten CPU-minutes and one gibibyte, on one core.
    pub const CYCLE: Self = Self {
        cpu_seconds: 600,
        address_space_bytes: 1024 * 1024 * 1024,
        file_size_bytes: MAX_ARTIFACT_BYTES,
        open_files: 64,
        core: Some(0),
    };

    /// The ceilings for the CPU a cycle has left, rounded up to the second the kernel counts in. Bounded by
    /// [`Limits::CYCLE`], so a row carrying a bigger number still cannot spend it.
    pub fn for_cycle(cpu_ms_left: i64) -> Self {
        // Whole seconds, rounded up so a cycle never gets less than it was budgeted.
        let seconds = (cpu_ms_left.max(0) + 999) / 1_000;
        Self {
            cpu_seconds: seconds.clamp(1, Self::CYCLE.cpu_seconds as i64) as u64,
            ..Self::CYCLE
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            (1..=Self::CYCLE.cpu_seconds).contains(&self.cpu_seconds),
            "a sandbox may be given between 1 and {} cpu seconds",
            Self::CYCLE.cpu_seconds
        );
        ensure!(
            (128 * 1024 * 1024..=Self::CYCLE.address_space_bytes)
                .contains(&self.address_space_bytes),
            "a sandbox may be given between 128 MiB and 1 GiB of address space"
        );
        ensure!(
            self.file_size_bytes >= 4096 && self.file_size_bytes <= MAX_ARTIFACT_BYTES,
            "a sandbox may be given up to the artifact ceiling in file size"
        );
        ensure!(
            (16..=1024).contains(&self.open_files),
            "a sandbox needs between 16 and 1024 open files"
        );
        Ok(())
    }
}

/// The sandbox command line, as one function so a development job, a research cycle and an isolation probe
/// cannot be isolated differently. `taskset` is what makes "one vCPU" true rather than intended, `prlimit`
/// carries the resource ceilings and `bwrap` the mount, pid, network, user and cgroup namespaces.
///
/// Returned as a bare program and argument list, with no shell anywhere, so a caller can only run exactly
/// this line and a reviewer can read the same string the child receives.
pub fn sandbox_line(
    binary: &Path,
    output: &Path,
    limits: &Limits,
) -> Result<(String, Vec<String>)> {
    limits.validate()?;
    ensure!(
        cfg!(target_os = "linux"),
        "the research runner requires Linux isolation"
    );
    ensure!(binary.is_absolute(), "the runner must be given by path");
    ensure!(
        output.is_absolute(),
        "the work directory must be given by path"
    );
    let mut argv: Vec<String> = Vec::new();
    if let Some(core) = limits.core {
        // No `--` separator: util-linux `taskset` has none and would try to exec a program called `--`.
        // Nothing ambiguous can follow it, because every path on this line is absolute and fixed here.
        argv.extend(["-c".to_owned(), core.to_string()]);
    }
    argv.extend([
        "/usr/bin/prlimit".to_owned(),
        format!("--as={}", limits.address_space_bytes),
        format!("--cpu={}", limits.cpu_seconds),
        format!("--fsize={}", limits.file_size_bytes),
        format!("--nofile={}", limits.open_files),
        "--".to_owned(),
        "/usr/bin/bwrap".to_owned(),
        "--unshare-all".to_owned(),
        "--unshare-user".to_owned(),
        "--die-with-parent".to_owned(),
        "--new-session".to_owned(),
        "--disable-userns".to_owned(),
        "--cap-drop".to_owned(),
        "ALL".to_owned(),
        "--clearenv".to_owned(),
    ]);
    let program = if limits.core.is_some() {
        "/usr/bin/taskset"
    } else {
        "/usr/bin/prlimit"
    }
    .to_owned();
    for directory in ["/usr/lib", "/usr/lib64", "/lib", "/lib64"] {
        if Path::new(directory).exists() {
            argv.extend([
                "--ro-bind".to_owned(),
                directory.to_owned(),
                directory.to_owned(),
            ]);
        }
    }
    argv.extend([
        "--ro-bind".to_owned(),
        binary.to_string_lossy().to_string(),
        "/runner".to_owned(),
        "--bind".to_owned(),
        output.to_string_lossy().to_string(),
        "/out".to_owned(),
        "--proc".to_owned(),
        "/proc".to_owned(),
        "--dev".to_owned(),
        "/dev".to_owned(),
        "--tmpfs".to_owned(),
        "/tmp".to_owned(),
        "--setenv".to_owned(),
        "HOME".to_owned(),
        "/nonexistent".to_owned(),
        "--setenv".to_owned(),
        "TMPDIR".to_owned(),
        "/tmp".to_owned(),
        "--chdir".to_owned(),
        "/out".to_owned(),
        "--".to_owned(),
        "/runner".to_owned(),
    ]);
    Ok((program, argv))
}

/// [`sandbox_line`] as a child process: no inherited environment, nothing attached to its standard streams,
/// and killed with us rather than left running without a parent.
pub fn sandbox(binary: &Path, output: &Path, limits: &Limits) -> Result<Command> {
    let (program, argv) = sandbox_line(binary, output, limits)?;
    let mut command = Command::new(program);
    command
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .args(&argv);
    Ok(command)
}

pub fn load(path: &Path) -> Result<Artifact> {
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
    let mut command = match sandbox(&snapshot, output.path(), &Limits::DEVELOPMENT) {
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

    #[test]
    fn a_cycle_budget_becomes_a_sandbox_ceiling() {
        // Rounded up to the second the kernel counts in, and never past ten CPU-minutes.
        assert_eq!(Limits::for_cycle(1).cpu_seconds, 1);
        assert_eq!(Limits::for_cycle(1_001).cpu_seconds, 2);
        assert_eq!(Limits::for_cycle(60_000).cpu_seconds, 60);
        assert_eq!(
            Limits::for_cycle(9_000_000).cpu_seconds,
            Limits::CYCLE.cpu_seconds
        );
        assert_eq!(Limits::for_cycle(0).cpu_seconds, 1);
        assert_eq!(Limits::for_cycle(-5).cpu_seconds, 1);
        assert!(Limits::for_cycle(30_000).validate().is_ok());
    }

    #[test]
    fn ceilings_wider_than_the_quota_are_refused_before_a_child_sees_them() {
        assert!(Limits::DEVELOPMENT.validate().is_ok());
        assert!(Limits::CYCLE.validate().is_ok());
        for too_wide in [
            Limits {
                cpu_seconds: 601,
                ..Limits::CYCLE
            },
            Limits {
                cpu_seconds: 0,
                ..Limits::CYCLE
            },
            Limits {
                address_space_bytes: 2 * 1024 * 1024 * 1024,
                ..Limits::CYCLE
            },
            Limits {
                address_space_bytes: 1024,
                ..Limits::CYCLE
            },
            Limits {
                file_size_bytes: MAX_ARTIFACT_BYTES + 1,
                ..Limits::CYCLE
            },
            Limits {
                open_files: 2,
                ..Limits::CYCLE
            },
        ] {
            assert!(too_wide.validate().is_err(), "{too_wide:?}");
            assert!(sandbox(Path::new("/runner"), Path::new("/out"), &too_wide).is_err());
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_sandbox_line_is_the_one_the_probe_was_measured_in() {
        let (program, argv) = sandbox_line(
            Path::new("/snapshots/runner"),
            Path::new("/work"),
            &Limits::for_cycle(60_000),
        )
        .unwrap();
        let joined = argv.join(" ");
        // One core, ten CPU-minutes, one GiB, the artifact ceiling, and no inherited environment.
        assert_eq!(program, "/usr/bin/taskset");
        assert!(joined.starts_with("-c 0 /usr/bin/prlimit"));
        assert!(joined.contains("--cpu=60"), "{joined}");
        assert!(joined.contains(&format!("--as={}", 1024 * 1024 * 1024)));
        assert!(joined.contains(&format!("--fsize={MAX_ARTIFACT_BYTES}")));
        assert!(joined.contains("--nofile=64"));
        assert!(joined.contains("--unshare-all"));
        assert!(joined.contains("--unshare-user"));
        assert!(joined.contains("--cap-drop ALL"));
        assert!(joined.contains("--disable-userns"));
        assert!(joined.contains("--clearenv"));
        // The runner is mounted read-only; only its work directory is writable.
        assert!(joined.contains("--ro-bind /snapshots/runner /runner"));
        assert!(joined.contains("--bind /work /out"));
        assert!(!joined.contains("--dev-bind"));
        // Nothing of ours is passed down, and the child is killed if we are. The only variables the child
        // gets are the two inert ones pointing inside the sandbox.
        assert_eq!(argv.iter().filter(|arg| *arg == "--setenv").count(), 2);
        assert!(joined.contains("--setenv HOME /nonexistent"));
        assert!(joined.contains("--setenv TMPDIR /tmp"));
        assert!(joined.contains("--die-with-parent"));
        // An unpinned ceiling — no research worker asks for one, but the line must stay honest about it.
        let (unpinned, _) = sandbox_line(
            Path::new("/runner"),
            Path::new("/out"),
            &Limits {
                core: None,
                ..Limits::DEVELOPMENT
            },
        )
        .unwrap();
        assert_eq!(unpinned, "/usr/bin/prlimit");
        // Relative paths cannot name a snapshot a reviewer ever checked.
        assert!(
            sandbox_line(
                Path::new("runner"),
                Path::new("/work"),
                &Limits::DEVELOPMENT
            )
            .is_err()
        );
        assert!(
            sandbox_line(
                Path::new("/runner"),
                Path::new("work"),
                &Limits::DEVELOPMENT
            )
            .is_err()
        );
    }

    #[tokio::test]
    #[ignore = "requires Linux user namespaces, bubblewrap and prlimit"]
    async fn sandbox_blocks_host_network_files_and_inherited_environment() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let output = tempfile::tempdir().unwrap();
        let executable = std::env::current_exe().unwrap();
        let mut command = sandbox(&executable, output.path(), &Limits::DEVELOPMENT).unwrap();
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
