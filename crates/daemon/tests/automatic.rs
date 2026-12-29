// SPDX-License-Identifier: AGPL-3.0-only
//! Tools that turn up after setup are connected by the recorder itself, only when the person agreed, and never a
//! tool they skipped, disconnected or left alone. Runs the real `tandem` in a throwaway home folder.
#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Each test starts recorders on the default port, so only one runs at a time.
static SERIAL: Mutex<()> = Mutex::new(());

struct Machine {
    root: PathBuf,
    home: PathBuf,
    state: PathBuf,
    _serial: MutexGuard<'static, ()>,
}

impl Machine {
    fn new(name: &str) -> Self {
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("{name}-{}", uuid::Uuid::new_v4().simple()));
        let home = root.join("home");
        std::fs::create_dir_all(home.join("code/app/.git")).unwrap();
        std::fs::create_dir_all(root.join("bin")).unwrap();
        let home = home.canonicalize().unwrap();
        let state = home.join(".local/share/tandem/state");
        let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        Machine {
            root,
            home,
            state,
            _serial: serial,
        }
    }

    fn command(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tandem"));
        // Nothing from the real environment: no tool is found on PATH, and the journal keeps the device key.
        command
            .env_clear()
            .env("HOME", &self.home)
            .env("TANDEM_HOME", self.home.join(".local/share/tandem"))
            .env("PATH", self.root.join("bin"))
            .args(arguments);
        command
    }

    fn ok(&self, arguments: &[&str]) -> String {
        let done = self.command(arguments).output().unwrap();
        let text = String::from_utf8_lossy(&done.stdout).into_owned()
            + &String::from_utf8_lossy(&done.stderr);
        assert!(done.status.success(), "{arguments:?}: {text}");
        text
    }

    /// The output of a command that may fail on purpose, such as `doctor` with no recorder running.
    fn said(&self, arguments: &[&str]) -> String {
        let done = self.command(arguments).output().unwrap();
        String::from_utf8_lossy(&done.stdout).into_owned() + &String::from_utf8_lossy(&done.stderr)
    }

    /// Starts the recorder in the foreground, as the sign-in entry does. Its log goes to a file in the test folder.
    fn daemon(&self) -> Child {
        let log = std::fs::File::create(self.root.join("daemon.log")).unwrap();
        self.command(&[])
            .args(["--state"])
            .arg(&self.state)
            .arg("daemon")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .unwrap()
    }

    /// Stops every recorder serving this journal, including one setup started in the background.
    fn stop_recorders(&self) {
        let state = self.state.to_string_lossy().into_owned();
        for entry in std::fs::read_dir("/proc").unwrap().flatten() {
            let Ok(raw) = std::fs::read(entry.path().join("cmdline")) else {
                continue;
            };
            let args: Vec<String> = raw
                .split(|b| *b == 0)
                .map(|a| String::from_utf8_lossy(a).into_owned())
                .collect();
            if args.iter().any(|a| a == "daemon") && args.iter().any(|a| *a == state) {
                let _ = Command::new("kill")
                    .arg("-TERM")
                    .arg(entry.file_name())
                    .status();
            }
        }
        std::thread::sleep(Duration::from_millis(500));
    }

    fn codex_hooks(&self) -> PathBuf {
        self.home.join(".codex/hooks.json")
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.root.join("daemon.log")).unwrap_or_default()
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        self.stop_recorders();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Waits for `path` to appear. Returns whether it did.
fn appears(path: &Path, within: Duration) -> bool {
    let deadline = Instant::now() + within;
    while !path.exists() {
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    true
}

/// Lets a freshly started recorder run its startup check. The check is the only one that runs in this window.
fn let_the_recorder_check() {
    std::thread::sleep(Duration::from_secs(4));
}

#[test]
fn with_consent_off_a_tool_that_appears_later_is_left_alone() {
    let machine = Machine::new("auto-off");
    let setup = machine.ok(&["setup", "--yes", "--offline", "--no-auto-connect"]);
    assert!(setup.contains("auto-connect"), "{setup}");
    assert!(machine.ok(&["status"]).contains("auto       off"));
    // A later setup keeps that no.
    machine.ok(&["setup", "--yes", "--offline"]);
    assert!(machine.ok(&["status"]).contains("auto       off"));
    machine.stop_recorders();
    std::fs::create_dir_all(machine.home.join(".codex")).unwrap();
    let mut daemon = machine.daemon();
    let_the_recorder_check();
    let _ = daemon.kill();
    let _ = daemon.wait();
    assert!(!machine.codex_hooks().exists(), "nothing was connected");
}

#[test]
fn a_setup_that_was_not_told_otherwise_connects_tools_installed_later() {
    let machine = Machine::new("auto-default");
    machine.ok(&["setup", "--yes", "--offline"]);
    assert!(machine.ok(&["status"]).contains("auto       on"));
    machine.stop_recorders();
    std::fs::create_dir_all(machine.home.join(".codex")).unwrap();
    let mut daemon = machine.daemon();
    let connected = appears(&machine.codex_hooks(), Duration::from_secs(20));
    let _ = daemon.kill();
    let _ = daemon.wait();
    assert!(connected, "{}", machine.log());
}

#[test]
fn with_consent_a_new_tool_is_connected_once_and_then_stays_as_it_is() {
    let machine = Machine::new("auto-on");
    machine.ok(&["setup", "--yes", "--offline", "--auto-connect"]);
    machine.stop_recorders();
    std::fs::create_dir_all(machine.home.join(".codex")).unwrap();
    let mut daemon = machine.daemon();
    assert!(
        appears(&machine.codex_hooks(), Duration::from_secs(20)),
        "{}",
        machine.log()
    );
    let _ = daemon.kill();
    let _ = daemon.wait();
    let first = std::fs::read_to_string(machine.codex_hooks()).unwrap();
    assert!(first.contains("hook codex --managed"));

    let status = machine.ok(&["status"]);
    assert!(status.contains("connected itself"), "{status}");
    assert!(status.contains("tandem disconnect codex"), "{status}");
    assert!(machine.said(&["doctor"]).contains("auto-connected"));

    // Another start finds it connected already, and changes nothing.
    let mut daemon = machine.daemon();
    let_the_recorder_check();
    let _ = daemon.kill();
    let _ = daemon.wait();
    assert_eq!(
        std::fs::read_to_string(machine.codex_hooks()).unwrap(),
        first
    );
}

#[test]
fn a_tool_disconnected_by_hand_or_by_command_is_never_added_again() {
    let machine = Machine::new("auto-disconnect");
    machine.ok(&["setup", "--yes", "--offline", "--auto-connect"]);
    machine.stop_recorders();
    std::fs::create_dir_all(machine.home.join(".codex")).unwrap();
    let mut daemon = machine.daemon();
    assert!(appears(&machine.codex_hooks(), Duration::from_secs(20)));
    let _ = daemon.kill();
    let _ = daemon.wait();

    let undone = machine.ok(&["disconnect", "codex"]);
    assert!(
        undone.contains("won't connect it by itself again"),
        "{undone}"
    );
    assert!(!machine.codex_hooks().exists());

    let mut daemon = machine.daemon();
    let_the_recorder_check();
    let _ = daemon.kill();
    let _ = daemon.wait();
    assert!(
        !machine.codex_hooks().exists(),
        "disconnected tools stay disconnected"
    );
    assert!(machine.said(&["doctor"]).contains("not connected"));
}

#[test]
fn a_tool_skipped_at_setup_is_never_connected_by_itself() {
    let machine = Machine::new("auto-skip");
    machine.ok(&[
        "setup",
        "--yes",
        "--offline",
        "--auto-connect",
        "--skip",
        "codex",
    ]);
    machine.stop_recorders();
    std::fs::create_dir_all(machine.home.join(".codex")).unwrap();
    let mut daemon = machine.daemon();
    let_the_recorder_check();
    let _ = daemon.kill();
    let _ = daemon.wait();
    assert!(!machine.codex_hooks().exists());
}

#[test]
fn a_paused_recorder_connects_nothing_until_it_is_resumed() {
    let machine = Machine::new("auto-pause");
    machine.ok(&["setup", "--yes", "--offline", "--auto-connect"]);
    machine.ok(&["pause"]);
    machine.stop_recorders();
    std::fs::create_dir_all(machine.home.join(".codex")).unwrap();
    let mut daemon = machine.daemon();
    let_the_recorder_check();
    let _ = daemon.kill();
    let _ = daemon.wait();
    assert!(!machine.codex_hooks().exists(), "paused: nothing connected");

    machine.ok(&["resume"]);
    let mut daemon = machine.daemon();
    assert!(
        appears(&machine.codex_hooks(), Duration::from_secs(20)),
        "{}",
        machine.log()
    );
    let _ = daemon.kill();
    let _ = daemon.wait();
}

#[test]
fn the_setting_can_be_turned_off_and_on_by_command() {
    let machine = Machine::new("auto-switch");
    machine.ok(&["setup", "--yes", "--offline", "--auto-connect"]);
    assert!(machine.ok(&["status"]).contains("auto       on"));
    machine.ok(&["auto-connect", "off"]);
    assert!(machine.ok(&["status"]).contains("auto       off"));
    machine.ok(&["auto-connect", "on"]);
    assert!(machine.ok(&["status"]).contains("auto       on"));
}

#[test]
fn uninstall_turns_the_setting_off_before_anything_is_removed() {
    let machine = Machine::new("auto-uninstall");
    machine.ok(&["setup", "--yes", "--offline", "--auto-connect"]);
    machine.ok(&["uninstall", "--yes"]);
    assert!(machine.ok(&["status"]).contains("auto       off"));
}

#[test]
fn connecting_one_tool_leaves_the_others_and_the_settings_alone() {
    let machine = Machine::new("auto-connect-one");
    machine.ok(&["setup", "--yes", "--offline", "--auto-connect"]);
    machine.ok(&["repo-links", "off"]);
    machine.stop_recorders();
    std::fs::create_dir_all(machine.home.join(".codex")).unwrap();
    std::fs::create_dir_all(machine.home.join(".gemini")).unwrap();
    machine.ok(&["disconnect", "codex"]);
    assert!(
        machine
            .ok(&["connect", "codex"])
            .contains("Connected Codex")
    );
    assert!(machine.codex_hooks().exists());
    assert!(!machine.home.join(".gemini/settings.json").exists());
    let status = machine.ok(&["status"]);
    assert!(status.contains("auto       on"), "{status}");
    assert!(machine.said(&["doctor"]).contains("repo links off"));
}

#[test]
fn an_unknown_tool_is_refused_by_disconnect() {
    let machine = Machine::new("auto-unknown");
    machine.ok(&["setup", "--yes", "--offline"]);
    let done = machine.command(&["disconnect", "nope"]).output().unwrap();
    assert!(!done.status.success());
    assert!(String::from_utf8_lossy(&done.stderr).contains("choose from"));
}
