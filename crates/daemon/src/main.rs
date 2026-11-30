// SPDX-License-Identifier: AGPL-3.0-only
//! `tandem`: the recorder. Agent hooks write straight to a local journal; a small daemon takes reports from
//! editors and uploads to the server you pair with.

mod autostart;
mod checks;
mod idle;
mod json;
mod local;
mod observe;
mod projects;
mod report;
mod setup;
mod store;
mod upload;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use rusqlite::{Transaction, TransactionBehavior};
use serde_json::{Value, json};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Mutex;
use store::{Draft, Store};
use tandem_events::Actor;

/// A hook payload can carry a whole file the agent wrote.
const MAX_HOOK_INPUT: u64 = 16 * 1024 * 1024;

#[derive(Parser)]
#[command(name = "tandem", version, about = "Tandem's recorder")]
struct Cli {
    /// Where the journal lives.
    #[arg(long, global = true, env = "TANDEM_STATE")]
    state: Option<PathBuf>,
    #[command(subcommand)]
    command: Do,
}

#[derive(Subcommand)]
enum Do {
    /// Connect every supported editor and agent found here, and start the recorder.
    Setup {
        /// Don't ask before changing anything.
        #[arg(long)]
        yes: bool,
        /// Show what would change.
        #[arg(long)]
        dry_run: bool,
        /// Only these tools.
        #[arg(long, value_delimiter = ',')]
        only: Vec<String>,
        /// Not these tools.
        #[arg(long, value_delimiter = ',')]
        skip: Vec<String>,
        /// Also report editor activity to Tandem when WakaTime or Hackatime is already set up.
        #[arg(long)]
        also_wakatime: bool,
        /// Record only folders you add yourself.
        #[arg(long)]
        no_auto_projects: bool,
        /// You work on this machine from another one, so its keyboard and mouse say nothing about you.
        #[arg(long)]
        remote: bool,
    },
    /// Remove everything setup added.
    Uninstall {
        #[arg(long)]
        yes: bool,
        /// Delete the journal and backups too.
        #[arg(long)]
        purge_data: bool,
    },
    /// Check what's connected and when it last reported.
    Doctor,
    /// Pair this computer with your Tandem account.
    Pair {
        /// The one-time code from your dashboard's settings.
        code: String,
        #[arg(long)]
        server: String,
    },
    /// Stop sending to the server. Recording continues here.
    Unpair,
    /// Today's time on this computer, and what's waiting to be sent.
    Status,
    /// Send everything waiting now.
    Sync,
    /// Stop recording until you resume.
    Pause,
    Resume,
    /// Record a folder as a project.
    Add {
        folder: PathBuf,
    },
    /// Forget a folder, delete what was recorded there, and never add it again.
    Ignore {
        folder: PathBuf,
    },
    /// Show the idle reading for a few seconds, to check it follows your keyboard and mouse.
    Idle {
        #[arg(long, default_value_t = 10)]
        seconds: u32,
    },
    /// Run the recorder in the foreground. Setup starts it for you.
    Daemon,
    /// Called by a harness. Reads one JSON report on standard input.
    Hook {
        source: String,
        /// Marks entries that setup added, so it can remove them.
        #[arg(long)]
        managed: bool,
    },
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Replaces a file in one step. The new file is readable only by you.
pub fn write_private(path: &Path, text: &str) -> Result<()> {
    use std::io::Write;
    let name = path.file_name().context("a file name")?.to_string_lossy();
    let temporary = path.with_file_name(format!(".{name}.{}.tmp", uuid::Uuid::new_v4().simple()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let result = options
        .open(&temporary)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .and_then(|()| std::fs::rename(&temporary, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result.with_context(|| format!("could not write {}", path.display()))
}

/// Lock, sleep and pause cover every project on this computer.
pub fn presence(store: &Store, state: &str, at: i64) -> Result<()> {
    let mut draft = Draft::new("recorder", "presence.change", Actor::Unknown, at);
    draft.payload = json!({ "state": state });
    store.append(draft)
}

/// Runs one report as a single write, so two hooks at once can't both start a run.
pub fn atomically<T>(store: &Store, work: impl FnOnce() -> Result<T>) -> Result<T> {
    let tx = Transaction::new_unchecked(&store.db, TransactionBehavior::Immediate)?;
    let done = work()?;
    tx.commit()?;
    Ok(done)
}

fn user_home() -> Result<PathBuf> {
    std::env::home_dir().context("no home folder")
}

/// Where setup keeps the program and your data, unless `TANDEM_HOME` says otherwise.
fn data_folder(home: &Path) -> PathBuf {
    let set = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    if let Some(folder) = set("TANDEM_HOME") {
        return folder;
    }
    if cfg!(windows) {
        set("LOCALAPPDATA")
            .unwrap_or_else(|| home.join("AppData/Local"))
            .join("Tandem")
    } else if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Tandem")
    } else {
        set("XDG_DATA_HOME")
            .unwrap_or_else(|| home.join(".local/share"))
            .join("tandem")
    }
}

pub fn print_status(store: &Store) -> Result<()> {
    let now = now_ms();
    let totals = report::today(store, now)?;
    let count = |sql: &str| store.db.query_row(sql, [], |r| r.get::<_, i64>(0));
    println!(
        "  today      {} your time, {} agent runtime (this computer, UTC day)",
        report::hours(totals.credit_ms),
        report::hours(totals.agent_wall_ms)
    );
    println!("  projects   {} tracked", store.projects()?.len());
    match store.meta("server")? {
        None => println!("  server     not paired, so nothing leaves this computer"),
        Some(server) => {
            let sent = store
                .meta("sent_ms")?
                .and_then(|s| s.parse().ok())
                .map_or_else(
                    || "nothing sent yet".to_owned(),
                    |at| format!("last sent {}", report::ago(at, now)),
                );
            println!("  server     {server}, {sent}");
            println!(
                "  waiting    {} events to send",
                count("SELECT count(*) FROM events WHERE sent = 0")?
            );
        }
    }
    let rejected = count("SELECT count(*) FROM events WHERE rejected IS NOT NULL")?;
    if rejected > 0 {
        let reason: String = store.db.query_row(
            "SELECT rejected FROM events WHERE rejected IS NOT NULL ORDER BY seq DESC LIMIT 1",
            [],
            |r| r.get(0),
        )?;
        println!("  rejected   {rejected} events; the latest because {reason}");
    }
    if let Some(problem) = store.meta("problem")? {
        println!("  problem    {problem}");
    }
    if store.paused()? {
        println!("  paused     nothing is recorded until `tandem resume`");
    }
    Ok(())
}

/// How long input has been idle, from the running daemon.
fn daemon_idle(store: &Store) -> Option<i64> {
    let code = std::fs::read_to_string(store.state.join("editor.code")).ok()?;
    let port = code.split(':').next()?.parse().ok()?;
    idle::ask_daemon(port, &local::Keys::of(store).admin)
}

/// A hook must never slow down, change or block the harness that calls it, whatever goes wrong here.
fn hook(state: Option<PathBuf>, source: &str) {
    std::panic::set_hook(Box::new(|_| {}));
    let mut cursor_prompt = false;
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<()> {
        let mut raw = Vec::new();
        std::io::stdin()
            .take(MAX_HOOK_INPUT + 1)
            .read_to_end(&mut raw)?;
        if raw.len() as u64 > MAX_HOOK_INPUT {
            bail!("too large");
        }
        let payload: Value = serde_json::from_slice(&raw)?;
        cursor_prompt = payload["hook_event_name"] == "beforeSubmitPrompt";
        let home = user_home()?;
        let state = state.unwrap_or_else(|| data_folder(&home).join("state"));
        let store = Store::open(&state, &home)?;
        let now = now_ms();
        // Asked before taking the journal, so a slow answer doesn't hold up other hooks.
        let idle_ms = observe::is_prompt(source, &payload)
            .then(|| daemon_idle(&store))
            .flatten();
        atomically(&store, || {
            observe::hook(&store, source, &payload, idle_ms, now)
        })
    }));
    // Cursor and Gemini read a JSON answer. Everyone else must get no output at all.
    match source {
        "cursor" if cursor_prompt => println!("{{\"continue\": true}}"),
        "cursor" | "gemini" => println!("{{}}"),
        _ => {}
    }
}

fn runtime() -> Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?)
}

fn run(cli: Cli) -> Result<bool> {
    let home = user_home()?;
    let data = data_folder(&home);
    let state = match cli.state {
        Some(state) => std::path::absolute(state)?,
        None => data.join("state"),
    };
    let open = || Store::open(&state, &home);
    let context = || setup::Context::new(home.clone(), data.clone(), state.clone());
    match cli.command {
        Do::Setup {
            yes,
            dry_run,
            only,
            skip,
            also_wakatime,
            no_auto_projects,
            remote,
        } => {
            let mut context = context();
            context.also_wakatime = also_wakatime;
            let options = setup::Options {
                yes,
                dry_run,
                only,
                skip,
                auto_projects: !no_auto_projects,
                idle_check: !remote,
            };
            return runtime()?.block_on(setup::setup(&mut context, options));
        }
        Do::Uninstall { yes, purge_data } => {
            return runtime()?.block_on(setup::uninstall(&mut context(), yes, purge_data));
        }
        Do::Doctor => return runtime()?.block_on(setup::doctor(&context())),
        Do::Pair { code, server } => {
            let store = Mutex::new(open()?);
            runtime()?.block_on(upload::pair(&store, &server, &code))?;
            println!("Paired. Activity from the last 30 days on this computer will be sent too.");
            println!("Run `tandem sync` to send it now.");
        }
        Do::Unpair => {
            upload::unpair(&open()?)?;
            println!("Unpaired. Revoke this computer's key under Settings in your dashboard too.");
        }
        Do::Status => print_status(&open()?)?,
        Do::Sync => {
            if open()?.meta("server")?.is_none() {
                bail!("this computer isn't paired. Run `tandem pair CODE --server URL` first");
            }
            let sent = runtime()?.block_on(async {
                // The running recorder does it, so two uploads never run at once.
                if let Some(answer) = setup::ask_to_sync(&context()).await {
                    return answer;
                }
                let store = Mutex::new(open()?);
                let client = upload::client()?;
                let mut total = 0;
                loop {
                    match upload::once(&store, &client).await? {
                        upload::Sent::Idle | upload::Sent::Events(0) => return Ok(total),
                        upload::Sent::Events(count) => total += count as u64,
                        upload::Sent::Wait(time) => {
                            bail!(
                                "sent {total}; the server asked to wait {} s",
                                time.as_secs()
                            )
                        }
                    }
                }
            })?;
            println!("Sent {sent} events.");
        }
        Do::Pause => {
            let store = open()?;
            if !store.paused()? {
                atomically(&store, || {
                    presence(&store, "pause", now_ms())?;
                    Ok(store.set_meta("paused", Some("1"))?)
                })?;
            }
            println!("Paused. Nothing is recorded until `tandem resume`.");
        }
        Do::Resume => {
            let store = open()?;
            if store.paused()? {
                atomically(&store, || {
                    store.set_meta("paused", None)?;
                    presence(&store, "unpause", now_ms())
                })?;
            }
            println!("Recording.");
        }
        Do::Add { folder } => {
            let store = open()?;
            let root = folder.canonicalize().context("that folder doesn't exist")?;
            if !root.is_dir() || root.parent().is_none() || store.home.starts_with(&root) {
                bail!("choose a project folder inside your home folder or on another drive");
            }
            store.db.execute(
                "DELETE FROM ignored WHERE root = ?1",
                [root.to_string_lossy()],
            )?;
            println!("Recording {}.", store.add_project(&root)?.name);
        }
        Do::Ignore { folder } => {
            let mut store = open()?;
            let root = std::path::absolute(&folder)?;
            let root = root.canonicalize().unwrap_or(root);
            match store.ignore(&root)? {
                Some(name) => println!(
                    "Removed {name} and what was recorded there on this computer. It won't be added again. \
                     Anything already sent stays on the server."
                ),
                None => println!("Tandem won't add that folder."),
            }
        }
        Do::Idle { seconds } => {
            let monitor = idle::Monitor::default();
            for second in 0..=seconds {
                if second > 0 {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
                match monitor.read() {
                    Ok((reading, source)) => println!(
                        "{source}: idle {} ms{}",
                        reading.idle_ms,
                        if reading.proves_input {
                            ""
                        } else {
                            " (only long idle times are trusted so far)"
                        }
                    ),
                    Err(why) => {
                        println!("No idle reading: {why}.");
                        return Ok(false);
                    }
                }
            }
        }
        Do::Daemon => runtime()?.block_on(local::serve(open()?))?,
        Do::Hook { source, .. } => hook(Some(state), &source),
    }
    Ok(true)
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if let Do::Hook { source, .. } = &cli.command {
        hook(cli.state.clone(), source);
        return ExitCode::SUCCESS;
    }
    match run(cli) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("tandem: {error:#}");
            ExitCode::FAILURE
        }
    }
}
