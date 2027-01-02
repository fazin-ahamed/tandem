// SPDX-License-Identifier: AGPL-3.0-only
//! Only the installed daemon updates itself. The site announces a signed tag and
//! checksums. Downloads always come from the matching GitHub release.
use crate::{local::App, release_version, setup, store::Store, upload::lock};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::signature::{ED25519, UnparsedPublicKey};
use semver::Version;
use sha2::{Digest, Sha256};
use std::{fs, path::Path, process::Command, time::Duration};

const KEY: &str = "qesFU860wspUT2SryLhZ/Aa7pJn9bfzpa479GuffzvE=";
const FEED: &str = "https://tandem.fazin.surf/recorder-update.txt";
const DAY: i64 = 86_400_000;

fn archive() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Some("tandem-recorder-x86_64-unknown-linux-gnu.tar.gz"),
        ("linux", "aarch64") => Some("tandem-recorder-aarch64-unknown-linux-gnu.tar.gz"),
        ("macos", "x86_64") => Some("tandem-recorder-x86_64-apple-darwin.tar.gz"),
        ("macos", "aarch64") => Some("tandem-recorder-aarch64-apple-darwin.tar.gz"),
        ("windows", "x86_64") => Some("tandem-recorder-x86_64-pc-windows-msvc.zip"),
        _ => None,
    }
}

fn policy(server: Option<&str>, setting: Option<&str>) -> bool {
    match server {
        None => false,
        Some(url) => match setting {
            Some(value) => value == "on",
            None => matches!(
                url.trim_end_matches('/'),
                "https://tandem.fazin.surf" | "https://app.tandem.fazin.surf"
            ),
        },
    }
}

pub fn enabled(store: &Store) -> Result<bool> {
    Ok(policy(
        store.meta("server")?.as_deref(),
        store.meta("auto_update")?.as_deref(),
    ))
}

/// Whether to look for a new release once a day. With updates off on hosted Tandem it is only announced, and a
/// self-hosted pairing that never turned them on doesn't ask anyone.
fn looks(store: &Store) -> Result<bool> {
    Ok(enabled(store)? || policy(store.meta("server")?.as_deref(), None))
}

pub fn status(store: &Store) -> Result<()> {
    let state = if !release_version().starts_with('v') || archive().is_none() {
        "unavailable in this build"
    } else if store.meta("server")?.is_none() {
        "inactive while unpaired"
    } else if enabled(store)? {
        "on, checked daily (tandem auto-update off to disable)"
    } else {
        "off, you are told about new ones (tandem auto-update on to install them by themselves)"
    };
    println!("  updates    {state}");
    Ok(())
}

fn version(tag: &str) -> Result<Version> {
    let v = Version::parse(tag.strip_prefix('v').context("missing release prefix")?)?;
    ensure!(v.major == 3 && v.build.is_empty(), "unsupported release");
    Ok(v)
}

fn candidate<'a>(
    key: &[u8],
    feed: &'a str,
    file: &str,
    current: &str,
) -> Result<Option<(&'a str, &'a str)>> {
    let (signature, body) = feed.split_once('\n').context("missing signed update")?;
    UnparsedPublicKey::new(&ED25519, key)
        .verify(body.as_bytes(), &STANDARD.decode(signature)?)
        .map_err(|_| anyhow::anyhow!("invalid update signature"))?;
    let (tag, sums) = body.split_once('\n').context("missing checksums")?;
    let new = version(tag)?;
    let old = version(current)?;
    if new <= old || (old.pre.is_empty() && !new.pre.is_empty()) {
        return Ok(None);
    }
    let sum = sums
        .lines()
        .filter_map(|line| line.split_once("  "))
        .find(|(_, name)| *name == file)
        .context("missing platform archive")?
        .0;
    ensure!(
        sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid checksum"
    );
    Ok(Some((tag, sum)))
}

async fn fetch(client: &reqwest::Client, url: &str, limit: usize) -> Result<Vec<u8>> {
    let mut response = client.get(url).send().await?.error_for_status()?;
    ensure!(
        response.status() == reqwest::StatusCode::OK,
        "incomplete response"
    );
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            chunk.len() <= limit - bytes.len(),
            "update exceeds size limit"
        );
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn command(path: &Path) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(path);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000);
    cmd
}

fn stage(ctx: &setup::Context, bytes: &[u8], sum: &str, tag: &str) -> Result<tempfile::TempDir> {
    ensure!(
        format!("{:x}", Sha256::digest(bytes)) == sum,
        "archive checksum mismatch"
    );
    let tmp = tempfile::Builder::new()
        .prefix(".update-")
        .tempdir_in(ctx.data.join("bin"))?;
    let dir = tmp.path();
    fs::write(dir.join("archive"), bytes)?;
    #[cfg(windows)]
    let tar = std::path::PathBuf::from(std::env::var_os("SystemRoot").context("no SystemRoot")?)
        .join("System32/tar.exe");
    #[cfg(not(windows))]
    let tar = Path::new("/usr/bin/tar").to_owned();
    let program = ctx.program();
    let tray = ctx.tray();
    let names = [program.file_name().unwrap(), tray.file_name().unwrap()];
    ensure!(
        command(&tar)
            .current_dir(dir)
            .args(["-xf", "archive"])
            .args(names)
            .status()?
            .success(),
        "could not unpack release"
    );
    for name in names {
        ensure!(
            fs::symlink_metadata(dir.join(name))?.is_file(),
            "invalid release file"
        );
    }
    let output = command(&dir.join(names[0])).arg("--version").output()?;
    ensure!(
        output.status.success()
            && String::from_utf8(output.stdout)?.trim() == format!("tandem {tag}"),
        "wrong recorder version"
    );
    Ok(tmp)
}

// Unix can replace an open executable atomically. Windows needs the running
// image renamed first. Keep the previous pair for recovery until the next update.
fn replace(from: &Path, to: &Path) -> Result<()> {
    let old = to.with_extension("previous");
    // Windows won't delete a program that is still running, but lets it be moved out of the way.
    if old.exists() && fs::remove_file(&old).is_err() {
        fs::rename(
            &old,
            old.with_extension(format!("previous-{}", crate::now_ms())),
        )?;
    }
    #[cfg(unix)]
    fs::hard_link(to, &old)?;
    #[cfg(windows)]
    fs::rename(to, &old)?;
    if let Err(error) = fs::rename(from, to) {
        #[cfg(windows)]
        fs::rename(old, to)?;
        return Err(error.into());
    }
    Ok(())
}

fn install(ctx: &setup::Context, dir: &Path) -> Result<()> {
    let tray = ctx.tray();
    let program = ctx.program();
    let has_tray = tray.is_file();
    if has_tray {
        replace(&dir.join(tray.file_name().unwrap()), &tray)?;
    }
    if let Err(error) = replace(&dir.join(program.file_name().unwrap()), &program) {
        if has_tray {
            fs::rename(tray.with_extension("previous"), tray)?;
        }
        return Err(error);
    }
    Ok(())
}

fn client() -> Result<reqwest::Client> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    Ok(reqwest::Client::builder()
        .https_only(true)
        .timeout(Duration::from_secs(180))
        .build()?)
}

/// The announced release, its tag and checksum, when it is newer than this one.
async fn newer(client: &reqwest::Client, file: &str) -> Result<Option<(String, String)>> {
    let feed = String::from_utf8(fetch(client, FEED, 16384).await?)?;
    let found = candidate(&STANDARD.decode(KEY)?, &feed, file, release_version())?;
    Ok(found.map(|(tag, sum)| (tag.to_owned(), sum.to_owned())))
}

/// Downloads, checks and unpacks a release next to the installed one.
async fn download(
    client: &reqwest::Client,
    ctx: &setup::Context,
    file: &str,
    (tag, sum): (String, String),
) -> Result<tempfile::TempDir> {
    let url = format!("https://github.com/fazin-ahamed/tandem/releases/download/{tag}/{file}");
    let bytes = fetch(client, &url, 128 * 1024 * 1024).await?;
    let ctx = ctx.clone();
    tokio::task::spawn_blocking(move || stage(&ctx, &bytes, &sum, &tag)).await?
}

/// A newer release this computer has heard of and not installed.
pub fn found(store: &Store) -> Result<Option<String>> {
    let current = version(release_version()).ok();
    Ok(store
        .meta("update_found")?
        .filter(|tag| matches!((version(tag), &current), (Ok(new), Some(old)) if new > *old)))
}

/// What `tandem update` does: looks now, and installs what it finds unless asked only to look.
pub async fn now(store: &Store, ctx: &setup::Context, only_look: bool) -> Result<String> {
    let file = archive()
        .filter(|_| version(release_version()).is_ok() && managed(ctx))
        .context(
            "this copy of Tandem was not installed by its installer, so it can't update itself",
        )?;
    let client = client()?;
    let release = newer(&client, file).await?;
    store.set_meta("update_found", release.as_ref().map(|r| r.0.as_str()))?;
    let Some(release) = release else {
        return Ok("You have the latest Tandem.".to_owned());
    };
    let name = release.0.trim_start_matches('v').to_owned();
    if only_look {
        return Ok(format!("Tandem {name} is available."));
    }
    let tag = release.0.clone();
    let staged = download(&client, ctx, file, release).await?;
    install(ctx, staged.path())?;
    // The recorder that is running sees this and hands over to the new one.
    store.set_meta("update_installed", Some(&tag))?;
    Ok(format!("Updated to Tandem {name}."))
}

async fn check(app: &App, ctx: &setup::Context, file: &'static str) -> Result<bool> {
    let client = client()?;
    let release = newer(&client, file).await?;
    lock(&app.store).set_meta("update_found", release.as_ref().map(|r| r.0.as_str()))?;
    let Some(release) = release.filter(|_| enabled(&lock(&app.store)).unwrap_or(false)) else {
        return Ok(false);
    };
    let staged = download(&client, ctx, file, release).await?;
    // Recheck after download. No network or unpacking while holding the journal.
    let store = lock(&app.store);
    if !enabled(&store)? || !managed(ctx) {
        return Ok(false);
    }
    install(ctx, staged.path())?;
    Ok(true)
}

fn managed(ctx: &setup::Context) -> bool {
    ctx.data.join("bin").join(setup::INSTALLED).is_file()
        && std::env::current_exe().is_ok_and(|p| p == ctx.program())
}

/// Returns only when the listener should close and hand over to the new binary.
pub async fn watch(app: &App, ctx: &setup::Context) {
    let Some(file) = archive().filter(|_| version(release_version()).is_ok() && managed(ctx))
    else {
        return std::future::pending().await;
    };
    tokio::time::sleep(Duration::from_secs(60)).await;
    // A signed recorder replacement also carries fixes to managed adapters.
    // Never retain the journal lock while invoking the editor or touching files.
    let connected = {
        let store = lock(&app.store);
        if enabled(&store).unwrap_or(false) {
            setup::refreshable(&store).unwrap_or_default()
        } else {
            Vec::new()
        }
    };
    if !connected.is_empty() {
        let mut copy = ctx.clone();
        tokio::task::spawn_blocking(move || {
            for tool in connected {
                if let Err(error) = setup::refresh_connected(&mut copy, tool) {
                    eprintln!("Tandem integration update deferred: {error}");
                }
            }
        });
    }
    let mut tried = None::<tokio::time::Instant>;
    loop {
        let due = {
            let store = lock(&app.store);
            let meta = |key| store.meta(key).ok().flatten();
            let installed = meta("update_installed").and_then(|tag| version(&tag).ok());
            if installed.is_some_and(|new| version(release_version()).is_ok_and(|old| new > old)) {
                return;
            }
            let last = meta("update_checked_ms")
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or_default();
            looks(&store).unwrap_or(false)
                && !(0..DAY).contains(&crate::now_ms().saturating_sub(last))
                && tried.is_none_or(|at| at.elapsed() > Duration::from_secs(3600))
        };
        if due {
            tried = Some(tokio::time::Instant::now());
            match check(app, ctx, file).await {
                Ok(installed) => {
                    let now = crate::now_ms().to_string();
                    let _ = lock(&app.store).set_meta("update_checked_ms", Some(&now));
                    if installed {
                        return;
                    }
                }
                Err(error) => eprintln!("Tandem update deferred: {error}"),
            }
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    #[test]
    fn published_feed_is_signed_for_this_platform() {
        let Some(file) = archive() else { return };
        let feed = include_str!("../../../apps/dashboard/static/recorder-update.txt");
        let key = STANDARD.decode(KEY).unwrap();
        assert!(candidate(&key, feed, file, "v3.0.0-0").unwrap().is_some());
    }

    #[test]
    fn automatic_only_for_hosted_pairings_unless_explicitly_enabled() {
        assert!(policy(Some("https://tandem.fazin.surf"), None));
        assert!(policy(Some("https://app.tandem.fazin.surf/"), None));
        assert!(!policy(Some("https://tandem.fazin.surf"), Some("off")));
        assert!(!policy(None, Some("on")));
        assert!(!policy(Some("https://tandem.fazin.surf.example"), None));
        assert!(policy(Some("https://self.example"), Some("on")));
    }

    #[test]
    fn a_release_is_announced_until_it_is_installed() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(&tmp.path().join("state"), tmp.path()).unwrap();
        for (tag, said) in [
            (None, false),
            (Some("v3.999.0"), true),
            (Some("v3.0.0-0"), false),
            (Some("nonsense"), false),
        ] {
            store.set_meta("update_found", tag).unwrap();
            let current = version(release_version()).is_ok();
            assert_eq!(found(&store).unwrap().is_some(), said && current, "{tag:?}");
        }
        for (server, setting, wanted) in [
            (None, None, false),
            (Some("https://tandem.fazin.surf"), Some("off"), true),
            (Some("https://self.example"), None, false),
            (Some("https://self.example"), Some("on"), true),
        ] {
            store.set_meta("server", server).unwrap();
            store.set_meta("auto_update", setting).unwrap();
            assert_eq!(looks(&store).unwrap(), wanted, "{server:?} {setting:?}");
        }
    }

    #[test]
    fn only_accept_signed_newer_matching_releases() {
        let key = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
        let public = key.public_key().as_ref();
        let sum = "ad".repeat(32);
        let body = format!("v3.0.0-beta.12\n{sum}  linux\n");
        let feed = format!("{}\n{body}", STANDARD.encode(key.sign(body.as_bytes())));
        let verify = |value: &str, name, old| {
            candidate(public, value, name, old)
                .map(|r| r.map(|(tag, hash)| (tag.to_owned(), hash.to_owned())))
        };
        assert_eq!(
            verify(&feed, "linux", "v3.0.0-beta.9").unwrap(),
            Some(("v3.0.0-beta.12".into(), sum))
        );
        for current in ["v3.0.0-beta.12", "v3.0.0-beta.13", "v3.0.0"] {
            assert!(verify(&feed, "linux", current).unwrap().is_none());
        }
        assert!(verify(&feed, "mac", "v3.0.0-beta.9").is_err());
        assert!(
            verify(
                &feed.replace("beta.12", "beta.13"),
                "linux",
                "v3.0.0-beta.9"
            )
            .is_err()
        );
        assert!(verify(&feed.replace("adad", "0000"), "linux", "v3.0.0-beta.9").is_err());
        assert!(version("v3.0.1/other").is_err());
        assert!(version("v4.0.0").is_err());
        assert_eq!(STANDARD.decode(KEY).unwrap().len(), 32);
    }

    #[test]
    fn a_failed_replacement_restores_the_old_pair() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let ctx = setup::Context::new(dir.into(), dir.into(), dir.join("state"));
        fs::create_dir(dir.join("bin")).unwrap();
        for target in [ctx.program(), ctx.tray()] {
            fs::write(target, b"old").unwrap();
        }
        let new_tray = dir.join(ctx.tray().file_name().unwrap());
        fs::write(&new_tray, b"new").unwrap();
        assert!(install(&ctx, dir).is_err());
        assert!(stage(&ctx, b"bad", "not-a-digest", "v3.0.0").is_err());
        for target in [ctx.program(), ctx.tray()] {
            assert_eq!(fs::read(target).unwrap(), b"old");
        }
        fs::write(new_tray, b"new").unwrap();
        fs::write(dir.join(ctx.program().file_name().unwrap()), b"new").unwrap();
        install(&ctx, dir).unwrap();
        for target in [ctx.program(), ctx.tray()] {
            assert_eq!(fs::read(&target).unwrap(), b"new");
            assert_eq!(fs::read(target.with_extension("previous")).unwrap(), b"old");
        }
    }
}
