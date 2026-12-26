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
        self.hook_env(source, payload, &[])
    }

    /// A report, with recorder settings that apply to this one call only.
    fn hook_env(&self, source: &str, payload: Value, settings: &[(&str, &str)]) -> Output {
        let mut command = self.command(&["hook", source, "--managed"]);
        for (key, value) in settings {
            command.env(key, value);
        }
        let mut child = command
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

    /// A prompt report as the harness would send it.
    fn words(&self, prompt: &str) -> Value {
        json!({"hook_event_name": "UserPromptSubmit", "session_id": "session-1", "cwd": self.project,
               "prompt": prompt})
    }

    /// An edit report, with the patch the editor hands over.
    fn edit(&self, file: &str, patch: &str) -> Value {
        json!({"hook_event_name": "PostToolUse", "session_id": "session-1", "cwd": self.project,
               "tool_name": "Edit", "tool_use_id": "call-1",
               "tool_input": {"file_path": format!("{}/{file}", self.project.display())},
               "tool_response": {"structuredPatch": [{"oldStart": 1, "oldLines": 1, "newStart": 1,
                                                      "newLines": 2, "lines": [patch]}]}})
    }

    /// What the recorder noted about a source, oldest first.
    fn notes(&self) -> Vec<String> {
        self.journal()
            .prepare("SELECT body FROM events WHERE event_type = 'source.health' ORDER BY seq")
            .unwrap()
            .query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .map(|row| row.unwrap())
            .collect()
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

/// The bound is on the hook, not on the extractor: a report that cannot be answered in time is dropped, the
/// host tool is never failed or slowed, and the journal says why there is no record.
#[test]
fn a_hook_never_waits_on_an_extractor_that_is_late() {
    let machine = Machine::new("features-late");
    machine.ok(&["features", "on"]);
    let words = "why does the login redirect loop back to itself twice";
    for _ in 0..3 {
        let done = machine.hook_env(
            "claude",
            machine.words(words),
            &[("TANDEM_FEATURES_BUDGET_MS", "0")],
        );
        assert!(done.status.success(), "{done:?}");
        assert!(
            done.stdout.is_empty() && done.stderr.is_empty(),
            "the hook told the tool something: {done:?}"
        );
    }
    assert_eq!(
        machine.count("feature.record"),
        0,
        "a late answer is not a record"
    );
    // The note is rate limited, so one slow spell cannot fill the journal.
    let notes = machine.notes();
    assert_eq!(
        notes
            .iter()
            .filter(|note| note.contains("features-late"))
            .count(),
        1,
        "three late calls wrote {notes:?}"
    );
}

/// A prompt past the cap is not read at all, and the reason is recorded rather than guessed at.
#[test]
fn text_past_the_cap_is_left_alone() {
    let machine = Machine::new("features-huge");
    machine.ok(&["features", "on"]);
    let words = format!("{} and the login redirect loop", "a".repeat(300 * 1024));
    let done = machine.hook("claude", machine.words(&words));
    assert!(done.status.success(), "{done:?}");
    assert_eq!(
        machine.count("feature.record"),
        0,
        "an oversize prompt made a record"
    );
    let notes = machine.notes();
    assert!(
        notes.iter().any(|note| note.contains("features-too-large")),
        "nothing says why: {notes:?}"
    );
}

/// A file whose name says secrets, and a file that is not text, are never handed over. The patch itself holds
/// a key, which is the point: it must reach neither a record nor a log.
#[test]
fn a_secrets_file_or_a_binary_is_never_read() {
    let machine = Machine::new("features-secret");
    machine.ok(&["features", "on"]);
    machine.claude(
        "UserPromptSubmit",
        json!({"prompt": "why does the login redirect loop twice"}),
    );
    assert_eq!(
        machine.count("feature.record"),
        1,
        "the switch on reads nothing"
    );
    for file in [".env", "assets/logo.png", "src/credentials.rs"] {
        let done = machine.hook(
            "claude",
            machine.edit(file, "+aws_secret_access_key = AKIAIOSFODNN7EXAMPLE"),
        );
        assert!(done.status.success(), "{file}: {done:?}");
    }
    assert_eq!(
        machine.count("feature.record"),
        1,
        "a guarded path made a record"
    );
    let notes = machine.notes();
    assert!(
        notes.iter().any(|note| note.contains("features-skipped")),
        "nothing says why: {notes:?}"
    );
    let journal = std::fs::read(machine.state().join("recorder.sqlite3")).unwrap();
    assert!(
        !String::from_utf8_lossy(&journal)
            .to_lowercase()
            .contains("akiaiosfodnn7example"),
        "the key from the patch is in the journal"
    );
}

/// Pausing stops the reading as surely as it stops the recording (M54).
#[test]
fn pausing_stops_the_reading_too() {
    let machine = Machine::new("features-paused");
    machine.ok(&["features", "on"]);
    machine.claude(
        "UserPromptSubmit",
        json!({"prompt": "why does the login redirect loop twice"}),
    );
    assert_eq!(
        machine.count("feature.record"),
        1,
        "the switch on reads nothing"
    );

    machine.ok(&["pause"]);
    machine.claude(
        "UserPromptSubmit",
        json!({"prompt": "why does the login redirect loop twice"}),
    );
    machine.claude(
        "PostToolUse",
        json!({"tool_name": "Edit", "tool_input": {"file_path": format!("{}/src/login.rs", machine.project.display())},
               "tool_response": {"structuredPatch": [{"oldStart": 1, "oldLines": 1, "newStart": 1, "newLines": 2,
                                                      "lines": ["+let margin = 4;"]}]}}),
    );
    assert_eq!(
        machine.count("feature.record"),
        1,
        "a paused recorder read something"
    );

    machine.ok(&["resume", "--add"]);
    assert_eq!(
        machine.count("feature.record"),
        1,
        "added work carries no text"
    );
    machine.claude(
        "UserPromptSubmit",
        json!({"prompt": "why does the logout redirect loop twice"}),
    );
    assert_eq!(
        machine.count("feature.record"),
        2,
        "resuming never brought the reading back"
    );
}

/// A folder someone excluded is never read, even with the switch on (M54).
#[test]
fn an_ignored_folder_is_never_read() {
    let machine = Machine::new("features-ignored");
    machine.ok(&["features", "on"]);
    machine.claude(
        "UserPromptSubmit",
        json!({"prompt": "why does the login redirect loop twice"}),
    );
    assert_eq!(
        machine.count("feature.record"),
        1,
        "the switch on reads nothing"
    );

    let project = machine.project.to_string_lossy().into_owned();
    machine.ok(&["ignore", &project]);
    machine.claude(
        "UserPromptSubmit",
        json!({"prompt": "why does the login redirect loop twice"}),
    );
    machine.claude(
        "PostToolUse",
        json!({"tool_name": "Edit", "tool_input": {"file_path": format!("{project}/src/login.rs")},
               "tool_response": {"structuredPatch": [{"oldStart": 1, "oldLines": 1, "newStart": 1, "newLines": 2,
                                                      "lines": ["+let margin = 4;"]}]}}),
    );
    assert_eq!(
        machine.count("feature.record"),
        0,
        "an ignored folder was read"
    );
}

#[test]
fn plugin_exit_reports_only_durable_intake_and_replays_the_same_receipt() {
    let machine = Machine::new("plugin-delivery");
    machine.ok(&["add", machine.project.to_str().unwrap()]);
    let payload = json!({"event":"start","cwd":machine.project,"session_id":"task","tandem_receipt":uuid::Uuid::new_v4()});
    let db = machine.journal();
    db.execute_batch("BEGIN IMMEDIATE").unwrap();
    let failed = machine.hook("pi", payload.clone());
    assert_eq!(failed.status.code(), Some(1));
    assert!(failed.stdout.is_empty() && failed.stderr.is_empty());
    assert!(machine.state().join("hook-loss").is_file());
    db.execute_batch("ROLLBACK").unwrap();
    assert_eq!(machine.hook("pi", payload.clone()).status.code(), Some(0));
    assert_eq!(machine.hook("pi", payload.clone()).status.code(), Some(2));
    let mut conflicting = payload;
    conflicting["event"] = json!("stop");
    assert_eq!(machine.hook("pi", conflicting).status.code(), Some(1));
    assert_eq!(machine.count("agent.run.start"), 1);
    assert_eq!(machine.count("agent.run.end"), 0);
}
