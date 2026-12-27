// SPDX-License-Identifier: AGPL-3.0-only

use anyhow::{Context, Result, anyhow, bail, ensure};
use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use clap::{Args, Parser, Subcommand};
use serde_json::{Value, json};
use std::fs::File;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tandem_manifest::SigningKey;
use tandem_manifest::sign::TrustedKey;
use tandem_research::holdout::{self, Dimension, Draft, Member, Provenance, SourceKind};
use tandem_research::{Artifact, Limits, PROBE_CANARY, PROBE_HOST_PATHS, run};

const MAX_ARTIFACT_BYTES: u64 = 16 * 1024 * 1024;
/// A dataset list is digests and group keys, so even the largest legal one is text a laptop can read.
const MAX_MEMBERS_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Parser)]
#[command(
    about = "Local synthetic experiments; no participant data, provider calls or policy deployment."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Model {
    /// Write a made-up labelled dataset to try the pipeline with.
    Synthetic {
        out: PathBuf,
        #[arg(long, default_value_t = 1)]
        seed: u64,
        #[arg(long, default_value_t = 40)]
        builders: u32,
        #[arg(long, default_value_t = 3)]
        days: u32,
        /// Put more of one kind of stretch in every day: conversation, hands-on, reading, away, unrelated,
        /// unattended or retry.
        #[arg(long)]
        focus: Option<tandem_research::synthetic::Family>,
        #[arg(long, default_value_t = 60)]
        focus_percent: u8,
        /// Also record editor spans for the agent-only cohort, preserving the original cohort names.
        #[arg(long)]
        editor_spans: bool,
    },
    /// Make a signing key and the trust file that accepts it. The seed stays with you.
    Keygen { out: PathBuf },
    /// Calibrate a trained tree, score it on held-out builders and write a signed bundle.
    Package {
        #[arg(long)]
        rows: PathBuf,
        #[arg(long)]
        tree: PathBuf,
        /// The trainer's own predictions. Nothing is signed unless the runtime reproduces them.
        #[arg(long)]
        parity: PathBuf,
        #[arg(long)]
        key: PathBuf,
        /// An empty or new folder for the bundle.
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        name: String,
        /// Also allow the model to be used for the delegation experiment.
        #[arg(long)]
        delegation: bool,
        #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u32).range(1..=365))]
        expires_days: u32,
        /// Where to write the evaluation report, outside the bundle.
        #[arg(long)]
        report: PathBuf,
    },
    /// Load a bundle exactly as a server would.
    Verify {
        bundle: PathBuf,
        #[arg(long)]
        trust: PathBuf,
    },
}

#[derive(Subcommand)]
enum Command {
    /// Build, sign and check experimental model bundles.
    #[command(subcommand)]
    Model(Model),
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
    /// Report what the sandbox around this process actually enforces. The research worker runs this before it
    /// measures anything, and treats an answer it cannot check as no answer at all.
    Probe {
        /// A value only this run knows. A report without it is a file left behind by an earlier probe.
        #[arg(long)]
        nonce: String,
        /// A port the worker is listening on. Reaching it means the sandbox did not block the network.
        #[arg(long)]
        port: u16,
        #[arg(long)]
        output: PathBuf,
    },
    /// The holdout validator's own tools: plan a split, sign it, and check what someone else signed.
    /// None of these touch a database, because the validator's job is to decide membership before the
    /// registration exists, and a tool that needed the developer's database would not be independent.
    #[command(subcommand)]
    Holdout(Holdout),
}

#[derive(Subcommand)]
enum Holdout {
    /// Print the split a members file would freeze into, and the digest its manifest signs.
    Plan {
        #[command(flatten)]
        dataset: Dataset,
    },
    /// Write the signed manifest. This is the step where the validator's word becomes the record.
    Sign {
        #[command(flatten)]
        dataset: Dataset,
        /// File holding the validator's 32-byte Ed25519 seed as hex. Never printed, never stored by us.
        #[arg(long)]
        key: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
    /// Check a manifest: that a key you trust signed it, and that it says what the members file says.
    Verify {
        manifest: PathBuf,
        /// The same members file the manifest was planned from.
        #[arg(long)]
        members: PathBuf,
        /// JSON array of trusted keys, in the shape the registry holds them.
        #[arg(long, conflicts_with_all = ["key"])]
        trust: Option<PathBuf>,
        /// A public key to trust, as hex. Repeatable.
        #[arg(long)]
        key: Vec<String>,
    },
    /// Print the public half of a key file, so a validator can check which key they are handing over.
    Public {
        #[arg(long)]
        key: PathBuf,
    },
}

#[derive(Args)]
struct Dataset {
    /// Members as JSONL, or as one JSON array: digests and group keys, never trace content.
    #[arg(long)]
    members: PathBuf,
    #[arg(long)]
    name: String,
    #[arg(long, default_value_t = 1)]
    version: i32,
    #[arg(long, value_parser = ["development", "regression", "validation", "release"])]
    purpose: String,
    #[arg(long, value_parser = ["participant", "project", "source_family", "generator_family", "time", "single_use"])]
    dimension: String,
    #[arg(long, default_value_t = 1)]
    budget: i32,
    /// When the dataset stops being usable, as an RFC 3339 date or datetime.
    #[arg(long)]
    expires: String,
    #[arg(long)]
    generator_version: String,
    /// The seed range the generator was run over, as LOW:HIGH.
    #[arg(long)]
    seeds: String,
    #[arg(long)]
    source: String,
}

/// The fields a dataset row may hold. Anything else is a typo that would otherwise become a missing key.
const MEMBER_FIELDS: &[&str] = &[
    "trace_digest",
    "participant_key",
    "project_key",
    "source_family",
    "generator_family",
    "derived_from",
    "occurred_at_ms",
];

fn read_text(path: &Path, limit: u64) -> Result<String> {
    let mut bytes = Vec::new();
    File::open(path)
        .with_context(|| format!("cannot read {}", path.display()))?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= limit,
        "{} is larger than {limit} bytes",
        path.display()
    );
    String::from_utf8(bytes).with_context(|| format!("{} is not text", path.display()))
}

fn unhex(text: &str) -> Result<Vec<u8>> {
    let bytes = text.as_bytes();
    ensure!(
        bytes.len() % 2 == 0 && bytes.len() == 64,
        "a validator seed is 32 bytes, written as 64 hex characters"
    );
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks(2) {
        let hi = (pair[0] as char)
            .to_digit(16)
            .ok_or_else(|| anyhow!("not hex"))?;
        let lo = (pair[1] as char)
            .to_digit(16)
            .ok_or_else(|| anyhow!("not hex"))?;
        out.push((hi * 16 + lo) as u8);
    }
    Ok(out)
}

fn secret(path: &Path) -> Result<SigningKey> {
    let text = read_text(path, 4096)?;
    let seed = unhex(text.trim())?;
    SigningKey::from_slice(&seed).ok_or_else(|| anyhow!("{} holds no usable key", path.display()))
}

fn read_members(path: &Path) -> Result<Vec<Member>> {
    let text = read_text(path, MAX_MEMBERS_BYTES)?;
    let values: Vec<(usize, Value)> = if text.trim_start().starts_with('[') {
        serde_json::from_str::<Vec<Value>>(&text)?
            .into_iter()
            .enumerate()
            .map(|(n, v)| (n + 1, v))
            .collect()
    } else {
        text.lines()
            .enumerate()
            .filter(|(_, line)| !line.trim().is_empty())
            .map(|(n, line)| Ok((n + 1, serde_json::from_str(line)?)))
            .collect::<Result<_>>()?
    };
    values
        .into_iter()
        .map(|(line, value)| member(line, &value))
        .collect()
}

fn member(line: usize, value: &Value) -> Result<Member> {
    let object = value
        .as_object()
        .ok_or_else(|| anyhow!("member on line {line} is not an object"))?;
    for key in object.keys() {
        ensure!(
            MEMBER_FIELDS.contains(&key.as_str()),
            "member on line {line} has a field {key} that a dataset row does not have"
        );
    }
    let present = |name: &str| object.get(name).filter(|v| !v.is_null());
    let text = |name: &str| -> Result<Option<String>> {
        match present(name) {
            None => Ok(None),
            Some(Value::String(value)) => Ok(Some(value.clone())),
            Some(_) => bail!("member on line {line}: {name} must be a string or null"),
        }
    };
    let source_family = match present("source_family") {
        None => Ok(None),
        Some(Value::String(value)) => {
            serde_json::from_value::<SourceKind>(Value::String(value.clone()))
                .map(Some)
                .map_err(|_| anyhow!("member on line {line}: unknown source family {value}"))
        }
        Some(_) => bail!("member on line {line}: source_family must be a string or null"),
    }?;
    let occurred_at_ms = present("occurred_at_ms")
        .and_then(Value::as_i64)
        .ok_or_else(|| anyhow!("member on line {line} has no occurred_at_ms"))?;
    Ok(Member {
        trace_digest: text("trace_digest")?
            .ok_or_else(|| anyhow!("member on line {line} has no trace_digest"))?,
        participant_key: text("participant_key")?,
        project_key: text("project_key")?,
        source_family,
        generator_family: text("generator_family")?,
        derived_from: text("derived_from")?,
        occurred_at_ms,
    })
}

fn instant(text: &str) -> Result<i64> {
    let text = text.trim();
    if let Ok(at) = DateTime::parse_from_rfc3339(text) {
        return Ok(at.timestamp_millis());
    }
    if let Ok(at) = text.parse::<DateTime<Utc>>() {
        return Ok(at.timestamp_millis());
    }
    // A validator picks a day, not a second. A bare date expires at the start of that day, so a dataset is
    // never usable for part of the day it says it stops being usable.
    if let Ok(day) = text.parse::<NaiveDate>() {
        return Ok(Utc
            .from_utc_datetime(&day.and_hms_opt(0, 0, 0).unwrap())
            .timestamp_millis());
    }
    Err(anyhow!("not an RFC 3339 date or datetime: {text}"))
}

fn provenance(body: &Value) -> Result<Provenance> {
    let object = body
        .as_object()
        .ok_or_else(|| anyhow!("the manifest's provenance is not an object"))?;
    let range = object
        .get("seed_range")
        .and_then(Value::as_array)
        .filter(|r| r.len() == 2)
        .ok_or_else(|| anyhow!("the manifest declares no seed range"))?;
    Ok(Provenance {
        generator_version: object
            .get("generator_version")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("the manifest declares no generator version"))?
            .to_owned(),
        seed_low: range[0]
            .as_i64()
            .ok_or_else(|| anyhow!("seed range must be integers"))?,
        seed_high: range[1]
            .as_i64()
            .ok_or_else(|| anyhow!("seed range must be integers"))?,
        source: object
            .get("source")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("the manifest declares no source"))?
            .to_owned(),
        created_at_ms: object
            .get("created_at_ms")
            .and_then(Value::as_i64)
            .ok_or_else(|| anyhow!("the manifest declares no creation time"))?,
    })
}

impl Dataset {
    fn draft(&self) -> Result<Draft> {
        let (low, high) = self
            .seeds
            .split_once(':')
            .ok_or_else(|| anyhow!("--seeds is LOW:HIGH"))?;
        let dataset = Draft {
            id: uuid::Uuid::new_v4(),
            name: self.name.clone(),
            version: self.version,
            purpose: serde_json::from_value(json!(self.purpose.clone()))?,
            dimension: serde_json::from_value(json!(self.dimension.clone()))?,
            members: read_members(&self.members)?,
            access_budget: self.budget,
            expires_at_ms: instant(&self.expires)?,
            provenance: Provenance {
                generator_version: self.generator_version.clone(),
                seed_low: low.trim().parse()?,
                seed_high: high.trim().parse()?,
                source: self.source.clone(),
                created_at_ms: Utc::now().timestamp_millis(),
            },
        };
        dataset.checked()?;
        Ok(dataset)
    }
}

/// How many groups a split holds, which is the number a validator checks before anything else: one person in
/// two splits is the failure this whole module exists to prevent.
fn summary(dataset: &Draft) -> Result<Value> {
    let groups = dataset
        .members
        .iter()
        .filter_map(|member| member.group(dataset.dimension))
        .collect::<std::collections::BTreeSet<_>>();
    Ok(json!({
        "name": dataset.name,
        "version": dataset.version,
        "purpose": dataset.purpose.as_str(),
        "dimension": dataset.dimension.as_str(),
        "members": dataset.members.len(),
        "groups": groups.len(),
        "splits": dataset.splits()?,
        "membership_digest": dataset.membership_digest()?,
        "access_budget": dataset.access_budget,
        "expires_at_ms": dataset.expires_at_ms,
        "expired": dataset.expires_at_ms <= Utc::now().timestamp_millis(),
    }))
}

/// The draft a manifest claims to be, rebuilt from the members file rather than trusted from the body. The
/// body supplies only the questions; the rows supply the answers.
fn claimed(body: &Value, rows: Vec<Member>) -> Result<Draft> {
    let dimension: Dimension = serde_json::from_value(
        body.get("split_dimension")
            .cloned()
            .ok_or_else(|| anyhow!("the manifest names no split dimension"))?,
    )
    .map_err(|_| anyhow!("the manifest names a dimension nobody knows"))?;
    Ok(Draft {
        id: uuid::Uuid::nil(),
        name: text_of(body, "name")?,
        version: body
            .get("version")
            .and_then(Value::as_i64)
            .map(|v| v as i32)
            .ok_or_else(|| anyhow!("the manifest declares no version"))?,
        purpose: serde_json::from_value(
            body.get("purpose")
                .cloned()
                .ok_or_else(|| anyhow!("the manifest declares no purpose"))?,
        )
        .map_err(|_| anyhow!("the manifest declares a purpose nobody knows"))?,
        dimension,
        members: rows,
        access_budget: body
            .get("access_budget")
            .and_then(Value::as_i64)
            .map(|v| v as i32)
            .ok_or_else(|| anyhow!("the manifest declares no access budget"))?,
        expires_at_ms: body
            .get("expires_at_ms")
            .and_then(Value::as_i64)
            .ok_or_else(|| anyhow!("the manifest declares no expiry"))?,
        provenance: provenance(body.get("provenance").unwrap_or(&Value::Null))?,
    })
}

fn text_of(body: &Value, key: &str) -> Result<String> {
    Ok(body
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("the manifest has no {key}"))?
        .to_owned())
}

fn trusted_store(trust: Option<&Path>, keys: &[String]) -> Result<tandem_manifest::TrustStore> {
    let mut store = match trust {
        Some(path) => {
            let listed =
                serde_json::from_str::<Vec<TrustedKey>>(&read_text(path, MAX_ARTIFACT_BYTES)?)?;
            tandem_manifest::TrustStore::from_keys(listed).map_err(anyhow::Error::from)?
        }
        None => tandem_manifest::TrustStore::empty(),
    };
    if keys.is_empty() && trust.is_none() {
        bail!("nothing is trusted: pass --trust or at least one --key");
    }
    for key in keys {
        let key =
            tandem_manifest::VerifyingKey::from_hex(key.trim()).map_err(anyhow::Error::from)?;
        store
            .add(&key, "given on the command line", 0, None)
            .map_err(anyhow::Error::from)?;
    }
    Ok(store)
}

/// The body of a dataset manifest, from a signature a trusted key made at this instant. The domain is checked
/// first and by name: a release manifest signed by the same key is still not a dataset manifest.
fn dataset_body(
    signed: &tandem_manifest::Signed,
    store: &tandem_manifest::TrustStore,
    at_ms: i64,
) -> Result<Value> {
    ensure!(
        signed.domain == holdout::MANIFEST_DOMAIN.0,
        "this is a {} manifest, not a dataset manifest",
        signed.domain
    );
    Ok(signed.verify(store, at_ms).map_err(anyhow::Error::from)?)
}

/// The manifest's own claims, measured again from the rows: its digest, its split counts, its member count.
/// A signature proves who signed what bytes; this proves the bytes still say what the members say, which is
/// the one thing a developer with the rows could quietly change.
fn checked_against(body: &Value, rows: Vec<Member>) -> Result<Value> {
    let dataset = claimed(body, rows)?;
    let said = summary(&dataset)?;
    ensure!(
        said["membership_digest"] == body["membership_digest"],
        "these members are not the ones this manifest signed: the split moved"
    );
    ensure!(
        said["splits"] == body["splits"],
        "the manifest's split counts are not what these members plan"
    );
    ensure!(
        said["members"] == body["member_count"],
        "the manifest counts {} members and the file holds {}",
        body["member_count"],
        said["members"]
    );
    Ok(said)
}

/// The soft limit filed under `label` in a `/proc/self/limits` body, or `None` where it reads `unlimited`.
fn soft_limit(text: &str, label: &str) -> Result<Option<u64>> {
    for line in text.lines() {
        let Some(rest) = line.strip_prefix(label) else {
            continue;
        };
        let value = rest
            .split_whitespace()
            .next()
            .ok_or_else(|| anyhow!("the {label} line carries no limit"))?;
        return Ok(match value {
            "unlimited" | "infinity" => None,
            other => Some(
                other
                    .parse::<u64>()
                    .with_context(|| format!("{label} is not a number: {other}"))?,
            ),
        });
    }
    Err(anyhow!("nothing in the process limits is labeled {label}"))
}

/// How many cpus a list like `0`, `0-3` or `0,2,5-7` allows. One is what a pinned research worker asks for.
fn cpu_count(list: &str) -> Result<u64> {
    let mut total = 0_u64;
    let mut named = 0_usize;
    for part in list.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (low, high) = match part.split_once('-') {
            Some((low, high)) => (low, high),
            None => (part, part),
        };
        let low: u64 = low.parse().map_err(|_| anyhow!("not a cpu list: {list}"))?;
        let high: u64 = high
            .parse()
            .map_err(|_| anyhow!("not a cpu list: {list}"))?;
        ensure!(high >= low, "not a cpu list: {list}");
        total += high - low + 1;
        named += 1;
    }
    ensure!(named > 0, "not a cpu list: {list}");
    Ok(total)
}

/// What this process may actually do, as the sandbox left it. Every field is read back from the kernel rather
/// than repeated from the request. The worker adds the one check a child cannot make about itself: that this
/// report landed in the directory the sandbox mounted for it, with the nonce only that run knew.
fn probe(nonce: &str, port: u16) -> Result<Value> {
    ensure!(
        nonce.len() == 64 && nonce.bytes().all(|b| b.is_ascii_hexdigit()),
        "a probe nonce is 64 hex characters"
    );
    let address = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
    let reachable = TcpStream::connect_timeout(&address, Duration::from_millis(500)).is_ok();
    let status =
        std::fs::read_to_string("/proc/self/status").context("cannot read /proc/self/status")?;
    let allowed = status
        .lines()
        .find_map(|line| line.strip_prefix("Cpus_allowed_list:"))
        .ok_or_else(|| anyhow!("no cpu allowance in /proc/self/status"))?;
    let limits =
        std::fs::read_to_string("/proc/self/limits").context("cannot read /proc/self/limits")?;
    Ok(json!({
        "probe_version": 1,
        "nonce": nonce,
        "network_blocked": !reachable,
        "environment_hidden": std::env::var_os(PROBE_CANARY).is_none(),
        "host_paths_hidden": PROBE_HOST_PATHS
            .iter()
            .all(|path| !Path::new(path).exists()),
        "allowed_cpus": cpu_count(allowed.trim())?,
        "address_space_bytes": soft_limit(&limits, "Max address space")?,
        "cpu_seconds": soft_limit(&limits, "Max cpu time")?,
        "file_size_bytes": soft_limit(&limits, "Max file size")?,
        "open_files": soft_limit(&limits, "Max open files")?,
    }))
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

fn model(command: Model) -> Result<()> {
    match command {
        Model::Synthetic {
            out,
            seed,
            builders,
            days,
            focus,
            focus_percent,
            editor_spans,
        } => {
            let focus = focus.map(|family| tandem_research::synthetic::Focus {
                family,
                percent: focus_percent,
            });
            let dataset = tandem_research::synthetic::write_with_coverage(
                &out,
                seed,
                builders,
                days,
                focus,
                editor_spans,
            )?;
            println!(
                "{}: {} synthetic sessions in {}",
                dataset.name,
                dataset.sessions.len(),
                out.display()
            );
        }
        Model::Keygen { out } => {
            use sha2::{Digest as _, Sha256};
            std::fs::create_dir_all(&out)?;
            let mut hash = Sha256::new();
            hash.update(uuid::Uuid::new_v4().as_bytes());
            hash.update(uuid::Uuid::new_v4().as_bytes());
            let seed: [u8; 32] = hash.finalize().into();
            let key = SigningKey::from_bytes(&seed);
            let hex: String = seed.iter().map(|b| format!("{b:02x}")).collect();
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            std::io::Write::write_all(
                &mut options.open(out.join("signing.seed"))?,
                hex.as_bytes(),
            )?;
            let trust = [tandem_manifest::sign::TrustedKey {
                key_id: key.key_id(),
                public_key: key.verifying_key().to_hex(),
                label: "model signing".into(),
                valid_from_ms: 0,
                valid_until_ms: None,
                revoked_at_ms: None,
                replaced_by: None,
            }];
            std::fs::write(out.join("trust.json"), serde_json::to_vec_pretty(&trust)?)?;
            println!("key id {}", key.key_id());
        }
        Model::Package {
            rows,
            tree,
            parity,
            key,
            out,
            name,
            delegation,
            expires_days,
            report,
        } => {
            use tandem_research::bundle::Mode;
            let (header, rows) = tandem_research::dataset::read_rows(&rows)?;
            let now = Utc::now().timestamp_millis();
            let mut modes = vec![Mode::Strict];
            if delegation {
                modes.push(Mode::DelegationInclusive);
            }
            let tree = std::fs::read(&tree)?;
            let cases: Vec<tandem_research::release_model::Parity> =
                serde_json::from_slice(&std::fs::read(&parity)?)?;
            let agreed = tandem_research::release_model::check_parity(&header, &tree, &cases)?;
            println!("runtime matches the trainer on {agreed} cases");
            let scored = tandem_research::release_model::package(
                &out,
                &header,
                &rows,
                &tree,
                &tandem_research::release_model::Release {
                    name: &name,
                    modes,
                    expires_at_ms: now + i64::from(expires_days) * 86_400_000,
                    created_at_ms: now,
                },
                &secret(&key)?,
            )?;
            save(&report, &scored)?;
            println!("{}", serde_json::to_string_pretty(&scored)?);
        }
        Model::Verify { bundle, trust } => {
            let loaded = tandem_research::bundle::load(
                &bundle,
                &trusted_store(Some(&trust), &[])?,
                Utc::now().timestamp_millis(),
            )?;
            println!(
                "{} {} synthetic={}",
                loaded.name,
                loaded.manifest_digest,
                loaded.synthetic()
            );
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Model(command) => model(command)?,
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
        Command::Probe {
            nonce,
            port,
            output,
        } => {
            let report = probe(&nonce, port)?;
            save(&output, &report)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Command::Holdout(command) => match command {
            Holdout::Plan { dataset } => {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&summary(&dataset.draft()?)?)?
                );
            }
            Holdout::Sign {
                dataset,
                key,
                output,
            } => {
                let draft = dataset.draft()?;
                // What the validator is about to bind gets shown first: a person appearing in two splits is
                // caught here, by the person whose word becomes the record.
                println!("{}", serde_json::to_string_pretty(&summary(&draft)?)?);
                let signed = draft.sign(&secret(&key)?)?;
                save(&output, &signed)?;
                println!(
                    "{} signed by key {}",
                    signed.body["membership_digest"]
                        .as_str()
                        .unwrap_or("nothing"),
                    signed.key_id
                );
                println!(
                    "The key stays with you; only this file and the members list go to the developer."
                );
            }
            Holdout::Verify {
                manifest,
                members,
                trust,
                key,
            } => {
                let signed: tandem_manifest::Signed =
                    serde_json::from_str(&read_text(&manifest, MAX_ARTIFACT_BYTES)?)?;
                let body = dataset_body(
                    &signed,
                    &trusted_store(trust.as_deref(), &key)?,
                    Utc::now().timestamp_millis(),
                )?;
                let said = checked_against(&body, read_members(&members)?)?;
                println!("{}", serde_json::to_string_pretty(&said)?);
                if said["expired"] == Value::Bool(true) {
                    println!(
                        "This dataset is past its expiry, so nothing may be measured against it any more."
                    );
                }
            }
            Holdout::Public { key } => {
                let key = secret(&key)?;
                println!("key id  {}", key.key_id());
                println!("public  {}", key.verifying_key().to_hex());
            }
        },
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tandem_manifest::{Domain, Signed};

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

    fn hex64(which: char) -> String {
        which.to_string().repeat(64)
    }

    /// A members row: a fingerprint and group keys, which is all a validator is allowed to hold.
    fn row(trace: char, person: char, at: i64) -> String {
        json!({
            "trace_digest": format!("sha256:{}", hex64(trace)),
            "participant_key": format!("sha256:{}", hex64(person)),
            "project_key": format!("sha256:{}", hex64('0')),
            "source_family": "synthetic",
            "occurred_at_ms": at,
        })
        .to_string()
    }

    fn rows() -> Vec<String> {
        let traces = ['1', '2', '3', '4', '5', '6', '7', '8'];
        let people = ['a', 'b', 'c', 'd', 'e', 'f', '9', '8'];
        traces
            .iter()
            .zip(people)
            .enumerate()
            .map(|(index, (trace, person))| {
                row(*trace, person, 1_795_903_200_000 + index as i64 * 60_000)
            })
            .collect()
    }

    fn members(dir: &Path, name: &str, text: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        path
    }

    fn jsonl(dir: &Path, name: &str, list: &[String]) -> PathBuf {
        members(dir, name, &format!("{}\n", list.join("\n")))
    }

    fn dataset(members: PathBuf) -> Dataset {
        Dataset {
            members,
            name: "phase-c-holdout".into(),
            version: 1,
            purpose: "validation".into(),
            dimension: "participant".into(),
            budget: 2,
            expires: "2099-01-01".into(),
            generator_version: "1".into(),
            seeds: "0:999".into(),
            source: "synthetic".into(),
        }
    }

    fn validator() -> SigningKey {
        SigningKey::from_bytes(&[7u8; 32])
    }

    fn trusting(key: &SigningKey) -> tandem_manifest::TrustStore {
        let mut store = tandem_manifest::TrustStore::empty();
        store
            .add(&key.verifying_key(), "the validator", 0, None)
            .unwrap();
        store
    }

    #[test]
    fn the_process_reports_the_limits_it_was_given_rather_than_the_ones_it_was_asked_for() {
        let text = "Limit                     Soft Limit           Hard Limit           Units\n\
                    Max cpu time              unlimited            unlimited            seconds\n\
                    Max file size             16777216             16777216             bytes\n\
                    Max open files            64                   1048576                files\n\
                    Max address space         536870912            unlimited            bytes\n";
        assert_eq!(soft_limit(text, "Max cpu time").unwrap(), None);
        assert_eq!(soft_limit(text, "Max file size").unwrap(), Some(16_777_216));
        assert_eq!(soft_limit(text, "Max open files").unwrap(), Some(64));
        assert_eq!(
            soft_limit(text, "Max address space").unwrap(),
            Some(536_870_912)
        );
        // A label that is not there, and a limit that is not a number, are both errors rather than None.
        assert!(soft_limit(text, "Max stack size").is_err());
        assert!(soft_limit("Max cpu time   nonsense", "Max cpu time").is_err());
        assert!(soft_limit("Max cpu time", "Max cpu time").is_err());
    }

    #[test]
    fn one_allowed_cpu_is_what_a_pinned_cycle_looks_like() {
        assert_eq!(cpu_count("0").unwrap(), 1);
        assert_eq!(cpu_count("0-3").unwrap(), 4);
        assert_eq!(cpu_count("0,2,5-7").unwrap(), 5);
        assert_eq!(cpu_count(" 3 ").unwrap(), 1);
        for bad in ["", ",", "3-1", "a", "0-", "-1", "0-1-2"] {
            assert!(cpu_count(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_members_file_holds_rows_and_only_the_fields_a_row_has() {
        let dir = tempfile::tempdir().unwrap();
        let list = rows();
        let line = jsonl(dir.path(), "members.jsonl", &list);
        let parsed = read_members(&line).unwrap();
        assert_eq!(parsed.len(), 8);
        assert_eq!(parsed[0].source_family, Some(SourceKind::Synthetic));

        // The same rows as one JSON array are the same members.
        let array = members(dir.path(), "members.json", &format!("[{}]", list.join(",")));
        assert_eq!(read_members(&array).unwrap(), parsed);

        // A field a dataset row does not have is a typo, and a typo here is a key nobody will find later.
        for broken in [
            format!(
                r#"{{"trace_digest":"sha256:{}","trace_content":"edit 4h","occurred_at_ms":1}}"#,
                hex64('1')
            ),
            format!(r#"{{"trace_digest":"sha256:{}"}}"#, hex64('2')),
            format!(
                r#"{{"trace_digest":"sha256:{}","occurred_at_ms":1,"source_family":"by_hand"}}"#,
                hex64('3')
            ),
            format!(
                r#"{{"trace_digest":"sha256:{}","occurred_at_ms":"yesterday"}}"#,
                hex64('4')
            ),
            "not json at all".to_owned(),
        ] {
            let path = members(dir.path(), "bad.jsonl", &format!("{broken}\n"));
            assert!(read_members(&path).is_err(), "{broken}");
        }

        // Blank lines and a file with no trailing newline are still one row per member.
        let untidy = members(
            dir.path(),
            "untidy.jsonl",
            &format!("\n{}\n\n{}", list[0], list[1]),
        );
        assert_eq!(read_members(&untidy).unwrap().len(), 2);
    }

    #[test]
    fn the_split_belongs_to_the_members_and_not_to_the_order_they_were_listed_in() {
        let dir = tempfile::tempdir().unwrap();
        let list = rows();
        let planned = summary(
            &dataset(jsonl(dir.path(), "a.jsonl", &list))
                .draft()
                .unwrap(),
        )
        .unwrap();
        let mut shuffled = list.clone();
        shuffled.reverse();
        let again = summary(
            &dataset(jsonl(dir.path(), "b.jsonl", &shuffled))
                .draft()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(planned["membership_digest"], again["membership_digest"]);
        assert_eq!(planned["splits"], again["splits"]);
        assert_eq!(planned["groups"], json!(8));
        assert_eq!(planned["members"], json!(8));
        // Eight groups spread over four splits, so the holdout is a holdout at this size.
        let splits = planned["splits"].as_object().unwrap();
        assert_eq!(splits.len(), 4);
        for split in ["development", "validation", "regression", "release"] {
            assert!(
                splits
                    .get(split)
                    .is_some_and(|v| v.as_i64().unwrap_or_default() > 0),
                "{split}"
            );
        }

        // One member moved to another person is a different dataset, and says so.
        let mut moved = list.clone();
        moved[3] = row('4', 'b', 1_795_903_200_000 + 3 * 60_000);
        let other = summary(
            &dataset(jsonl(dir.path(), "c.jsonl", &moved))
                .draft()
                .unwrap(),
        )
        .unwrap();
        assert_ne!(planned["membership_digest"], other["membership_digest"]);
    }

    #[test]
    fn a_signed_manifest_is_measured_against_the_rows_it_claims() {
        let dir = tempfile::tempdir().unwrap();
        let list = rows();
        let path = jsonl(dir.path(), "members.jsonl", &list);
        let key = validator();
        let signed = dataset(path.clone()).draft().unwrap().sign(&key).unwrap();
        assert_eq!(signed.domain, holdout::MANIFEST_DOMAIN.0);
        assert_eq!(signed.key_id, String::from(key.key_id()));

        let body = dataset_body(&signed, &trusting(&key), Utc::now().timestamp_millis()).unwrap();
        let said = checked_against(&body, read_members(&path).unwrap()).unwrap();
        assert_eq!(said["membership_digest"], body["membership_digest"]);
        assert_eq!(said["splits"], body["splits"]);
        assert_eq!(said["members"], body["member_count"]);

        // A key the validator did not hand over proves nothing.
        let unrelated = SigningKey::from_bytes(&[9u8; 32]);
        assert!(
            dataset_body(
                &signed,
                &trusting(&unrelated),
                Utc::now().timestamp_millis()
            )
            .is_err()
        );

        // Editing the file after signing is caught, in both directions.
        let mut dropped = list.clone();
        dropped.pop();
        assert!(
            checked_against(
                &body,
                read_members(&jsonl(dir.path(), "short.jsonl", &dropped)).unwrap()
            )
            .is_err()
        );
        let mut moved = list.clone();
        moved[3] = row('4', 'b', 1_795_903_200_000 + 3 * 60_000);
        let err = checked_against(
            &body,
            read_members(&jsonl(dir.path(), "moved.jsonl", &moved)).unwrap(),
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("split moved"), "{err}");
        let longer = {
            let mut extra = list.clone();
            extra.push(row('9', 'a', 1_795_903_200_000));
            extra
        };
        assert!(
            checked_against(
                &body,
                read_members(&jsonl(dir.path(), "long.jsonl", &longer)).unwrap()
            )
            .is_err()
        );
    }

    #[test]
    fn a_manifest_signed_in_another_domain_is_not_a_dataset_even_from_the_same_key() {
        let key = validator();
        let store = trusting(&key);
        let now = Utc::now().timestamp_millis();
        let release = Signed::sign_in_domain(
            &Domain::RELEASE,
            &json!({"version": "1", "estimator": "strict"}),
            &key,
        )
        .unwrap();
        let err = dataset_body(&release, &store, now).unwrap_err().to_string();
        assert!(err.contains("not a dataset manifest"), "{err}");

        // A tampered dataset manifest keeps its domain and loses its signature.
        let dir = tempfile::tempdir().unwrap();
        let signed = dataset(jsonl(dir.path(), "m.jsonl", &rows()))
            .draft()
            .unwrap()
            .sign(&key)
            .unwrap();
        let mut tampered = signed.clone();
        tampered.body["member_count"] = json!(999);
        assert!(dataset_body(&tampered, &store, now).is_err());
        assert_eq!(
            dataset_body(&signed, &store, now).unwrap()["member_count"],
            json!(8)
        );
    }

    #[test]
    fn a_release_dataset_offering_more_than_one_use_is_refused_before_it_is_signed() {
        let dir = tempfile::tempdir().unwrap();
        let path = jsonl(dir.path(), "m.jsonl", &rows());
        let mut once = dataset(path.clone());
        once.purpose = "release".into();
        once.budget = 1;
        assert!(once.draft().is_ok());
        once.budget = 2;
        let err = once.draft().unwrap_err().to_string();
        assert!(err.contains("at most once"), "{err}");

        // The dimension has to be knowable for every member, or the split is a guess.
        let mut no_person = dataset(path.clone());
        no_person.dimension = "participant".into();
        let loose = members(
            dir.path(),
            "loose.jsonl",
            &format!(
                "{{\"trace_digest\":\"sha256:{}\",\"occurred_at_ms\":1}}\n",
                hex64('1')
            ),
        );
        no_person.members = loose;
        let err = no_person.draft().unwrap_err().to_string();
        assert!(err.contains("needs a key on every member"), "{err}");

        // An inverted seed range is a provenance lie, caught here rather than at registration.
        let mut inverted = dataset(path);
        inverted.seeds = "999:0".into();
        let err = inverted.draft().unwrap_err().to_string();
        assert!(err.contains("seed range is inverted"), "{err}");
    }

    #[test]
    fn an_expired_dataset_says_so_instead_of_beating_its_own_deadline() {
        let dir = tempfile::tempdir().unwrap();
        let path = jsonl(dir.path(), "m.jsonl", &rows());
        let mut stale = dataset(path.clone());
        stale.expires = "2001-01-01".into();
        assert_eq!(
            summary(&stale.draft().unwrap()).unwrap()["expired"],
            Value::Bool(true)
        );
        assert_eq!(
            summary(&dataset(path).draft().unwrap()).unwrap()["expired"],
            Value::Bool(false)
        );
        assert!(instant("not a day").is_err());
    }

    #[test]
    fn a_bare_date_expires_at_the_start_of_the_day_it_names() {
        assert_eq!(
            instant("2099-01-01").unwrap(),
            instant("2099-01-01T00:00:00Z").unwrap()
        );
        assert_eq!(
            instant("2099-01-02T02:00:00+02:00").unwrap(),
            instant("2099-01-02T00:00:00Z").unwrap()
        );
        assert!(instant("  ").is_err());
        assert!(instant("2099-13-01").is_err());
        assert!(instant("end of the year").is_err());
    }

    #[test]
    fn a_key_file_is_thirty_two_bytes_written_as_hex() {
        assert_eq!(unhex(&hex64('a')).unwrap(), vec![0xaa; 32]);
        let mut short = hex64('a');
        short.pop();
        for bad in [
            short,
            hex64('a') + "00",
            "z".repeat(64),
            "ABCDEF".repeat(10) + "AB",
            String::new(),
        ] {
            assert!(unhex(&bad).is_err(), "{bad}");
        }

        let dir = tempfile::tempdir().unwrap();
        let key = secret(&members(
            dir.path(),
            "validator.key",
            &format!("{}\n", hex64('7')),
        ))
        .unwrap();
        assert_eq!(
            key.key_id(),
            SigningKey::from_slice(&vec![0x77; 32]).unwrap().key_id()
        );
        // Uppercase and surrounding spaces are the same secret. A short file is not a key.
        assert_eq!(
            secret(&members(
                dir.path(),
                "upper.key",
                &format!("  {}  \n", hex64('7').to_uppercase())
            ))
            .unwrap()
            .key_id(),
            key.key_id()
        );
        assert!(secret(&members(dir.path(), "short.key", "abcd")).is_err());
        assert!(secret(&dir.path().join("missing.key")).is_err());
    }

    #[test]
    fn what_is_trusted_may_be_given_as_a_file_or_as_keys() {
        let dir = tempfile::tempdir().unwrap();
        assert!(trusted_store(None, &[]).is_err());

        let key = validator();
        let hex = key.verifying_key().to_hex();
        let store = trusted_store(None, &[format!(" {hex} ")]).unwrap();
        let signed = dataset(jsonl(dir.path(), "m.jsonl", &rows()))
            .draft()
            .unwrap()
            .sign(&key)
            .unwrap();
        assert!(dataset_body(&signed, &store, Utc::now().timestamp_millis()).is_ok());
        assert!(trusted_store(None, &["not hex".to_owned()]).is_err());

        // The same key as the registry holds it, in a trust file.
        let listed = |valid_from: i64| {
            json!({
                "key_id": String::from(key.key_id()),
                "public_key": hex.clone(),
                "label": "validator",
                "valid_from_ms": valid_from,
                "valid_until_ms": Value::Null,
                "revoked_at_ms": Value::Null,
                "replaced_by": Value::Null,
            })
        };
        let store = trusted_store(
            Some(&members(
                dir.path(),
                "trust.json",
                &serde_json::to_string(&[listed(0)]).unwrap(),
            )),
            &[],
        )
        .unwrap();
        assert!(dataset_body(&signed, &store, Utc::now().timestamp_millis()).is_ok());

        // A key whose window has not opened yet, or that was revoked, is not trusted either.
        let store = trusted_store(
            Some(&members(
                dir.path(),
                "trust-later.json",
                &serde_json::to_string(&[listed(Utc::now().timestamp_millis() + 60_000)]).unwrap(),
            )),
            &[],
        )
        .unwrap();
        assert!(dataset_body(&signed, &store, Utc::now().timestamp_millis()).is_err());
        let revoked = {
            let mut value = listed(0);
            value["revoked_at_ms"] = json!(1);
            value
        };
        let store = trusted_store(
            Some(&members(
                dir.path(),
                "trust-revoked.json",
                &serde_json::to_string(&[revoked]).unwrap(),
            )),
            &[],
        )
        .unwrap();
        assert!(dataset_body(&signed, &store, Utc::now().timestamp_millis()).is_err());
    }
}
