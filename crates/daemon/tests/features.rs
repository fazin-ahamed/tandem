// SPDX-License-Identifier: AGPL-3.0-only
//! Reading text for features is off until `tandem features on` is run by hand, that command shows every field a
//! record can hold before it moves the switch, and the journal keeps when it was agreed to. Runs the real
//! `tandem` in a throwaway home folder: no daemon, no port, nothing outside the folder is read or changed.

use rusqlite::Connection;
use serde_json::{Value, json};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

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
        let project = home.join("code/secret-client-app");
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

    fn command(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tandem"));
        // Nothing from the real environment, so no real tool is found or changed.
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

    fn hook(&self, source: &str, payload: Value) -> Output {
        let mut child = self
            .command(&["hook", source, "--managed"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }

    /// One harness report, as `tandem setup` would hand it over.
    fn claude(&self, event: &str, mut payload: Value) {
        payload["hook_event_name"] = json!(event);
        payload["session_id"] = json!("session-1");
        payload["cwd"] = json!(self.project);
        let done = self.hook("claude", payload);
        assert!(done.status.success(), "{done:?}");
        assert!(done.stdout.is_empty() && done.stderr.is_empty(), "{done:?}");
    }

    fn journal(&self) -> Connection {
        Connection::open(self.state().join("recorder.sqlite3")).unwrap()
    }

    fn count(&self, event_type: &str) -> i64 {
        self.journal()
            .query_row(
                "SELECT count(*) FROM events WHERE event_type = ?1",
                [event_type],
                |r| r.get(0),
            )
            .unwrap()
    }

    fn meta(&self, key: &str) -> Option<String> {
        self.journal()
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .ok()
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The setting's whole point: nothing is read for features until a person says so, in this exact command.
#[test]
fn nothing_is_read_for_features_until_the_command_says_so() {
    let machine = Machine::new("features-default");
    let status = machine.ok(&["features", "status"]);
    assert!(status.contains("off, never switched on"), "{status}");
    assert!(machine.meta("features").is_none(), "no key means off");
    assert!(
        machine.ok(&["status"]).contains("features     off"),
        "`tandem status` hides the setting"
    );
    machine.claude(
        "UserPromptSubmit",
        json!({ "prompt": "why does the login redirect PROMPT-SECRET twice" }),
    );
    assert_eq!(
        machine.count("feature.record"),
        0,
        "the default writes no records"
    );
}

/// What turns on is on the screen before it turns on, and the agreement is dated in the journal.
#[test]
fn turning_it_on_shows_the_whole_of_a_record_and_dates_the_agreement() {
    let machine = Machine::new("features-on");
    let said = machine.ok(&["features", "on"]);
    for field in [
        "event_id",
        "extractor",
        "observed_at_ms",
        "source_group",
        "missing",
        "intent",
        "intent_confidence",
        "constraint_count",
        "constraint_bucket",
        "references_feedback",
        "has_hypothesis",
        "has_reasoning",
        "specificity",
        "similarity_bucket",
        "provenance",
        "evaluation",
        "structural",
        "added_bucket",
        "removed_bucket",
        "revert",
        "investigation",
        "execution_relevance",
        "continuity",
        "evidence",
    ] {
        assert!(
            said.contains(field),
            "the disclosure never mentions {field}"
        );
    }
    for rule in ["local-intent-v1", "local-diff-v1"] {
        assert!(said.contains(rule), "the disclosure never names {rule}");
    }
    // Words of its own, not a sample of anyone's: a disclosure is a list of closed names.
    assert!(!said.contains("..."), "the disclosure trails off: {said}");

    let status = machine.ok(&["features", "status"]);
    assert!(status.contains("features     on"), "{status}");
    assert!(status.contains("agreed"), "{status}");
    assert!(status.contains("local-intent-v1"), "{status}");
    assert!(status.contains("local-diff-v1"), "{status}");
    let agreed: i64 = machine
        .meta("features_consent_ms")
        .expect("the agreement is dated")
        .parse()
        .unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    assert!(
        (0..60_000).contains(&(now - agreed)),
        "dated {agreed}, now {now}"
    );
    assert_eq!(machine.meta("features").as_deref(), Some("on"));
}

/// Off is one command, and the switch then reads as switched off rather than never set.
#[test]
fn turning_it_off_stops_it_and_says_so() {
    let machine = Machine::new("features-off");
    machine.ok(&["features", "on"]);
    let said = machine.ok(&["features", "off"]);
    assert!(said.starts_with("Off"), "{said}");
    let status = machine.ok(&["features", "status"]);
    assert!(status.contains("off, by hand"), "{status}");
    assert_eq!(machine.meta("features").as_deref(), Some("off"));

    machine.claude(
        "UserPromptSubmit",
        json!({ "prompt": "why does the login redirect PROMPT-SECRET twice" }),
    );
    assert_eq!(machine.count("feature.record"), 0, "off means off");
}

/// Already on is an answer, not a second wall of text: the disclosure is for the moment of choosing.
#[test]
fn a_second_yes_does_not_repeat_the_disclosure() {
    let machine = Machine::new("features-twice");
    let first = machine.ok(&["features", "on"]);
    let second = machine.ok(&["features", "on"]);
    assert!(first.contains("constraint_count"), "{first}");
    assert!(!second.contains("constraint_count"), "{second}");
    assert!(second.contains("already"), "{second}");
}
