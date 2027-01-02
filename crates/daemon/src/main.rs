// SPDX-License-Identifier: AGPL-3.0-only
//! `tandem`: the recorder. Agent hooks write straight to a local journal; a small daemon takes reports from
//! editors and uploads to the server you pair with.

mod acp;
mod attribution;
mod autostart;
mod browser;
mod checks;
mod cloud;
mod codex;
mod composing;
mod continuity;
mod desktop;
mod features;
mod feeds;
mod front;
mod harness;
mod history;
mod idle;
mod json;
mod local;
mod lock;
mod login;
mod native;
mod observe;
mod panes;
mod pause;
mod projects;
mod recovery;
mod repo;
mod report;
mod secrets;
mod setup;
#[cfg(test)]
mod standin;
mod store;
mod tmux;
mod update;
mod upload;
mod usage;
mod widget;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand, ValueEnum};
use idle::Reading;
use rusqlite::{Transaction, TransactionBehavior};
use serde_json::{Value, json};
use std::ffi::OsString;
use std::io::IsTerminal;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Mutex;
use store::{Draft, Store};
use tandem_events::Actor;

/// A hook payload can carry a whole file the agent wrote.
const MAX_HOOK_INPUT: u64 = 16 * 1024 * 1024;
/// Nobody types a longer one, and the end of a command decides what its exit status means.
const MAX_COMMAND: u64 = 64 * 1024;

/// The tag a build came from, so `tandem --version` names the release. Without one, the crate version.
pub fn release_version() -> &'static str {
    match option_env!("TANDEM_RELEASE_VERSION") {
        Some(tag) if !tag.is_empty() => tag,
        _ => env!("CARGO_PKG_VERSION"),
    }
}

#[derive(Parser)]
#[command(name = "tandem", version = release_version(), about = "Tandem's recorder")]
struct Cli {
    /// Where the journal lives.
    #[arg(long, global = true, env = "TANDEM_STATE")]
    state: Option<PathBuf>,
    #[command(subcommand)]
    command: Do,
}

#[derive(Subcommand)]
enum Do {
    /// Run Aider in this tracked checkout. Pass normal Aider options after --.
    Aider {
        #[arg(last = true)]
        args: Vec<OsString>,
    },
    /// Relay one project's stdio MCP server and report completed tool and sampling calls.
    Mcp {
        #[arg(long)]
        project: PathBuf,
        #[arg(last=true,required=true,num_args=1..)]
        command: Vec<OsString>,
    },
    /// Run a local ACP command and observe machine turns for registered projects.
    Acp {
        #[arg(last=true, required=true, num_args=1..)]
        command: Vec<OsString>,
    },
    /// Install repository hooks for a cloud agent, or remove them.
    Cloud {
        #[arg(value_enum)]
        provider: cloud::Host,
        #[arg(long)]
        remove: bool,
    },
    /// Connect every supported editor and agent found here, and start the recorder.
    Setup {
        /// Don't ask before changing anything.
        #[arg(long)]
        yes: bool,
        /// Also approve Tandem’s own Codex hooks during unattended setup.
        #[arg(long)]
        approve_codex_hooks: bool,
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
        /// Don't send a project's git repository link, so the server never learns where its code lives.
        #[arg(long)]
        no_repo_links: bool,
        /// Disable desktop idle checks. On Unix, time prompt input in single-client tmux panes
        /// using activity timestamps only. Run on the host where your agent runs.
        #[arg(long)]
        remote: bool,
        /// Leave tmux input timing off on a remote host.
        #[arg(long, requires = "remote")]
        no_tmux: bool,
        /// Pair this computer through your browser with this server, once setup has connected the tools. Left out,
        /// it pairs with Tandem's hosted service.
        #[arg(long, value_name = "URL")]
        server: Option<String>,
        /// Set up without pairing, so nothing leaves this computer. Pair later with `tandem login`.
        #[arg(long, conflicts_with = "server")]
        offline: bool,
        /// Connect tools installed later by themselves, within minutes. This is the default.
        #[arg(long, conflicts_with = "no_auto_connect")]
        auto_connect: bool,
        /// Don't connect tools installed later by themselves.
        #[arg(long)]
        no_auto_connect: bool,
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
    Doctor {
        /// Report local source coverage as JSON.
        #[arg(long)]
        sources_json: bool,
    },
    /// Pair this computer through your browser. Remembers the server once paired.
    Login {
        /// Decide what to do with earlier queued events before pairing this account.
        #[arg(long, value_enum)]
        history: Option<upload::History>,
        /// The server to pair with. Left out, the server this computer was last paired with is used, or Tandem's
        /// hosted service.
        #[arg(long, value_name = "URL")]
        server: Option<String>,
    },
    /// Pair this computer with a one-time code from your dashboard's settings. For a computer with no browser, such
    /// as one you reach over SSH. Otherwise use `tandem login`.
    Pair {
        /// Decide what to do with earlier queued events before pairing this account.
        #[arg(long, value_enum)]
        history: Option<upload::History>,
        /// The one-time code from your dashboard's settings.
        code: String,
        /// The server to pair with. Left out, the server this computer was last paired with is used, or Tandem's
        /// hosted service.
        #[arg(long, value_name = "URL")]
        server: Option<String>,
    },
    /// Stop sending to the server. Recording continues here.
    Unpair,
    /// Replay retained local evidence without changing hours or contacting the server.
    Continuity {
        /// Number of 24-hour periods, ending now unless --until is given.
        #[arg(long, default_value_t = 7, value_parser = clap::value_parser!(i64).range(1..=30))]
        days: i64,
        /// Exclusive end, including timezone (RFC 3339).
        #[arg(long)]
        until: Option<chrono::DateTime<chrono::FixedOffset>>,
    },
    /// Compare V6 privately with strict-v5 over retained local events. Never changes official hours.
    Recovery {
        /// Allow private T3 web activity estimates and daily hook diagnostics on this computer.
        #[arg(long, conflicts_with = "disable")]
        enable: bool,
        /// Also retain daily local plugin tool, outcome and token totals for up to 30 days.
        #[arg(long, requires = "enable")]
        machine: bool,
        /// Also allow private T3 Desktop input estimates on this Wayland computer.
        #[arg(long, conflicts_with = "disable")]
        desktop: bool,
        /// Allow the private desktop companion to match thread IDs to local T3 project metadata.
        #[arg(long, requires = "desktop")]
        scope: bool,
        /// Withdraw consent and erase all private recovery data.
        #[arg(long)]
        disable: bool,
        #[arg(long, default_value_t = 7, value_parser = clap::value_parser!(i64).range(1..=30))]
        days: i64,
        /// Exclusive end, including timezone (RFC 3339).
        #[arg(long)]
        until: Option<chrono::DateTime<chrono::FixedOffset>>,
    },
    /// Show the most recent file change and linked check reports for this tracked folder. Local only.
    Handoff {
        /// Choose the local task ID shown when several tasks changed this checkout.
        #[arg(long)]
        task: Option<String>,
        /// Limit the task to its originating tool, as printed in the task list.
        #[arg(long, requires = "task")]
        source: Option<String>,
        /// Record a local self-report after testing this file. This adds no credit.
        #[arg(long, requires_all = ["source","task","condition"], conflicts_with_all = ["revision","check_json"])]
        manual_file: Option<PathBuf>,
        /// The condition you intend to test on this revision.
        #[arg(long, requires = "manual_file", value_parser = ["launch","layout","interaction","accessibility","regression"])]
        condition: Option<String>,
        /// Revisit an exact retained file revision even after newer changes.
        #[arg(long, requires = "task")]
        revision: Option<String>,
        /// Validate one JSON file in memory and attach the result to its exact retained task change.
        #[arg(long, requires = "task", conflicts_with = "revision")]
        check_json: Option<PathBuf>,
    },
    /// Today's time on this computer, and what's waiting to be sent.
    Status,
    /// Send everything waiting now.
    Sync,
    /// Whether a project's git repository link is sent to the server, so it can be matched across folders and
    /// computers. Off sends no links at all.
    RepoLinks {
        #[arg(value_enum)]
        setting: Switch,
    },
    /// Whether the recorder also looks at which kind of app is in front, so time in a browser, a chat or a game isn't
    /// taken for work. Off until you say so. It keeps only yes or no: a terminal, an editor or an agent's app.
    Windows {
        #[arg(value_enum)]
        setting: Switch,
    },
    /// Print a hook for your shell that reports the tests, builds and lint checks you run in a terminal. Add the line
    /// shown at its top to your shell's startup file. The command itself is never stored.
    Shell {
        #[arg(value_enum)]
        shell: Shell,
    },
    /// Called by that hook after each command, which it reads on standard input.
    #[command(hide = true)]
    Ran { exit: i64 },
    /// Install the newest signed release now.
    Update {
        /// Only say whether there is one.
        #[arg(long)]
        check: bool,
    },
    /// Allow signed desktop updates from Tandem while paired.
    AutoUpdate {
        #[arg(value_enum)]
        setting: Switch,
    },
    /// Whether tools installed later are connected by themselves, checked every few minutes.
    AutoConnect {
        #[arg(value_enum)]
        setting: Switch,
    },
    /// Read closed feature labels from the prompt and patch text your tools already hand the recorder. Off
    /// until you say so. `on` prints the whole of what a record holds before it switches anything.
    Features {
        #[arg(value_enum)]
        setting: FeaturesSetting,
    },
    /// Connect one tool, and leave every other tool and setting as it is.
    Connect {
        /// The tool's name, as `tandem doctor` lists it: claude, codex, code and so on.
        tool: String,
    },
    /// Remove one tool's connection, and keep Tandem from connecting it by itself again.
    Disconnect {
        /// The tool's name, as `tandem doctor` lists it: claude, codex, code and so on.
        tool: String,
    },
    /// Stop recording until you resume. Work you do meanwhile is held on this computer, and you choose whether it
    /// counts when you resume.
    Pause {
        /// Resume by itself after this long, such as 30m or 2h.
        #[arg(long = "for", value_name = "DURATION", value_parser = duration_ms)]
        for_ms: Option<i64>,
    },
    /// Record again.
    Resume {
        /// Count the work held while paused.
        #[arg(long, conflicts_with = "drop")]
        add: bool,
        /// Delete the work held while paused.
        #[arg(long)]
        drop: bool,
    },
    /// The tray widget's state, as JSON.
    #[command(hide = true)]
    Widget,
    /// The days and sittings this computer remembers, as JSON for the desktop app.
    #[command(hide = true)]
    History {
        /// How many days back, today included. The journal keeps about a month.
        #[arg(long, default_value_t = 31, value_parser = clap::value_parser!(u64).range(1..=31))]
        days: u64,
    },
    /// The leaderboard from the paired server, as JSON for the desktop app.
    #[command(hide = true)]
    Board {
        #[arg(value_enum)]
        period: upload::Period,
    },
    /// Record a folder as a project.
    Add { folder: PathBuf },
    /// Forget a folder, delete what was recorded there, and never add it again.
    Ignore { folder: PathBuf },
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

#[derive(Clone, Copy, ValueEnum)]
enum Switch {
    On,
    Off,
}

#[derive(Clone, Copy, ValueEnum)]
enum Shell {
    Bash,
    Zsh,
    Fish,
}

#[derive(Clone, Copy, ValueEnum)]
enum FeaturesSetting {
    On,
    Off,
    /// What the switch says, which rules wrote the records, and when they were agreed to.
    Status,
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
/// Reads a length of time such as 30m, 2h or 90s.
fn duration_ms(text: &str) -> Result<i64, String> {
    let text = text.trim();
    let split = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let number: i64 = number
        .parse()
        .map_err(|_| "give a number and a unit, such as 30m".to_owned())?;
    let unit_ms = match unit {
        "s" => 1_000,
        "m" | "" => 60_000,
        "h" => 3_600_000,
        _ => return Err("use s, m or h, such as 30m".to_owned()),
    };
    match number.checked_mul(unit_ms) {
        Some(ms) if ms > 0 && ms <= 7 * 86_400_000 => Ok(ms),
        _ => Err("give a length from a second to a week".to_owned()),
    }
}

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
pub fn data_folder(home: &Path) -> PathBuf {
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

/// The server takes events this old at most (PRD §14.3).
const BACKFILL_DAYS: i64 = 30;
/// From this age on, `tandem status` warns that the waiting events are close to the server's limit.
const WARN_DAYS: i64 = 23;

fn print_held(store: &Store) -> Result<()> {
    // Only a server refusal carries a rejection reason. A local decode
    // failure has never reached the server.
    let (local, remote): (i64, i64) = store.db.query_row(
        "SELECT count(*) - count(rejected), count(rejected)
         FROM events WHERE sent = 0 AND held_ms IS NOT NULL",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if local > 0 {
        println!(
            "  held       {local} events this recorder could not read. Kept locally for retry."
        );
    }
    if remote > 0 {
        println!(
            "  held       {remote} events the server could not read. Kept for retry after a server upgrade."
        );
    }
    Ok(())
}

pub fn print_status(store: &Store) -> Result<()> {
    let now = now_ms();
    let totals = report::today(store, now)?;
    println!(
        "  today      {} your time, {} agent runtime (this computer, UTC day)",
        report::hours(totals.credit_ms),
        report::hours(totals.agent_wall_ms)
    );
    println!("  projects   {} tracked", store.projects()?.len());
    let sent_at: Option<i64> = store.meta("sent_ms")?.and_then(|s| s.parse().ok());
    match store.meta("server")? {
        None => println!("  server     not paired, so nothing leaves this computer"),
        Some(server) => println!(
            "  server     {server}, {}",
            sent_at.map_or_else(
                || "nothing sent yet".to_owned(),
                |at| format!("last sent {}", report::ago(at, now))
            )
        ),
    }
    let (waiting, oldest): (i64, Option<i64>) = store.db.query_row(
        "SELECT count(*), min(occurred_at_ms) FROM events WHERE sent = 0",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    match oldest {
        None => println!("  waiting    nothing"),
        Some(oldest) => {
            let age_days = (now - oldest).max(0) / store::DAY_MS;
            println!(
                "  waiting    {waiting} events, the oldest from {}",
                report::ago(oldest, now)
            );
            if age_days >= WARN_DAYS {
                println!(
                    "  warning    the oldest waiting event is {age_days} days old. The server accepts events for \
                     {BACKFILL_DAYS} days, so sync within {} days or they are lost",
                    (BACKFILL_DAYS - age_days).max(0)
                );
            }
        }
    }
    print_held(store)?;
    if let Some(problem) = store.meta("problem")? {
        let when: i64 = store
            .meta("problem_ms")?
            .and_then(|s| s.parse().ok())
            .unwrap_or(now);
        let note = if sent_at.is_some_and(|at| at > when) {
            ", sending has worked since"
        } else {
            ""
        };
        println!("  problem    {problem} ({}{note})", report::ago(when, now));
    }
    let mut reasons = store.db.prepare(
        "SELECT rejected, count(*) FROM events WHERE sent = 1 AND rejected IS NOT NULL
         GROUP BY rejected ORDER BY count(*) DESC, rejected LIMIT 5",
    )?;
    let reasons: Vec<(String, i64)> = reasons
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    if !reasons.is_empty() {
        let total: i64 = reasons.iter().map(|(_, n)| n).sum();
        let listed: Vec<String> = reasons
            .iter()
            .map(|(reason, n)| format!("{n} \"{reason}\""))
            .collect();
        println!("  rejected   {total} by the server: {}", listed.join(", "));
    }
    let held_age = store.meta("held.age")?;
    let held_size = store.meta("held.size")?;
    if held_age.is_some() || held_size.is_some() {
        println!(
            "  paused work removed locally · {} expired · {} exceeded the size limit",
            held_age.as_deref().unwrap_or("0"),
            held_size.as_deref().unwrap_or("0")
        );
    }
    let (aged, sized) = store.dropped()?;
    if aged + sized > 0 {
        println!(
            "  dropped    {} unsent events deleted before they were sent: {aged} older than {BACKFILL_DAYS} \
             days, {sized} over the size limit. Each deletion left a gap record",
            aged + sized
        );
    }
    if store.paused()? {
        println!("  paused     work is held on this computer until `tandem resume`");
    }
    println!("{}", features::describe(store, now)?);
    update::status(store)?;
    for line in setup::describe_automatic(store, now)? {
        println!("{line}");
    }
    Ok(())
}

/// The desktop's input reading, from the running daemon. None when no daemon answers or it has no reading.
pub fn daemon_reading(store: &Store, prompt: bool) -> Option<Reading> {
    let code = std::fs::read_to_string(store.state.join("editor.code")).ok()?;
    let port = code.split(':').next()?.parse().ok()?;
    let pane = if prompt && store.meta("tmux_timing").ok().flatten().as_deref() == Some("on") {
        tmux::current()
    } else {
        None
    };
    idle::ask_daemon_reading(port, &local::Keys::of(store).admin, pane.as_deref())
}

/// A hook must never slow down, change or block the harness that calls it, whatever goes wrong here.
fn hook(state: Option<PathBuf>, source: &str) -> ExitCode {
    std::panic::set_hook(Box::new(|_| {}));
    let mut cursor_prompt = false;
    let mut ended = false;
    let mut marker = None;
    // Legacy harnesses always require exit zero. Only our own receipt-aware
    // adapters can use a process exit as a local delivery acknowledgement.
    let mut receipt = false;
    let mut outcome = 1u8;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<()> {
        let mut raw = Vec::new();
        std::io::stdin()
            .take(MAX_HOOK_INPUT + 1)
            .read_to_end(&mut raw)?;
        if source == "claude-status-pipe" {
            use std::io::Write;
            let mut output = std::io::stdout().lock();
            output.write_all(&raw)?;
            std::io::copy(&mut std::io::stdin().lock(), &mut output)?;
        }
        if raw.len() as u64 > MAX_HOOK_INPUT {
            bail!("too large");
        }
        let payload: Value = serde_json::from_slice(&raw)?;
        receipt = matches!(source, "pi" | "omp" | "opencode" | "kilo" | "amp" | "cline")
            && payload.get("tandem_receipt").is_some();
        cursor_prompt = payload["hook_event_name"] == "beforeSubmitPrompt";
        ended = payload["hookEventName"] == "Stop";
        let home = user_home()?;
        let state = state.unwrap_or_else(|| data_folder(&home).join("state"));
        marker = Some(state.join("hook-loss"));
        let now = now_ms();
        let store = Store::open(&state, &home)?;
        if matches!(source, "claude-status" | "claude-status-pipe") {
            if !store.paused()? && std::env::var_os("TANDEM_NO_LIMITS").is_none() {
                let windows = upload::claude_windows(&payload, now / 1000);
                let value = serde_json::to_string(&windows)?;
                if !windows.is_empty() && store.meta("claude_windows")?.as_deref() != Some(&value) {
                    store.set_meta("claude_windows", Some(&value))?;
                }
            }
            return Ok(());
        }
        let Some((from, payload)) = harness::canonical(&store, &home, source, payload)? else {
            return Ok(());
        };
        let source = from.as_str();
        let prompt = observe::is_prompt(source, &payload);
        let starting = source == "claude" && payload["hook_event_name"] == "SessionStart";
        if starting || prompt {
            setup::wake_remote(&store, &home);
        }
        if starting {
            return Ok(());
        }
        // Asked before taking the journal, so a slow answer doesn't hold up other hooks.
        let idle = observe::wants_input(&store, source, &payload)
            .then(|| daemon_reading(&store, prompt))
            .flatten();
        let generation = store.meta("review_epoch")?;
        let write = || {
            atomically(&store, || {
                // Never carry an in-flight observation across a remap or pause.
                anyhow::ensure!(
                    store.meta("review_epoch")? == generation,
                    "capture scope changed"
                );
                observe::deliver(&store, source, &payload, idle, now, receipt)
            })
        };
        outcome = match write() {
            Err(e)
                if receipt
                    && e.downcast_ref::<rusqlite::Error>()
                        .and_then(|e| e.sqlite_error_code())
                        == Some(rusqlite::ErrorCode::DatabaseBusy) =>
            {
                // Only retry the same stable receipt with the original time and inputs.
                store
                    .db
                    .busy_timeout(std::time::Duration::from_millis(750))?;
                write()?
            }
            result => result?,
        };
        Ok(())
    }));
    // Do not depend on the journal writer for reporting a journal failure.
    // No raw input is spooled. The bounded marker survives a daemon restart.
    if !matches!(result, Ok(Ok(())))
        && let Some(path) = marker
    {
        let _ = store::private_file(&path);
    }
    // Cursor, Gemini and Antigravity read a JSON answer. Everyone else must get no output at all.
    match source {
        "cursor" if cursor_prompt => println!("{{\"continue\": true}}"),
        // Antigravity's Stop answer must name a decision; anything but "continue" lets the agent stop.
        "antigravity" if ended => println!("{{\"decision\": \"stop\"}}"),
        "cursor" | "gemini" | "antigravity" => println!("{{}}"),
        _ => {}
    }
    if receipt {
        ExitCode::from(outcome)
    } else {
        ExitCode::SUCCESS
    }
}

/// A command that finished in a shell with Tandem's hook. Anything but a check ends here, and nothing is ever printed.
fn ran(state: Option<PathBuf>, exit: i64) {
    std::panic::set_hook(Box::new(|_| {}));
    let _ = std::panic::catch_unwind(|| -> Result<()> {
        let mut command = String::new();
        std::io::stdin()
            .take(MAX_COMMAND + 1)
            .read_to_string(&mut command)?;
        if command.len() as u64 > MAX_COMMAND {
            bail!("too long");
        }
        let Some(found) = checks::observed(&command, Some(exit)) else {
            return Ok(());
        };
        let home = user_home()?;
        let state = state.unwrap_or_else(|| data_folder(&home).join("state"));
        let folder = std::env::current_dir()?;
        let store = Store::open(&state, &home)?;
        let idle = daemon_reading(&store, false);
        atomically(&store, || {
            observe::shell(&store, found, &folder.to_string_lossy(), idle, now_ms())
        })
    });
}

fn runtime() -> Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?)
}

/// Whether this computer has been set up: setup's own copy of the program, or a journal it made.
fn set_up(ctx: &setup::Context) -> bool {
    ctx.program().is_file() || ctx.state.join("recorder.sqlite3").is_file()
}

/// What a double click runs, with no arguments at all: set this computer up, or say how it's going.
fn from_double_click() -> Result<bool> {
    let home = user_home()?;
    let data = data_folder(&home);
    let state = std::env::var_os("TANDEM_STATE").map_or_else(|| data.join("state"), PathBuf::from);
    let mut context = setup::Context::new(home.clone(), data.clone(), state.clone());
    // Older releases installed only the recorder. A new desktop download needs setup once.
    let missing_app =
        setup::desktop() && !context.tray().is_file() && setup::bundled_tray().is_some();
    if !set_up(&context) || missing_app {
        // There may be no terminal to read an answer from, so the questions setup would print aren't asked.
        // Changing other programs' settings still needs a yes, so that one is asked in a window, and without
        // an answer no tool is touched, then or later.
        let asked = std::io::stdin().is_terminal();
        let skip = if asked || allowed_in_a_window() {
            Vec::new()
        } else {
            setup::tool_names()
        };
        let declined = !skip.is_empty();
        return runtime()?.block_on(setup::setup(
            &mut context,
            setup::Options {
                yes: !asked,
                show_app: true,
                approve_codex_hooks: !declined,
                dry_run: false,
                only: Vec::new(),
                skip,
                auto_projects: true,
                repo_links: true,
                idle_check: true,
                tmux_timing: false,
                server: None,
                offline: false,
                auto_connect: declined.then_some(false),
            },
        ));
    }
    if context.tray().is_file() && setup::desktop() {
        std::process::Command::new(context.tray()).spawn()?;
        return Ok(true);
    }
    let store = Store::open(&state, &home)?;
    print_status(&store)?;
    if store.meta("server")?.is_none() {
        println!(
            "\nNothing has been sent yet. Run `tandem login` to pair this computer and see your time online."
        );
    }
    Ok(true)
}

/// Asks in a macOS dialog whether editors and coding agents may be connected. Anything but "Connect" is a no.
#[cfg(target_os = "macos")]
fn allowed_in_a_window() -> bool {
    const QUESTION: &str = r#"display dialog "Connect Tandem to the editors and coding agents on this Mac?

This installs Tandem’s integrations and approves its activity hooks in Codex if installed. Running tandem uninstall removes it." with title "Tandem" buttons {"Not now", "Connect"} default button "Not now""#;
    std::process::Command::new("/usr/bin/osascript")
        .args(["-e", QUESTION])
        .output()
        .is_ok_and(|answer| {
            answer.status.success()
                && String::from_utf8_lossy(&answer.stdout).contains("button returned:Connect")
        })
}

#[cfg(not(target_os = "macos"))]
fn allowed_in_a_window() -> bool {
    false
}

/// A double click on Windows opens a console window that closes the moment the program ends. In that case only,
/// keep it up long enough to read.
#[cfg(windows)]
fn hold_console() {
    use std::io::BufRead;
    println!("\nPress Enter to close this window.");
    let mut line = String::new();
    let _ = std::io::stdin().lock().read_line(&mut line);
}

#[cfg(not(windows))]
fn hold_console() {}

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
        Do::Aider { args } => {
            let status = feeds::aider(context(), &args)?;
            std::process::exit(status.code().unwrap_or(1));
        }
        Do::Mcp { project, command } => {
            let folder = project.canonicalize()?.to_string_lossy().into_owned();
            anyhow::ensure!(
                open()?.checkout(&folder)?.is_some(),
                "Choose a tracked MCP project."
            );
            let status = acp::run(context(), &command, Some(folder))?;
            std::process::exit(status.code().unwrap_or(1));
        }
        Do::Acp { command } => {
            let status = acp::run(context(), &command, None)?;
            std::process::exit(status.code().unwrap_or(1));
        }
        Do::Cloud { provider, remove } => {
            cloud::configure(&mut context(), &std::env::current_dir()?, provider, remove)?;
        }
        Do::Setup {
            yes,
            approve_codex_hooks,
            dry_run,
            only,
            skip,
            also_wakatime,
            no_auto_projects,
            no_repo_links,
            remote,
            no_tmux,
            server,
            offline,
            auto_connect,
            no_auto_connect,
        } => {
            let mut context = context();
            context.also_wakatime = also_wakatime;
            let options = setup::Options {
                yes,
                show_app: !yes,
                approve_codex_hooks: approve_codex_hooks || !yes,
                dry_run,
                only,
                skip,
                auto_projects: !no_auto_projects,
                repo_links: !no_repo_links,
                idle_check: !remote,
                tmux_timing: cfg!(unix) && remote && !no_tmux,
                server,
                offline,
                auto_connect: match (auto_connect, no_auto_connect) {
                    (true, _) => Some(true),
                    (_, true) => Some(false),
                    _ => None,
                },
            };
            return runtime()?.block_on(setup::setup(&mut context, options));
        }
        Do::Uninstall { yes, purge_data } => {
            return runtime()?.block_on(setup::uninstall(&mut context(), yes, purge_data));
        }
        Do::Doctor { sources_json } => {
            if sources_json {
                let context = context();
                let running = runtime()?.block_on(setup::alive(&context));
                setup::sources_json(&context, running)?;
                return Ok(true);
            }
            return runtime()?.block_on(setup::doctor(&context()));
        }
        Do::Login { server, history } => {
            let store = Mutex::new(open()?);
            let server = upload::pair_with(&upload::lock(&store), server.as_deref())?;
            let kept = runtime()?.block_on(login::login(
                &store,
                &server,
                history,
                login::WAIT,
                login::browser_wanted(),
                login::show,
            ))?;
            println!("Paired. The device key is kept in {kept}.");
            if history == Some(upload::History::Send) {
                println!("Earlier queued activity will be sent too.");
            }
            println!("Run `tandem sync` to send it now.");
        }
        Do::Pair {
            code,
            server,
            history,
        } => {
            let store = Mutex::new(open()?);
            let target = upload::pair_with(&upload::lock(&store), server.as_deref())?;
            let kept = runtime()?.block_on(upload::pair(&store, &target, &code, history))?;
            println!("Paired. The device key is kept in {kept}.");
            if history == Some(upload::History::Send) {
                println!("Earlier queued activity will be sent too.");
            }
            println!("Run `tandem sync` to send it now.");
        }
        Do::Unpair => {
            upload::unpair(&open()?)?;
            println!("Unpaired. Revoke this computer's key under Settings in your dashboard too.");
        }
        Do::Recovery {
            machine,
            desktop,
            scope,
            enable,
            disable,
            days,
            until,
        } => {
            let now = now_ms();
            let end = until.map_or(now, |time| time.timestamp_millis());
            let start = end - days * store::DAY_MS;
            if start < 0 || end > now {
                bail!("Choose a past window starting after 1970.");
            }
            if enable || disable || desktop {
                let store = open()?;
                if desktop {
                    if store.meta("presence_check")?.as_deref() == Some("off") {
                        bail!("T3 Desktop needs the recorder's local input check enabled.");
                    }
                    front::Front::open()
                        .and_then(|w| w.t3_focus())
                        .map_err(anyhow::Error::msg)?;
                }
                atomically(&store, || {
                    recovery::consent(&store, !disable)?;
                    if machine {
                        store.set_meta("machine_diagnostics", Some(&now.to_string()))?;
                    }
                    if desktop {
                        desktop::allow(&store)?;
                        if scope {
                            store.set_meta("t3_scope", Some("on"))?;
                        }
                    } else if disable {
                        // The transaction revokes the key even if the file is absent or read-only.
                        let _ = std::fs::remove_file(store.state.join("t3.code"));
                    }
                    Ok(())
                })?;
                if machine {
                    println!(
                        "Private machine diagnostics enabled. Use tandem recovery --disable to erase all recovery data."
                    );
                }
                println!(
                    "{}",
                    if desktop {
                        "Private T3 Desktop input estimates enabled. Use tandem doctor to check capture."
                    } else if enable {
                        "Private recovery enabled. Use the browser companion on a local T3 web tab to start capture."
                    } else {
                        "Private recovery disabled and its data deleted."
                    }
                );
            } else {
                println!(
                    "{}",
                    recovery::report(&state, tandem_engine::Span::new(start, end))?
                );
            }
        }
        Do::Continuity { days, until } => {
            let end = until.map_or_else(now_ms, |time| time.timestamp_millis());
            let start = end - days * store::DAY_MS;
            if start < 0 || end > now_ms() {
                bail!("Choose a past window starting after 1970.");
            }
            println!(
                "{}",
                continuity::replay(&state, tandem_engine::Span::new(start, end))?
            );
        }
        Do::Handoff {
            source,
            manual_file,
            condition,
            task,
            revision,
            check_json,
        } => {
            let store = open()?;
            let cwd = std::env::current_dir()?.canonicalize()?;
            let (project, checkout) = store
                .checkout(cwd.to_str().context("Unsupported folder name.")?)?
                .context("Run tandem handoff in a tracked project folder.")?;
            let target = report::Target {
                project: &project.id,
                checkout: &checkout,
                task: task.as_deref().unwrap_or_default(),
                source: source.as_deref(),
            };
            let mut revision = revision;
            let mut failed = false;
            if let Some(file) = check_json {
                let (rev, passed) = report::validate_json(&store, &target, &file)?;
                revision = Some(rev);
                failed = !passed;
            } else if let (Some(file), Some(condition)) = (manual_file, condition) {
                if !std::io::stdin().is_terminal() {
                    bail!("A manual check needs an interactive terminal.");
                }
                revision = Some(report::manual_check(
                    &store,
                    &target,
                    &file,
                    &condition,
                    |rev| {
                        eprintln!(
                            "Manual {condition} check · file revision {rev}\nTest this file within 10 minutes. Enter pass, fail or inconclusive. Press Enter to cancel. The result stays on this computer and adds no time."
                        );
                        let mut answer = String::new();
                        std::io::stdin().read_line(&mut answer)?;
                        Ok(answer.trim().to_owned())
                    },
                )?);
            }
            println!(
                "{}",
                report::handoff(
                    &store,
                    &project.id,
                    &checkout,
                    task.as_deref(),
                    source.as_deref(),
                    revision.as_deref()
                )?
            );
            if failed {
                bail!("JSON validation failed for the checked input.");
            }
        }
        Do::Status => print_status(&open()?)?,
        Do::Sync => {
            if open()?.meta("server")?.is_none() {
                bail!("this computer isn't paired. Run `tandem login` first");
            }
            // Make held rows due now without dropping their status before the retry succeeds.
            open()?.db.execute(
                "UPDATE events SET held_ms = 0 WHERE sent = 0 AND held_ms IS NOT NULL",
                [],
            )?;
            let sent = runtime()?.block_on(async {
                // The running recorder does it, so two uploads never run at once.
                if let Some(answer) = setup::ask_to_sync(&context()).await {
                    return answer;
                }
                let store = Mutex::new(open()?);
                let client = upload::client()?;
                let (total, wait) = upload::drain(&store, &client).await?;
                if let Some(time) = wait {
                    bail!(
                        "sent {total}; the server asked to wait {} s",
                        time.as_secs()
                    );
                }
                Ok(total as u64)
            })?;
            let waiting: i64 =
                open()?
                    .db
                    .query_row("SELECT count(*) FROM events WHERE sent = 0", [], |r| {
                        r.get(0)
                    })?;
            println!("Sent {sent} events.");
            print_held(&open()?)?;
            if waiting > 0 {
                println!("{waiting} are still waiting. `tandem status` says why.");
            }
        }
        Do::Update { check } => {
            let said = runtime()?.block_on(update::now(&open()?, &context(), check))?;
            println!("{said}");
        }
        Do::AutoUpdate { setting } => {
            let store = open()?;
            let value = if matches!(setting, Switch::On) {
                "on"
            } else {
                "off"
            };
            store.set_meta("auto_update", Some(value))?;
            update::status(&store)?;
        }
        Do::AutoConnect { setting } => {
            let store = open()?;
            let on = matches!(setting, Switch::On);
            store.set_meta("auto_connect", Some(if on { "on" } else { "off" }))?;
            println!(
                "{}",
                if on {
                    "Tools installed later are connected by themselves, about once an hour, when they are found."
                } else {
                    "Tools installed later are left alone. Connected tools stay connected."
                }
            );
        }
        Do::Connect { ref tool } | Do::Disconnect { ref tool }
            if matches!(tool.as_str(), "capy" | "pi-durable") =>
        {
            cloud::bundle(
                &mut context(),
                &std::env::current_dir()?,
                tool,
                matches!(cli.command, Do::Disconnect { .. }),
            )?;
        }
        Do::Connect { tool } => {
            let mut context = context();
            let store = open()?;
            println!("{}", setup::connect(&mut context, &store, &tool)?);
        }
        Do::Disconnect { tool } => {
            let mut context = context();
            let store = open()?;
            println!("{}", setup::disconnect(&mut context, &store, &tool)?);
        }
        Do::RepoLinks { setting } => {
            let store = open()?;
            let on = matches!(setting, Switch::On);
            store.set_meta("repo_links", Some(if on { "on" } else { "off" }))?;
            println!(
                "{}",
                if on {
                    "Repository links are sent. Each project's git remote is matched to a project on the server."
                } else {
                    "Repository links are not sent. Projects are matched by name, as before."
                }
            );
        }
        Do::Windows { setting } => {
            let store = open()?;
            let on = matches!(setting, Switch::On);
            store.set_meta("window_check", Some(if on { "on" } else { "off" }))?;
            println!(
                "{}",
                match front::Front::open() {
                    _ if !on => "The app in front is not looked at.".to_owned(),
                    Ok(_) =>
                        "Within a minute, input counts only with a terminal, an editor or an agent's app in \
                         front. App names stay on this computer and titles are never read."
                            .to_owned(),
                    Err(why) => format!("Saved, but it does nothing here: {why}."),
                }
            );
        }
        Do::Features { setting } => {
            let store = open()?;
            let now = now_ms();
            match setting {
                FeaturesSetting::On => {
                    if features::on(&store) {
                        println!(
                            "Features are on already. `tandem features status` says since when."
                        );
                    } else {
                        // The whole of a record is shown first: this command cannot switch anything on
                        // without the person reading past it.
                        features::disclose();
                        atomically(&store, || features::enable(&store, now))?;
                        println!(
                            "\nOn. Each prompt and each patch a hook already receives now adds one closed \
                             feature record."
                        );
                        println!("`tandem features off` stops it, and so does `tandem pause`.");
                    }
                }
                FeaturesSetting::Off => {
                    atomically(&store, || features::disable(&store, now))?;
                    println!(
                        "Off. No text is read for features again. Records already written hold no text, so \
                         they stay."
                    );
                }
                FeaturesSetting::Status => features::summary(&store, now)?,
            }
        }
        Do::Pause { for_ms } => {
            let store = open()?;
            let now = now_ms();
            atomically(&store, || {
                pause::pause(&store, now, for_ms.map(|ms| now + ms))
            })?;
            match for_ms {
                Some(ms) => println!("Paused for {}.", report::hours(ms)),
                None => println!("Paused until `tandem resume`."),
            }
            println!(
                "Work you do meanwhile stays on this computer. When you resume, you choose whether it counts."
            );
        }
        Do::Resume { add, drop } => {
            let store = open()?;
            let now = now_ms();
            let choice = match (add, drop) {
                (true, _) => Some(pause::Choice::Add),
                (_, true) => Some(pause::Choice::Drop),
                _ => None,
            };
            if choice.is_none()
                && let Some(held) = pause::held(&store, now)?
            {
                let what = match held.counted_ms {
                    ..60_000 => "Some work".to_owned(),
                    ms => format!("{} of work", report::hours(ms)),
                };
                bail!(
                    "{what} was held while paused. `tandem resume --add` counts it, `tandem resume --drop` deletes \
                     it."
                );
            }
            atomically(&store, || pause::resume(&store, now, choice))?;
            match choice {
                Some(pause::Choice::Add) => println!("Recording. The held work was added."),
                Some(pause::Choice::Drop) => println!("Recording. The held work was deleted."),
                None => println!("Recording."),
            }
        }
        Do::Widget => {
            let store = open()?;
            let now = now_ms();
            pause::tick_for_widget(&store, now)?;
            println!("{}", widget::state(&store, now)?);
        }
        Do::History { days } => println!("{}", history::state(&open()?, now_ms(), days)?),
        Do::Board { period } => {
            println!("{}", runtime()?.block_on(upload::board(&open()?, period))?)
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
            let checked = open()?.meta("window_check")?.as_deref() == Some("on");
            let mut front = checked.then(front::Front::open);
            for second in 0..=seconds {
                if second > 0 {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
                match monitor.read() {
                    Ok((reading, source)) => println!(
                        "{source}: idle {} ms{}{}",
                        reading.idle_ms,
                        match front.as_mut().map(|f| f.as_mut().map(front::Front::works)) {
                            None => "",
                            Some(Ok(Ok(true))) => ", a place you work in front",
                            Some(Ok(Ok(false))) => ", something else in front",
                            Some(_) => ", can't tell what is in front",
                        },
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
        Do::Daemon => {
            if runtime()?.block_on(local::serve(open()?, context()))? {
                // The listener is closed. Keep the same PID under Unix service managers.
                #[cfg(unix)]
                return Err(std::os::unix::process::CommandExt::exec(
                    std::process::Command::new(context().program())
                        .arg("--state")
                        .arg(&state)
                        .arg("daemon"),
                )
                .into());
                #[cfg(windows)]
                return runtime()?.block_on(setup::start(&context()));
            }
        }
        Do::Shell { shell } => print!(
            "{}",
            match shell {
                Shell::Bash => include_str!("shell/tandem.bash"),
                Shell::Zsh => include_str!("shell/tandem.zsh"),
                Shell::Fish => include_str!("shell/tandem.fish"),
            }
        ),
        Do::Hook { source, .. } => {
            let _ = hook(Some(state), &source);
        }
        Do::Ran { exit } => ran(Some(state), exit),
    }
    Ok(true)
}

fn main() -> ExitCode {
    // A browser starts us this way. Nothing else may run first, and the arguments aren't commands.
    let args: Vec<OsString> = std::env::args_os().collect();
    if native::invoked(&args) {
        return native::serve();
    }
    // No arguments at all is a double click, not a command line.
    if args.len() <= 1 {
        let done = from_double_click();
        hold_console();
        return match done {
            Ok(true) => ExitCode::SUCCESS,
            Ok(false) => ExitCode::FAILURE,
            Err(error) => {
                eprintln!("tandem: {error:#}");
                ExitCode::FAILURE
            }
        };
    }
    let cli = Cli::parse();
    if let Do::Hook { source, .. } = &cli.command {
        return hook(cli.state.clone(), source);
    }
    if let Do::Ran { exit } = &cli.command {
        ran(cli.state.clone(), *exit);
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
