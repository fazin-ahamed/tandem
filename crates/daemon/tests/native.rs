// SPDX-License-Identifier: AGPL-3.0-only
//! The browser host, run as the real `tandem` binary: framed stdio, refused requests, browser manifests, and one
//! end-to-end preview and research check against a running recorder. Every test uses a throwaway home folder.
#![cfg(target_os = "linux")]

use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

const CHROME: &str = "chrome-extension://mckigbklgahfapgccbfcojpppngappjd/";
const FIREFOX: &str = "tandem@fazin.surf";

struct Machine {
    root: PathBuf,
    home: PathBuf,
    project: PathBuf,
}

impl Machine {
    fn new(name: &str) -> Self {
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("{name}-{}", uuid::Uuid::new_v4().simple()));
        let home = root.join("home");
        let project = home.join("code/app");
        std::fs::create_dir_all(project.join(".git")).unwrap();
        std::fs::create_dir_all(root.join("bin")).unwrap();
        Machine {
            home: home.canonicalize().unwrap(),
            project: project.canonicalize().unwrap(),
            root,
        }
    }

    fn state(&self) -> PathBuf {
        self.home.join(".local/share/tandem/state")
    }

    /// The real binary with nothing from the real environment: no tool on PATH, a throwaway journal.
    fn command(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tandem"));
        command
            .env_clear()
            .env(
                "DBUS_SYSTEM_BUS_ADDRESS",
                "unix:path=/nonexistent/tandem-test-bus",
            )
            .env("HOME", &self.home)
            .env("TANDEM_HOME", self.home.join(".local/share/tandem"))
            .env("TANDEM_STATE", self.state())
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

    /// A fake `gdbus` that answers the desktop's idle time from a file, so each test sets how long input has been idle.
    fn idle_desktop(&self, ms: u64) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let file = self.root.join("idle-ms");
        std::fs::write(&file, format!("{ms}\n")).unwrap();
        let gdbus = self.root.join("bin/gdbus");
        std::fs::write(
            &gdbus,
            format!(
                "#!/bin/sh\nread -r ms < '{}'\necho \"(uint64 $ms,)\"\n",
                file.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&gdbus, std::fs::Permissions::from_mode(0o755)).unwrap();
        file
    }

    fn daemon(&self) -> Child {
        let log = std::fs::File::create(self.root.join("daemon.log")).unwrap();
        self.command(&["daemon"])
            // No compositor answers here, so the recorder asks GNOME, which the fake answers.
            .env("WAYLAND_DISPLAY", "tandem-test-none")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .unwrap()
    }

    fn journal(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(self.state().join("recorder.sqlite3")).unwrap()
    }

    /// Runs `tandem` with stdout and stderr captured, whether it succeeds or not.
    fn said(&self, arguments: &[&str]) -> String {
        let done = self.command(arguments).output().unwrap();
        String::from_utf8_lossy(&done.stdout).into_owned() + &String::from_utf8_lossy(&done.stderr)
    }

    /// Gives the recorder its own port, so tests never share the default one.
    fn own_port(&self, port: u16) {
        self.journal()
            .execute(
                "INSERT OR REPLACE INTO meta (key, value) VALUES ('port', ?1)",
                [port.to_string()],
            )
            .unwrap();
    }

    /// The payload of every event of one type, in order.
    fn events(&self, event_type: &str) -> Vec<Value> {
        let db = self.journal();
        let mut statement = db
            .prepare("SELECT body FROM events WHERE event_type = ?1 ORDER BY seq")
            .unwrap();
        statement
            .query_map([event_type], |r| r.get::<_, String>(0))
            .unwrap()
            .map(|b| serde_json::from_str::<Value>(&b.unwrap()).unwrap()["payload"].clone())
            .collect()
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Starts the host as a browser would, writes each message framed, closes its input, and reads the framed replies.
fn host(machine: &Machine, argv: &[&str], messages: &[Vec<u8>]) -> (Output, Vec<Value>) {
    let mut child = machine
        .command(&[])
        .args(argv)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    for message in messages {
        // The host may have stopped on a refused frame, which is expected here.
        let _ = stdin.write_all(message);
    }
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    let replies = replies(&output.stdout);
    (output, replies)
}

fn frame(body: &[u8]) -> Vec<u8> {
    let mut framed = (body.len() as u32).to_ne_bytes().to_vec();
    framed.extend_from_slice(body);
    framed
}

fn replies(mut bytes: &[u8]) -> Vec<Value> {
    let mut out = Vec::new();
    while bytes.len() >= 4 {
        let length = u32::from_ne_bytes(bytes[..4].try_into().unwrap()) as usize;
        let body = &bytes[4..4 + length];
        out.push(serde_json::from_slice(body).expect("replies are JSON"));
        bytes = &bytes[4 + length..];
    }
    assert!(bytes.is_empty(), "stdout holds only whole frames");
    out
}

#[test]
fn only_our_extensions_start_the_host_and_anything_else_prints_nothing_to_stdout() {
    let machine = Machine::new("native-id");
    let other = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/";
    let (output, replies) = host(&machine, &[other], &[frame(br#"{"v":1,"type":"status"}"#)]);
    assert!(!output.status.success());
    assert!(
        output.stdout.is_empty(),
        "stdout must stay silent: {:?}",
        output.stdout
    );
    assert!(replies.is_empty());
    let (output, _) = host(&machine, &["tandem@other.org", "/tmp/x.json"], &[]);
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
}

#[test]
fn status_is_answered_in_frames_for_chrome_and_firefox_starts() {
    let machine = Machine::new("native-status");
    let status = frame(br#"{"v":1,"type":"status"}"#);
    let (output, replies) = host(&machine, &[CHROME], std::slice::from_ref(&status));
    assert!(output.status.success());
    assert_eq!(
        replies,
        [json!({"v": 1, "ok": true, "paired": false, "paused": false})]
    );

    // Firefox passes the manifest path and the extension ID.
    let manifest = machine.root.join("surf.fazin.tandem.json");
    let (output, replies) = host(&machine, &[manifest.to_str().unwrap(), FIREFOX], &[status]);
    assert!(output.status.success());
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0]["ok"], true);
}

#[test]
fn bad_messages_get_bad_request_and_the_host_keeps_reading_until_one_is_too_large() {
    let machine = Machine::new("native-bad");
    let messages = [
        frame(b"{not json"),
        frame(br#"{"v":2,"type":"status"}"#),
        frame(br#"{"v":1,"type":"status","extra":true}"#),
        frame(br#"{"v":1,"type":"status"}"#),
        // Larger than the cap: refused without being read, so the host stops there.
        ((4097u32).to_ne_bytes()).to_vec(),
        frame(br#"{"v":1,"type":"status"}"#),
    ];
    let (output, replies) = host(&machine, &[CHROME], &messages);
    assert!(output.status.success());
    let refused = json!({"v": 1, "ok": false, "reason": "bad_request"});
    assert_eq!(replies.len(), 5, "{replies:?}");
    assert_eq!(
        &replies[..3],
        [refused.clone(), refused.clone(), refused.clone()]
    );
    assert_eq!(replies[3]["ok"], true);
    assert_eq!(replies[4], refused);
}

#[test]
fn a_message_cut_short_gets_no_reply_and_ends_quietly() {
    let machine = Machine::new("native-cut");
    let mut cut = 40u32.to_ne_bytes().to_vec();
    cut.extend_from_slice(b"{\"v\":1,\"typ");
    let (output, replies) = host(&machine, &[CHROME], &[cut]);
    assert!(output.status.success());
    assert!(output.stdout.is_empty());
    assert!(replies.is_empty());
}

#[test]
fn setup_writes_manifests_only_for_browsers_present_and_uninstall_removes_them() {
    let machine = Machine::new("native-setup");
    // Chrome and Firefox are installed here, Chromium and the others are not.
    std::fs::create_dir_all(machine.home.join(".config/google-chrome")).unwrap();
    std::fs::create_dir_all(machine.home.join(".mozilla/firefox")).unwrap();
    let chrome = machine
        .home
        .join(".config/google-chrome/NativeMessagingHosts/surf.fazin.tandem.json");
    let firefox = machine
        .home
        .join(".mozilla/native-messaging-hosts/surf.fazin.tandem.json");
    let chromium = machine
        .home
        .join(".config/chromium/NativeMessagingHosts/surf.fazin.tandem.json");

    let listed = machine.ok(&["setup", "--dry-run", "--offline", "--only", "browser"]);
    assert!(listed.contains("Google Chrome, Firefox"), "{listed}");
    assert!(!chrome.exists(), "a dry run changes nothing");

    machine.ok(&["setup", "--yes", "--offline", "--only", "browser"]);
    let manifest: Value = serde_json::from_str(&std::fs::read_to_string(&chrome).unwrap()).unwrap();
    assert_eq!(manifest["name"], "surf.fazin.tandem");
    assert_eq!(manifest["type"], "stdio");
    assert_eq!(manifest["allowed_origins"], json!([CHROME]));
    assert_eq!(
        manifest["path"].as_str().unwrap(),
        machine
            .home
            .join(".local/share/tandem/bin/tandem")
            .to_str()
            .unwrap()
    );
    let firefox_manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(&firefox).unwrap()).unwrap();
    assert_eq!(firefox_manifest["allowed_extensions"], json!([FIREFOX]));
    assert!(firefox_manifest.get("allowed_origins").is_none());
    assert!(!chromium.exists(), "no profile, no manifest");
    assert!(
        machine
            .ok(&["doctor"])
            .contains("Chrome, Chromium, Edge, Brave and Firefox")
    );

    machine.ok(&["uninstall", "--yes"]);
    assert!(!chrome.exists());
    assert!(!firefox.exists());
}

/// A listener in a child process, so it has a working folder of its own. Started by `preview_belongs_to_its_folder`.
#[test]
#[ignore = "started as a child process by the test below"]
fn child_listener() {
    let Ok(bind) = std::env::var("TANDEM_TEST_LISTEN") else {
        return;
    };
    let _listener = std::net::TcpListener::bind(bind).unwrap();
    std::thread::sleep(Duration::from_secs(120));
}

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn serve_in(folder: &Path, port: u16) -> Server {
    let child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child_listener", "--ignored", "--test-threads=1"])
        .env("TANDEM_TEST_LISTEN", format!("127.0.0.1:{port}"))
        .current_dir(folder)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    for _ in 0..400 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    Server(child)
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn wait_for(path: &Path) {
    let until = Instant::now() + Duration::from_secs(10);
    while !path.exists() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(path.exists(), "the recorder never started");
}

fn activity(kind: &str, extra: Value) -> Vec<u8> {
    let mut value =
        json!({"v": 1, "type": "activity", "kind": kind, "ms": 15000, "interaction_age_ms": 1000});
    for (k, v) in extra.as_object().unwrap() {
        value[k] = v.clone();
    }
    frame(value.to_string().as_bytes())
}

fn reason(reply: &Value) -> Value {
    reply["reason"].clone()
}

#[test]
fn preview_and_research_end_to_end_through_a_running_recorder() {
    let machine = Machine::new("native-e2e");
    let idle = machine.idle_desktop(2_000);
    machine.ok(&["add", machine.project.to_str().unwrap()]);
    let recorder = free_port();
    machine.own_port(recorder);
    let mut daemon = machine.daemon();
    wait_for(&machine.state().join("editor.code"));
    let port = free_port();
    let _server = serve_in(&machine.project, port);
    let preview = activity("preview", json!({"port": port}));

    // Your own input, seen by the desktop and the tab: the preview is credited to the project it serves.
    let (_, replies) = host(&machine, &[CHROME], std::slice::from_ref(&preview));
    assert_eq!(
        replies,
        [json!({"v": 1, "ok": true, "recorded": true, "reason": null})]
    );
    let spans = machine.events("human.activity.span");
    let preview_span = spans
        .iter()
        .find(|e| e["surface"] == "preview")
        .expect("a preview span");
    assert_eq!(preview_span["activity"], "test");
    let stored: Vec<Value> = machine
        .journal()
        .prepare("SELECT body FROM events WHERE source = 'browser'")
        .unwrap()
        .query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(|b| serde_json::from_str(&b.unwrap()).unwrap())
        .collect();
    // The journal holds only the span's surface and activity, never the port, URL or title.
    assert_eq!(stored.len(), 1);
    assert_eq!(
        stored[0]["payload"],
        json!({"surface": "preview", "activity": "test"})
    );

    // A tab the person left open, with no input for a minute: nothing is recorded.
    let stale = activity(
        "preview",
        json!({"port": port, "interaction_age_ms": 60_000}),
    );
    let (_, replies) = host(&machine, &[CHROME], &[stale]);
    assert_eq!(reason(&replies[0]), "idle");

    // The desktop reports a minute of idle time: the tab's own input doesn't count.
    std::fs::write(&idle, "60000\n").unwrap();
    let (_, replies) = host(&machine, &[CHROME], std::slice::from_ref(&preview));
    assert_eq!(reason(&replies[0]), "idle");
    std::fs::write(&idle, "2000\n").unwrap();

    // Research with no typing in any project nearby: no credit, whatever the tab says.
    let docs = activity("research", json!({"category": "docs"}));
    let (_, replies) = host(&machine, &[CHROME], std::slice::from_ref(&docs));
    assert_eq!(reason(&replies[0]), "no_project");

    // You type a prompt in the project, then read the docs: the slice belongs to that project.
    let mut hook = machine
        .command(&["hook", "claude"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let prompt = json!({"hook_event_name": "UserPromptSubmit", "session_id": "s1",
        "cwd": machine.project, "prompt": "read the docs"});
    hook.stdin
        .take()
        .unwrap()
        .write_all(prompt.to_string().as_bytes())
        .unwrap();
    assert!(hook.wait().unwrap().success());
    let (_, replies) = host(&machine, &[CHROME], std::slice::from_ref(&docs));
    assert_eq!(
        replies,
        [json!({"v": 1, "ok": true, "recorded": true, "reason": null})]
    );
    assert!(
        machine
            .events("human.activity.span")
            .iter()
            .any(|e| e["surface"] == "research")
    );

    // A paused recorder records nothing: it holds the activity apart and says it is paused.
    machine.ok(&["pause"]);
    let (_, replies) = host(&machine, &[CHROME], &[preview]);
    assert_eq!(reason(&replies[0]), "paused");
    machine.ok(&["resume", "--drop"]);

    // The recorder's own port is never a project, even with a listener in a project on it.
    let own = activity("preview", json!({"port": recorder}));
    let (_, replies) = host(&machine, &[CHROME], &[own]);
    assert_eq!(reason(&replies[0]), "no_project");

    // Asked about the desktop's idle time with no recorder running, the host says it can't tell.
    let _ = daemon.kill();
    let _ = daemon.wait();
    let (_, replies) = host(
        &machine,
        &[CHROME],
        &[activity("preview", json!({"port": port}))],
    );
    assert_eq!(reason(&replies[0]), "unsupported");
}

#[test]
fn doctor_says_when_the_screen_lock_cannot_be_read() {
    let machine = Machine::new("native-lock");
    machine.idle_desktop(2_000);
    machine.ok(&["add", machine.project.to_str().unwrap()]);
    machine.own_port(free_port());
    let mut daemon = machine.daemon();
    wait_for(&machine.state().join("editor.code"));
    std::thread::sleep(Duration::from_millis(2_500));
    let _ = daemon.kill();
    let _ = daemon.wait();
    // This test runs without a login session, so the desktop's lock can't be read. A short failure is not recorded
    // in the journal, but `doctor` says plainly that lock detection isn't working.
    let health = machine.events("source.health");
    assert!(health.is_empty(), "{health:?}");
    let doctor = machine.said(&["doctor"]);
    assert!(doctor.contains("screen lock"), "{doctor}");
    assert!(doctor.contains("not detected"), "{doctor}");
}
