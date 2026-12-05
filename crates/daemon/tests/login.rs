// SPDX-License-Identifier: AGPL-3.0-only
//! `tandem login` and `tandem pair` through the real binary, in a throwaway home folder. A fake browser opener on
//! PATH records what it was asked to open, so no real browser ever starts.

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Machine {
    root: PathBuf,
    home: PathBuf,
}

impl Machine {
    fn new(name: &str) -> Self {
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("{name}-{}", uuid::Uuid::new_v4().simple()));
        let home = root.join("home");
        std::fs::create_dir_all(home.join("code/app/.git")).unwrap();
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        // The only opener on PATH: it writes the address it was given, one per line, and opens nothing.
        let opener = bin.join("xdg-open");
        std::fs::write(
            &opener,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$1\" >> '{}'\n",
                root.join("opened").display()
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&opener, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        Machine {
            home: home.canonicalize().unwrap(),
            root,
        }
    }

    fn command(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tandem"));
        command
            .env_clear()
            .env("HOME", &self.home)
            .env("TANDEM_HOME", self.home.join(".local/share/tandem"))
            .env("PATH", self.root.join("bin"))
            .args(arguments);
        command
    }

    fn opened(&self) -> Vec<String> {
        std::fs::read_to_string(self.root.join("opened"))
            .map(|t| t.lines().map(str::to_owned).collect())
            .unwrap_or_default()
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Starts `tandem login` and reads its output until the address appears. The sign-in then waits for a browser that
/// never answers, so the caller stops it.
fn start_login(machine: &Machine, server: &str, no_browser: bool) -> (Child, String) {
    let mut command = machine.command(&["login", "--server", server]);
    if no_browser {
        command.env("TANDEM_NO_BROWSER", "1");
    }
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let line = lines
            .next()
            .expect("login ended before showing its address")
            .unwrap();
        if line.contains("/pair?") {
            return (child, line.trim().to_owned());
        }
        assert!(Instant::now() < deadline, "no address shown: {line}");
    }
}

fn parse(address: &str) -> url::Url {
    url::Url::parse(address.trim()).expect("a URL")
}

/// The address built into the recorder, which is where a computer pairs when nothing else says where. Read the
/// same way the program reads it, so a build with `TANDEM_DEFAULT_SERVER` set still passes.
fn hosted() -> String {
    option_env!("TANDEM_DEFAULT_SERVER")
        .unwrap_or("https://tandem-v3-lrsi2z5jhq-uc.a.run.app")
        .to_owned()
}

/// Runs `tandem login` with no server of its own, reads the address it shows and stops it there. Nothing is sent
/// anywhere: the sign-in only waits for a browser that never answers.
fn shown(machine: &Machine, arguments: &[&str], vars: &[(&str, &str)]) -> String {
    let mut command = machine.command(arguments);
    command.env("TANDEM_NO_BROWSER", "1").stdin(Stdio::null());
    for (name, value) in vars {
        command.env(name, value);
    }
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut address = String::new();
    for line in lines.by_ref() {
        let line = line.unwrap();
        if line.contains("/pair?") {
            address = line.trim().to_owned();
            break;
        }
        assert!(Instant::now() < deadline, "no address shown: {line}");
    }
    assert!(
        !address.is_empty(),
        "login ended before showing its address"
    );
    let _ = child.kill();
    let _ = child.wait();
    address
}

#[test]
fn login_shows_a_pairing_address_with_port_state_and_challenge() {
    let machine = Machine::new("login-shows");
    let (mut child, address) = start_login(&machine, "https://tandem.test", true);
    let url = parse(&address);
    assert_eq!(url.origin().ascii_serialization(), "https://tandem.test");
    assert_eq!(url.path(), "/pair");
    let query = |name: &str| {
        url.query_pairs()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.into_owned())
            .unwrap_or_default()
    };
    let port: u16 = query("port").parse().expect("an integer port");
    assert!(port >= 1024, "{port}");
    assert_eq!(query("state").len(), 43);
    assert_eq!(query("challenge").len(), 43);
    assert!(!query("platform").is_empty());
    assert!(
        !address.contains("verifier"),
        "the verifier never leaves the computer"
    );
    let _ = child.kill();
    let _ = child.wait();
}

#[test]
fn the_browser_opens_with_the_address_as_one_argument() {
    let machine = Machine::new("login-opens");
    let (mut child, address) = start_login(&machine, "https://tandem.test", false);
    let deadline = Instant::now() + Duration::from_secs(10);
    while machine.opened().is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(machine.opened(), vec![address], "one argument, unchanged");
}

#[test]
fn tandem_no_browser_opens_nothing() {
    let machine = Machine::new("login-quiet");
    let (mut child, address) = start_login(&machine, "https://tandem.test", true);
    std::thread::sleep(Duration::from_millis(500));
    let _ = child.kill();
    let _ = child.wait();
    assert!(address.contains("/pair?"));
    assert!(machine.opened().is_empty(), "{:?}", machine.opened());
}

#[test]
fn only_https_or_this_computer_can_sign_in() {
    let machine = Machine::new("login-servers");
    for server in ["http://example.com", "https://user:pw@example.com", "nope"] {
        let done = machine
            .command(&["login", "--server", server])
            .output()
            .unwrap();
        assert!(!done.status.success(), "{server}");
        assert!(machine.opened().is_empty());
    }
    // Nothing given and none remembered: the address built into the program is used, and nothing opens.
    let default = shown(&machine, &["login"], &[]);
    assert!(default.starts_with(&hosted()), "{default}");
    // TANDEM_SERVER replaces it, which is how a test keeps off the real service.
    let over = shown(
        &machine,
        &["login"],
        &[("TANDEM_SERVER", "https://self.test")],
    );
    assert!(over.starts_with("https://self.test/pair?"), "{over}");
    // `tandem pair` resolves the server the same way. A bad address fails the check before anything is sent.
    let done = machine
        .command(&["pair", "tdp_code"])
        .env("TANDEM_SERVER", "not a server")
        .output()
        .unwrap();
    assert!(!done.status.success());
    let text = String::from_utf8_lossy(&done.stderr).into_owned();
    assert!(text.contains("isn't a server address"), "{text}");
    assert!(machine.opened().is_empty(), "{:?}", machine.opened());
}

#[test]
fn setup_checks_the_server_before_it_changes_anything() {
    let machine = Machine::new("login-setup");
    let done = machine
        .command(&["setup", "--yes", "--server", "http://example.com"])
        .output()
        .unwrap();
    assert!(!done.status.success());
    assert!(!machine.home.join(".local/share/tandem").exists());
    assert!(!machine.home.join(".config/autostart").exists());
}

#[test]
fn pairing_by_hand_still_works_and_says_when_to_use_it() {
    let machine = Machine::new("pair-hand");
    let done = machine
        .command(&["pair", "tdp_code", "--server", "http://example.com"])
        .output()
        .unwrap();
    assert!(!done.status.success());
    let help = machine.command(&["pair", "--help"]).output().unwrap();
    let text = String::from_utf8_lossy(&help.stdout);
    assert!(text.contains("SSH"), "{text}");
}
