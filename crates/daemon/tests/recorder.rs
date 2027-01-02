// SPDX-License-Identifier: AGPL-3.0-only
//! Runs the real `tandem` binary against a throwaway home folder, so no real tool settings are touched.

use rusqlite::Connection;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, SystemTime};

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
        std::fs::create_dir_all(project.join("src")).unwrap();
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
            .env(
                "DBUS_SYSTEM_BUS_ADDRESS",
                "unix:path=/nonexistent/tandem-test-bus",
            )
            .env("HOME", &self.home)
            .env("TANDEM_HOME", self.home.join(".local/share/tandem"))
            .env("PATH", self.root.join("bin"))
            .args(arguments);
        command
    }

    fn run(&self, arguments: &[&str]) -> Output {
        self.command(arguments).output().unwrap()
    }

    fn ok(&self, arguments: &[&str]) -> String {
        let done = self.run(arguments);
        let text = String::from_utf8_lossy(&done.stdout).into_owned()
            + &String::from_utf8_lossy(&done.stderr);
        assert!(done.status.success(), "{arguments:?}: {text}");
        text
    }

    fn hook(&self, source: &str, payload: Value) -> Output {
        self.hook_with_env(source, payload, &[])
    }

    fn hook_with_env(&self, source: &str, payload: Value, env: &[(&str, &str)]) -> Output {
        let mut command = self.command(&["hook", source, "--managed"]);
        command.envs(env.iter().copied());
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

    fn claude(&self, event: &str, payload: Value) {
        self.claude_in("session-1", event, payload);
    }

    /// The same, from another session, as a second agent working beside the first.
    fn claude_in(&self, session: &str, event: &str, mut payload: Value) {
        payload["hook_event_name"] = json!(event);
        payload["session_id"] = json!(session);
        payload["cwd"] = json!(self.project);
        let done = self.hook("claude", payload);
        assert!(done.status.success());
        assert!(done.stdout.is_empty() && done.stderr.is_empty(), "{done:?}");
    }

    fn events(&self) -> Vec<Value> {
        let db = Connection::open(self.state().join("recorder.sqlite3")).unwrap();
        let mut statement = db.prepare("SELECT body FROM events ORDER BY seq").unwrap();
        statement
            .query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .map(|body| serde_json::from_str(&body.unwrap()).unwrap())
            .collect()
    }

    fn types(&self) -> Vec<String> {
        self.events()
            .iter()
            .map(|e| e["event_type"].as_str().unwrap().to_owned())
            .collect()
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Setup starts a recorder, and every throwaway home picks its port from the same small range, so
/// two setups running at once can choose the port the other has just taken.
static SETUP: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn setup_runs_alone() -> std::sync::MutexGuard<'static, ()> {
    SETUP
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[test]
fn a_claude_session_becomes_events_without_its_contents() {
    let machine = Machine::new("claude");
    let file = machine.project.join("src/billing_rules.rs");
    std::fs::write(&file, "fn a() {}").unwrap();
    let transcript = machine.root.join("transcript.jsonl");
    machine.claude(
        "UserPromptSubmit",
        json!({"prompt": "rewrite PROMPT-SECRET please", "transcript_path": transcript}),
    );
    std::fs::write(
        &transcript,
        json!({"message": {"id": "msg_1", "content": "TRANSCRIPT-SECRET",
            "usage": {"input_tokens": 40, "output_tokens": 9}}})
        .to_string(),
    )
    .unwrap();
    let edit = json!({"tool_name": "Edit", "tool_use_id": "toolu_1",
        "tool_input": {"file_path": file, "new_string": "FILE-SECRET"}});
    machine.claude("PreToolUse", edit.clone());
    // The permission prompt: time spent waiting for it must not look like the tool running.
    machine.claude("PermissionRequest", edit.clone());
    let mut done = edit;
    done["tool_response"] =
        json!({"structuredPatch": [{"lines": [" kept", "-PATCH-SECRET", "+new", "+newer"]}]});
    machine.claude("PostToolUse", done);
    let shell = json!({"tool_name": "Bash", "tool_use_id": "toolu_2",
        "tool_input": {"command": "API_KEY=COMMAND-SECRET cargo test billing"}});
    machine.claude("PreToolUse", shell.clone());
    let mut failed = shell;
    failed["error"] = json!("Exit code 101\nOUTPUT-SECRET");
    machine.claude("PostToolUseFailure", failed);
    // A subagent finishing doesn't end your run.
    machine.claude("Stop", json!({"agent_id": "sub-1"}));
    machine.claude(
        "Stop",
        json!({"last_assistant_message": "REPLY-SECRET", "transcript_path": transcript}),
    );

    assert_eq!(
        machine.types(),
        [
            "human.prompt.submit",
            "agent.run.start",
            "agent.tool.start",
            // Asking for permission closes the call, so a denial leaves nothing running.
            "agent.tool.end",
            "agent.wait.start",
            "agent.wait.end",
            "agent.tool.end",
            "artifact.change",
            "agent.tool.start",
            "agent.tool.end",
            "test.result",
            "agent.run.end",
        ]
    );
    let events = machine.events();
    let task = &events[0]["root_task_id"];
    assert!(task.is_string());
    for event in &events {
        assert_eq!(&event["root_task_id"], task);
        // Each one passes the same check the server applies.
        let mut sent = event.clone();
        sent["project_id"] = json!(uuid::Uuid::new_v4());
        tandem_events::Event::parse(&sent).unwrap();
    }
    assert_eq!(events[10]["actor"], "agent");
    assert_eq!(events[10]["payload"]["outcome"], "fail");
    assert_eq!(events[10]["payload"]["tool"], "cargo test");
    // The reply is kept only as its length.
    assert_eq!(events[11]["payload"]["visible_words"], 1);
    assert_eq!(events[11]["payload"]["input_tokens"], 40);
    assert_eq!(events[11]["payload"]["output_tokens"], 9);
    assert_eq!(events[7]["payload"]["lines_added"], 2);
    assert_eq!(events[7]["payload"]["lines_removed"], 1);
    let everything = serde_json::to_string(&events).unwrap();
    for secret in [
        "SECRET",
        "billing",
        "secret-client-app",
        machine.home.to_str().unwrap(),
        "session-1",
        "toolu_1",
    ] {
        assert!(!everything.contains(secret), "{secret} was stored");
    }

    // Your editor opening the file the agent changed is tied to that task. Another file isn't.
    let status = machine.ok(&["status"]);
    assert!(status.contains("not paired"), "{status}");
}

#[test]
fn two_agents_on_one_file_each_keep_their_own_revision_and_a_long_list_says_it_was_cut() {
    let machine = Machine::new("parallel");
    let src = machine.project.join("src");
    let shared = src.join("shared.rs");
    std::fs::write(&shared, "fn zero() {}").unwrap();
    let edit = |session: &str, call: &str, path: &std::path::Path, content: &str| {
        std::fs::write(path, content).unwrap();
        let payload = json!({"session_id": session, "tool_name": "Edit", "tool_use_id": call,
            "tool_input": {"file_path": path, "new_string": "x"}, "tool_response": {}});
        machine.claude_in(session, "PreToolUse", payload.clone());
        machine.claude_in(session, "PostToolUse", payload);
    };
    let test = |session: &str, call: &str| {
        let shell = json!({"session_id": session, "tool_name": "Bash", "tool_use_id": call,
            "tool_input": {"command": "cargo test"}});
        machine.claude_in(session, "PreToolUse", shell.clone());
        machine.claude_in(session, "PostToolUse", shell);
    };
    for session in ["alpha", "beta"] {
        machine.claude_in(session, "UserPromptSubmit", json!({"prompt": "go"}));
    }
    edit("alpha", "a1", &shared, "fn alpha() {}");
    // The second agent changes the same file after the first, and the first one's revision must survive.
    edit("beta", "b1", &shared, "fn beta() {}");
    test("alpha", "a2");
    let events = machine.events();
    let changes: Vec<&Value> = events
        .iter()
        .filter(|e| e["event_type"] == "artifact.change")
        .collect();
    let check = events
        .iter()
        .find(|e| e["event_type"] == "test.result")
        .unwrap();
    assert_eq!(changes.len(), 2);
    assert_eq!(
        check["payload"]["revisions"],
        json!([changes[0]["payload"]["revision"]]),
        "alpha's check names alpha's change, not beta's"
    );

    // A run that changed ten files has a check that names eight and says two were left out.
    machine.claude_in("gamma", "UserPromptSubmit", json!({"prompt": "go"}));
    for n in 0..10 {
        let path = src.join(format!("f{n}.rs"));
        edit("gamma", &format!("g{n}"), &path, &format!("fn f{n}() {{}}"));
    }
    test("gamma", "g-test");
    let events = machine.events();
    let last = events
        .iter()
        .filter(|e| e["event_type"] == "test.result")
        .last()
        .unwrap();
    assert_eq!(last["payload"]["revisions"].as_array().unwrap().len(), 8);
    assert_eq!(last["payload"]["omitted_revisions"], 2, "{last}");
    tandem_events::Event::parse(&{
        let mut sent = last.clone();
        sent["project_id"] = json!(uuid::Uuid::new_v4());
        sent
    })
    .unwrap();
}

#[test]
fn a_check_names_the_revisions_its_run_produced_and_a_change_names_its_parent() {
    let machine = Machine::new("revisions");
    let file = machine.project.join("src/lib.rs");
    std::fs::write(&file, "fn one() {}").unwrap();
    let edit = |call: &str, content: &str| {
        std::fs::write(&file, content).unwrap();
        let payload = json!({"tool_name": "Edit", "tool_use_id": call,
            "tool_input": {"file_path": file, "new_string": "x"}, "tool_response": {}});
        machine.claude("PreToolUse", payload.clone());
        machine.claude("PostToolUse", payload);
    };
    let test = |call: &str| {
        let shell = json!({"tool_name": "Bash", "tool_use_id": call, "tool_input": {"command": "cargo test"}});
        machine.claude("PreToolUse", shell.clone());
        machine.claude("PostToolUse", shell);
    };
    machine.claude("UserPromptSubmit", json!({"prompt": "go"}));
    edit("toolu_1", "fn one() {}");
    test("toolu_2");
    edit("toolu_3", "fn two() {}");
    // Saving the same bytes again is not a step forward.
    edit("toolu_4", "fn two() {}");
    test("toolu_5");
    let events = machine.events();
    let changes: Vec<&Value> = events
        .iter()
        .filter(|e| e["event_type"] == "artifact.change")
        .collect();
    let checks: Vec<&Value> = events
        .iter()
        .filter(|e| e["event_type"] == "test.result")
        .collect();
    assert_eq!((changes.len(), checks.len()), (3, 2));
    let revision = |e: &Value| e["payload"]["revision"].as_str().unwrap().to_owned();
    assert!(
        changes[0]["payload"].get("parent_revision").is_none(),
        "the first change has no parent"
    );
    assert_eq!(
        changes[1]["payload"]["parent_revision"],
        changes[0]["payload"]["revision"]
    );
    assert_ne!(revision(changes[1]), revision(changes[0]));
    assert!(
        changes[2]["payload"].get("parent_revision").is_none(),
        "the same bytes are not a new step: {:?}",
        changes[2]
    );
    assert_eq!(revision(changes[2]), revision(changes[1]));
    // The first check could have evaluated only the first revision, the second the latest one.
    assert_eq!(
        checks[0]["payload"]["revisions"],
        json!([revision(changes[0])])
    );
    assert_eq!(
        checks[1]["payload"]["revisions"],
        json!([revision(changes[2])])
    );
    // A keyed digest: it is not the hash of the content, and neither the path nor the content is in the events.
    let everything = serde_json::to_string(&events).unwrap();
    for plain in ["fn one", "fn two", "lib.rs", "secret-client-app"] {
        assert!(!everything.contains(plain), "{plain} was stored");
    }
    for event in &events {
        let mut sent = event.clone();
        sent["project_id"] = json!(uuid::Uuid::new_v4());
        tandem_events::Event::parse(&sent).unwrap();
    }
}

#[test]
fn hooks_never_fail_or_speak_and_pause_stops_recording() {
    let machine = Machine::new("hooks");
    for payload in [json!([]), json!({"hook_event_name": "Stop"}), json!("x")] {
        let done = machine.hook("claude", payload);
        assert!(done.status.success() && done.stdout.is_empty() && done.stderr.is_empty());
    }
    let done = machine.hook(
        "cursor",
        json!({"hook_event_name": "beforeSubmitPrompt", "conversation_id": "c",
               "workspace_roots": [machine.project]}),
    );
    assert_eq!(
        String::from_utf8_lossy(&done.stdout),
        "{\"continue\": true}\n"
    );
    assert_eq!(machine.types(), ["human.prompt.submit", "agent.run.start"]);

    machine.ok(&["pause"]);
    machine.claude("UserPromptSubmit", json!({"prompt": "x"}));
    // Work held while paused needs a choice, and dropped work leaves nothing behind.
    assert!(!machine.run(&["resume"]).status.success());
    machine.ok(&["resume", "--drop"]);
    assert_eq!(machine.types()[2..], ["presence.change", "presence.change"]);

    // A prompt a harness injected on its own isn't your turn.
    machine.claude(
        "UserPromptSubmit",
        json!({"prompt": "<task-notification>done"}),
    );
    assert_eq!(machine.types()[4..], ["agent.run.start"]);
    // Folders that aren't git projects, and ignored ones, record nothing.
    machine.ok(&["ignore", machine.project.to_str().unwrap()]);
    machine.claude("UserPromptSubmit", json!({"prompt": "again"}));
    assert!(machine.types().iter().all(|t| t == "presence.change"));
}

/// Work done while paused is held apart, shown to the widget, and counts only once added, with the pause ended where
/// that work began.
#[test]
fn work_held_while_paused_counts_only_when_added() {
    let machine = Machine::new("held");
    machine.ok(&["pause", "--for", "30m"]);
    machine.claude("UserPromptSubmit", json!({"prompt": "x"}));
    assert_eq!(
        machine.types(),
        ["presence.change"],
        "held work is not in the journal"
    );

    let state: Value = serde_json::from_str(&machine.ok(&["widget"])).unwrap();
    assert!(
        state["paused"]["until_ms"].as_i64().unwrap()
            > state["paused"]["since_ms"].as_i64().unwrap()
    );
    assert!(state["held"]["from_ms"].is_i64(), "{state}");

    machine.ok(&["resume", "--add"]);
    let events = machine.events();
    let kinds: Vec<_> = events
        .iter()
        .map(|e| {
            (
                e["event_type"].as_str().unwrap(),
                e["payload"]["state"].as_str(),
            )
        })
        .collect();
    assert_eq!(
        kinds[..2],
        [
            ("presence.change", Some("pause")),
            ("presence.change", Some("unpause"))
        ]
    );
    assert!(
        kinds[2..].iter().any(|(t, _)| *t == "human.prompt.submit"),
        "{kinds:?}"
    );
    let held_from = events[2..]
        .iter()
        .map(|e| e["occurred_at_ms"].as_i64().unwrap())
        .min()
        .unwrap();
    assert_eq!(events[1]["occurred_at_ms"].as_i64().unwrap(), held_from);

    let state: Value = serde_json::from_str(&machine.ok(&["widget"])).unwrap();
    assert!(
        state["paused"].is_null() && state["held"].is_null(),
        "{state}"
    );
}

fn http(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> (u16, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut request = format!(
        "{method} {path} HTTP/1.1\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    );
    if !headers.iter().any(|h| h.0 == "Host") {
        request.push_str(&format!("Host: 127.0.0.1:{port}\r\n"));
    }
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    stream
        .write_all(format!("{request}\r\n{body}").as_bytes())
        .unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    let status = answer[9..12].parse().unwrap();
    let body = answer.split_once("\r\n\r\n").map_or("", |p| p.1).to_owned();
    (status, body)
}

const SETTINGS: &str = r#"{
  "theme": "dark",
  "statusLine": {
    "type": "command",
    "command": "cat",
    "padding": 1
  },
  "hooks": {
    "Stop": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "say done"
          }
        ]
      }
    ]
  },
  "alwaysThinkingEnabled": true
}
"#;

/// Codex and Cursor keep their own hooks files, and each already has a hook of its owner's.
const CODEX_HOOKS: &str = r#"{
  "hooks": {
    "PreToolUse": [
      {
        "matcher": "Bash",
        "hooks": [
          {
            "type": "command",
            "command": "check-before-run",
            "timeout": 5
          }
        ]
      }
    ]
  }
}
"#;

const CURSOR_HOOKS: &str = r#"{
  "version": 1,
  "hooks": {
    "beforeSubmitPrompt": [
      {
        "command": "guard-the-prompt",
        "timeout": 5
      }
    ]
  }
}
"#;

/// Comments are not JSON, so a file that has them is left exactly as it is.
const UNPARSABLE: &str = "{ // not JSON\n  \"hooks\": {}\n";

// Setup touches the tools' own hook files only where Tandem's marker is.
#[cfg(target_os = "linux")]
#[test]
fn codex_and_cursor_keep_their_own_hooks_and_lose_only_ours() {
    let _alone = setup_runs_alone();
    let machine = Machine::new("hook-files");
    let codex = machine.home.join(".codex/hooks.json");
    let cursor = machine.home.join(".cursor/hooks.json");
    for (path, content) in [(&codex, CODEX_HOOKS), (&cursor, CURSOR_HOOKS)] {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }
    // A dry run changes nothing.
    let plan = machine.ok(&["setup", "--dry-run", "--offline", "--only", "codex"]);
    assert!(plan.contains("codex"), "{plan}");
    assert_eq!(std::fs::read_to_string(&codex).unwrap(), CODEX_HOOKS);

    machine.ok(&[
        "setup",
        "--yes",
        "--offline",
        "--only",
        "codex",
        "--only",
        "cursor",
    ]);
    let _stop = Stop(&machine);
    for (path, owner, source) in [
        (&codex, "check-before-run", "codex"),
        (&cursor, "guard-the-prompt", "cursor"),
    ] {
        let text = std::fs::read_to_string(path).unwrap();
        let config: Value = serde_json::from_str(&text).unwrap();
        assert!(text.contains(owner), "{owner} went missing from {text}");
        // Only Tandem's entries were added, and theirs are untouched.
        let added = serde_json::to_string(&config["hooks"]).unwrap();
        assert!(
            added.contains(&format!("hook {source} --managed || exit 0")),
            "{source}: {added}"
        );
        assert!(added.contains(owner));
    }
    // Tandem's own entry for one event, wherever it sits among the person's.
    let ours = |config: &Value, source: &str, event: &str| -> Value {
        let needle = format!("hook {source} --managed");
        let mentions = |handler: &Value| {
            handler["command"]
                .as_str()
                .is_some_and(|c| c.contains(&needle))
        };
        config["hooks"][event]
            .as_array()
            .and_then(|entries| {
                entries.iter().find(|entry| {
                    mentions(entry)
                        || entry["hooks"]
                            .as_array()
                            .is_some_and(|handlers| handlers.iter().any(mentions))
                })
            })
            .cloned()
            .unwrap_or(Value::Null)
    };
    // The tool calls are watched in the background, so a slow Tandem can't hold up a command.
    let config: Value = serde_json::from_str(&std::fs::read_to_string(&codex).unwrap()).unwrap();
    for event in ["PreToolUse", "PostToolUse", "PermissionRequest"] {
        let group = ours(&config, "codex", event);
        assert_eq!(group["hooks"][0]["async"], json!(true), "{event}");
        assert_eq!(group["hooks"][0]["timeout"], json!(3), "{event}");
    }
    // A turn has no reason to be backgrounded, and the person's own group stays first in its list.
    assert!(
        ours(&config, "codex", "UserPromptSubmit")["hooks"][0]
            .get("async")
            .is_none()
    );
    assert_eq!(
        config["hooks"]["PreToolUse"][0]["matcher"],
        json!("Bash"),
        "their group was not moved"
    );
    let cursor_config: Value =
        serde_json::from_str(&std::fs::read_to_string(&cursor).unwrap()).unwrap();
    assert_eq!(cursor_config["version"], json!(1));
    assert_eq!(
        cursor_config["hooks"]["beforeSubmitPrompt"][0]["command"],
        json!("guard-the-prompt")
    );
    for event in [
        "postToolUse",
        "postToolUseFailure",
        "afterFileEdit",
        "sessionEnd",
    ] {
        assert_ne!(
            ours(&cursor_config, "cursor", event),
            Value::Null,
            "{event}"
        );
    }
    let doctor = machine.ok(&["doctor"]);
    assert!(doctor.contains("/hooks in Codex"), "{doctor}");
    let misplaced = r#"{"SessionStart":[],"hooks":{}}"#;
    std::fs::write(&codex, misplaced).unwrap();
    let refused = machine.ok(&["setup", "--yes", "--offline", "--only", "codex"]);
    assert!(refused.contains("inside `hooks`"), "{refused}");
    assert_eq!(std::fs::read_to_string(&codex).unwrap(), misplaced);

    // A file we cannot parse is left exactly as it was, and said so.
    std::fs::write(&codex, UNPARSABLE).unwrap();
    let refused = machine.ok(&["setup", "--yes", "--offline", "--only", "codex"]);
    assert!(refused.contains("left alone"), "{refused}");
    assert_eq!(std::fs::read_to_string(&codex).unwrap(), UNPARSABLE);

    machine.ok(&["uninstall", "--yes"]);
    assert_eq!(std::fs::read_to_string(&cursor).unwrap(), CURSOR_HOOKS);
}

// The sign-in entry and shell it checks are Linux's.
#[cfg(target_os = "linux")]
#[test]
fn setup_connects_tools_serves_editors_and_uninstall_puts_everything_back() {
    let _alone = setup_runs_alone();
    let machine = Machine::new("setup");
    let claude = machine.home.join(".claude/settings.json");
    let codex = machine.home.join(".codex/hooks.json");
    let waka = machine.home.join(".wakatime.cfg");
    std::fs::create_dir_all(claude.parent().unwrap()).unwrap();
    std::fs::create_dir_all(codex.parent().unwrap()).unwrap();
    std::fs::write(&claude, SETTINGS).unwrap();
    let hackatime = "[settings]\napi_url = https://hackatime.hackclub.com/api/hackatime/v1\napi_key = keep-me\n";
    std::fs::write(&waka, hackatime).unwrap();

    let plan = machine.ok(&["setup", "--dry-run"]);
    assert!(plan.contains("Claude Code"), "{plan}");
    // With no --server, a computer set up here pairs with the hosted service, shown but not contacted.
    assert!(plan.contains("pairing    in your browser"), "{plan}");
    let quiet = machine.ok(&["setup", "--dry-run", "--offline"]);
    assert!(quiet.contains("pairing    off"), "{quiet}");
    assert_eq!(std::fs::read_to_string(&claude).unwrap(), SETTINGS);
    assert!(!machine.state().join("editor.code").exists());

    let report = machine.ok(&["setup", "--yes", "--offline"]);
    // Whatever happens next, don't leave a recorder running.
    let _stop = Stop(&machine);
    assert!(report.contains("[skipped] Other editors"), "{report}");
    assert_eq!(std::fs::read_to_string(&waka).unwrap(), hackatime);
    let installed = std::fs::read_to_string(&claude).unwrap();
    // The person's keys stay in order and their hook stays.
    assert!(installed.find("\"theme\"").unwrap() < installed.find("\"hooks\"").unwrap());
    assert!(installed.find("\"hooks\"").unwrap() < installed.find("alwaysThinking").unwrap());
    assert!(installed.contains("say done"));
    for event in ["UserPromptSubmit", "PreToolUse", "PermissionRequest"] {
        assert!(installed.contains(event), "{event}");
    }
    assert!(installed.contains("hook claude --managed || exit 0"));
    assert!(codex.exists());
    let entry = machine
        .home
        .join(".config/autostart/org.tandem.recorder.desktop");
    assert!(
        std::fs::read_to_string(&entry)
            .unwrap()
            .contains("\"daemon\"")
    );

    // The installed command line works as a harness would run it.
    let config: Value = serde_json::from_str(&installed).unwrap();
    let status = config["statusLine"]["command"].as_str().unwrap();
    assert_eq!(
        status.matches("hook claude-status-pipe --managed").count(),
        1
    );
    let mut process = Command::new("/bin/sh")
        .env_clear()
        .env("HOME", &machine.home)
        .env("TANDEM_HOME", machine.home.join(".local/share/tandem"))
        .args(["-c", status])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let input = json!({"rate_limits":{"five_hour":{"used_percentage":12.3,"resets_at":std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()+300}},"private":"never-save"}).to_string();
    process
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = process.wait_with_output().unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, input.as_bytes());
    let line = config["hooks"]["UserPromptSubmit"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap();
    let mut shell = Command::new("/bin/sh")
        .env_clear()
        .env("HOME", &machine.home)
        .env("TANDEM_HOME", machine.home.join(".local/share/tandem"))
        .args(["-c", line])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let file = machine.project.join("src/app.ts");
    std::fs::write(&file, "x").unwrap();
    let prompt = json!({"hook_event_name": "UserPromptSubmit", "session_id": "s", "cwd": machine.project, "prompt": "go"});
    shell
        .stdin
        .take()
        .unwrap()
        .write_all(prompt.to_string().as_bytes())
        .unwrap();
    assert!(shell.wait().unwrap().success());
    machine.hook(
        "claude",
        json!({"hook_event_name": "PreToolUse", "session_id": "s", "cwd": machine.project,
               "tool_name": "Write", "tool_use_id": "w", "tool_input": {"file_path": file}}),
    );
    machine.hook(
        "claude",
        json!({"hook_event_name": "PostToolUse", "session_id": "s", "cwd": machine.project,
               "tool_name": "Write", "tool_use_id": "w", "tool_input": {"file_path": file}}),
    );

    let code = std::fs::read_to_string(machine.state().join("editor.code")).unwrap();
    let (port, key) = code.split_once(':').unwrap();
    let port: u16 = port.parse().unwrap();
    // The shape the VS Code extension expects.
    assert_eq!(key.len(), 64);
    let bearer = format!("Bearer {key}");
    let auth = [("Authorization", bearer.as_str())];
    assert_eq!(http(port, "GET", "/v1/editor-activity", &auth, "").0, 200);
    assert_eq!(http(port, "GET", "/v1/editor-activity", &[], "").0, 401);
    let rebound = [("Authorization", bearer.as_str()), ("Host", "evil.example")];
    assert_eq!(
        http(port, "GET", "/v1/editor-activity", &rebound, "").0,
        421
    );
    // The editor key doesn't stop the recorder or pose as a WakaTime plugin.
    assert_eq!(http(port, "POST", "/admin/stop", &auth, "").0, 401);
    assert_eq!(
        http(
            port,
            "POST",
            "/api/v1/users/current/heartbeats",
            &auth,
            "{}"
        )
        .0,
        401
    );

    let before = machine.types();
    let scope = json!({"file":file, "folder":machine.project}).to_string();
    let wrong = json!({"file":file, "folder":machine.project.join("src")}).to_string();
    assert_eq!(http(port, "POST", "/v1/review-binding", &[], &scope).0, 401);
    assert_eq!(
        http(port, "POST", "/v1/review-binding", &auth, &scope).0,
        200
    );
    assert_eq!(
        http(port, "POST", "/v1/review-binding", &auth, &wrong).0,
        422
    );
    assert_eq!(machine.types(), before);
    let opened = json!({"file": file}).to_string();
    let other = machine.project.join("src/other.ts");
    let elsewhere = json!({"file": other}).to_string();
    for body in [&opened, &elsewhere] {
        assert_eq!(
            http(port, "POST", "/v1/editor-activity", &auth, body).0,
            204
        );
    }
    assert_eq!(http(port, "POST", "/v1/presence", &auth, &opened).0, 204);
    assert_eq!(http(port, "POST", "/v1/presence", &auth, &opened).0, 204);
    let check = json!({"folder": machine.project, "command": "npm test", "exit": 0}).to_string();
    assert_eq!(http(port, "POST", "/v1/check", &auth, &check).0, 204);

    // WakaTime: the plugin's own key comes from the config setup would write.
    std::fs::remove_file(&waka).unwrap();
    machine.ok(&["setup", "--yes", "--offline", "--only", "wakatime"]);
    let config = std::fs::read_to_string(&waka).unwrap();
    let value = |name: &str| {
        config
            .lines()
            .find_map(|l| l.strip_prefix(&format!("{name} = ")))
            .unwrap()
            .to_owned()
    };
    uuid::Uuid::parse_str(&value("api_key")).unwrap();
    let port: u16 = value("api_url")
        .trim_start_matches("http://127.0.0.1:")
        .split('/')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    let basic = format!(
        "Basic {}",
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, value("api_key"))
    );
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    let beats = json!([{"type": "file", "entity": file, "time": now, "language": "TypeScript", "branch": "BRANCH-SECRET"},
                       {"type": "file", "entity": file, "time": now - 5.0, "category": "ai coding"}])
    .to_string();
    let waka_auth = [
        ("Authorization", basic.as_str()),
        ("User-Agent", "wakatime/v1 (linux) vim/9 vim-wakatime/11"),
    ];
    let path = "/api/v1/users/current/heartbeats.bulk";
    let (status, answer) = http(port, "POST", path, &waka_auth, &beats);
    assert_eq!(status, 201, "{answer}");
    // A resent queue adds nothing.
    assert_eq!(http(port, "POST", path, &waka_auth, &beats).0, 201);

    let events = machine.events();
    let by = |source: &str, kind: &str| -> Vec<&Value> {
        events
            .iter()
            .filter(|e| e["source_id"] == source && e["event_type"] == kind)
            .collect()
    };
    let task = &by("claude", "human.prompt.submit")[0]["root_task_id"];
    let spans = by("vscode", "human.activity.span");
    assert_eq!(spans.len(), 2);
    assert_eq!(&spans[0]["root_task_id"], task);
    assert_eq!(spans[0]["payload"]["activity"], "evaluate");
    assert_eq!(spans[0]["actor_basis"], "inferred_correlation");
    assert!(spans[1].get("root_task_id").is_none());
    assert_eq!(spans[1]["payload"]["activity"], "navigate");
    assert_eq!(by("vscode", "focus.sample").len(), 1);
    assert_eq!(by("vscode", "test.result")[0]["actor"], "unknown");
    let heartbeat = by("wakatime", "editor.heartbeat");
    assert_eq!(heartbeat.len(), 1);
    assert_eq!(heartbeat[0]["payload"]["editor"], "vim");
    let everything = serde_json::to_string(&events).unwrap();
    assert!(!everything.contains("SECRET") && !everything.contains("app.ts"));

    let doctor = machine.ok(&["doctor"]);
    assert!(doctor.contains("running"), "{doctor}");

    machine.ok(&["uninstall", "--yes"]);
    assert_eq!(std::fs::read_to_string(&claude).unwrap(), SETTINGS);
    assert!(!codex.exists() && !waka.exists() && !entry.exists());
    assert!(!machine.home.join(".local/share/tandem/bin").exists());
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
    assert!(machine.state().join("recorder.sqlite3").exists());
    machine.ok(&["uninstall", "--yes", "--purge-data"]);
    assert!(!machine.state().exists());
}

struct Stop<'a>(&'a Machine);

impl Drop for Stop<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.run(&["uninstall", "--yes"]);
        }
    }
}

/// A stand-in for GNOME's idle service, so the whole path runs: hook, daemon, idle source.
#[cfg(target_os = "linux")]
#[test]
fn a_hook_asks_the_daemon_how_long_input_has_been_idle() {
    use std::os::unix::fs::PermissionsExt;
    let machine = Machine::new("idle");
    let idle_file = machine.root.join("idle-ms");
    let gdbus = machine.root.join("bin/gdbus");
    std::fs::write(
        &gdbus,
        format!(
            "#!/bin/sh\nread -r ms < '{}'\necho \"(uint64 $ms,)\"\n",
            idle_file.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&gdbus, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(&idle_file, "600000\n").unwrap();
    // A port of its own: a recorder already running on this computer holds the default one.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    machine.ok(&["status"]);
    Connection::open(machine.state().join("recorder.sqlite3"))
        .unwrap()
        .execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES ('port', ?1)",
            [port.to_string()],
        )
        .unwrap();
    let mut daemon = machine
        .command(&["daemon"])
        // No compositor answers here, so the recorder falls back to asking GNOME.
        .env("WAYLAND_DISPLAY", "tandem-test-none")
        .spawn()
        .unwrap();
    for _ in 0..100 {
        if machine.state().join("editor.code").exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    machine.claude("UserPromptSubmit", json!({"prompt": "sent by a timer"}));
    machine.claude("Stop", json!({}));
    let unattended = machine.types();
    std::fs::write(&idle_file, "0\n").unwrap();
    machine.claude("UserPromptSubmit", json!({"prompt": "typed just now"}));
    let typed = machine.types();
    daemon.kill().unwrap();
    daemon.wait().unwrap();
    assert_eq!(unattended, ["agent.run.start", "agent.run.end"]);
    assert_eq!(typed[2..], ["human.prompt.submit", "agent.run.start"]);
}

#[test]
fn only_https_or_this_computer_can_be_paired_with() {
    let machine = Machine::new("pair");
    for server in ["http://example.com", "https://user:pw@example.com", "nope"] {
        let done = machine.run(&["pair", "code", "--server", server]);
        assert!(!done.status.success(), "{server}");
    }
    let done = machine.run(&["sync"]);
    assert!(String::from_utf8_lossy(&done.stderr).contains("isn't paired"));
    assert!(Path::new(env!("CARGO_BIN_EXE_tandem")).exists());
}

#[test]
fn repo_links_can_be_turned_off_and_doctor_says_so() {
    let machine = Machine::new("links");
    let plan = machine.ok(&["setup", "--dry-run", "--offline", "--no-repo-links"]);
    assert!(plan.contains("repo links off"), "{plan}");
    let doctor = |machine: &Machine| {
        let done = machine.run(&["doctor"]);
        String::from_utf8_lossy(&done.stdout).into_owned()
    };
    machine.ok(&["repo-links", "off"]);
    let text = doctor(&machine);
    assert!(text.contains("repo links off"), "{text}");
    // Under TANDEM_HOME the system credential store is never used, and the journal says why.
    assert!(text.contains("not stored"), "{text}");
    machine.ok(&["repo-links", "on"]);
    assert!(doctor(&machine).contains("repo links on"));
}

/// A double click runs the program with no arguments at all, so there's nothing to read a command from.
#[test]
fn running_with_no_arguments_reports_how_this_computer_is_doing() {
    let machine = Machine::new("no-args");
    // Opening the journal is what tells a bare run that this computer is set up. TANDEM_SERVER is a port
    // nothing listens on, so no path here could reach the hosted service.
    machine.ok(&["status"]);
    let done = machine
        .command(&[])
        .env("TANDEM_SERVER", "http://127.0.0.1:1")
        .env("TANDEM_NO_BROWSER", "1")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let text =
        String::from_utf8_lossy(&done.stdout).into_owned() + &String::from_utf8_lossy(&done.stderr);
    assert!(done.status.success(), "{text}");
    assert!(text.contains("today"), "{text}");
    assert!(text.contains("not paired"), "{text}");
    assert!(text.contains("tandem login"), "{text}");
}

/// The harness each run was started under, in order.
fn harnesses(machine: &Machine) -> Vec<String> {
    machine
        .events()
        .iter()
        .filter(|e| e["event_type"] == "agent.run.start")
        .map(|e| e["payload"]["harness"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn each_harness_is_counted_under_its_own_name() {
    let machine = Machine::new("harnesses");
    let cwd = json!(machine.project);
    let claude_shaped =
        |event: &str| json!({"hook_event_name": event, "session_id": "s", "cwd": cwd});
    for source in ["qoder", "kimi", "devin", "fx", "dsh", "copilot", "coco"] {
        for event in ["UserPromptSubmit", "Stop"] {
            assert!(machine.hook(source, claude_shaped(event)).status.success());
        }
    }
    // Grok names the fields its own way.
    for event in ["UserPromptSubmit", "Stop"] {
        let payload = json!({"hook_event_name": event, "sessionId": "s", "cwd": cwd});
        assert!(machine.hook("grok", payload).status.success());
    }
    // VS Code's agent runs the same hook file as Copilot CLI; its transcript lives in VS Code's storage.
    for event in ["UserPromptSubmit", "Stop"] {
        let mut payload = claude_shaped(event);
        payload["session_id"] = json!("v");
        payload["transcript_path"] = json!("/x/workspaceStorage/1/chat.json");
        machine.hook("copilot", payload);
    }
    // Antigravity reports model calls. Only the first one of a run follows your prompt.
    let antigravity = |event: &str| {
        json!({"hookEventName": event, "conversationId": "a", "workspacePaths": [cwd],
               "terminationReason": "NO_TOOL_CALL", "fullyIdle": true,
               "toolCall": {"name": "run_command", "args": {"CommandLine": "cargo test"}}})
    };
    for event in ["PreInvocation", "PreInvocation", "PostToolUse", "Stop"] {
        let done = machine.hook("antigravity", antigravity(event));
        let answer: Value = serde_json::from_slice(&done.stdout).unwrap();
        assert_eq!(
            answer.get("decision").is_some(),
            event == "Stop",
            "{answer}"
        );
    }
    assert_eq!(
        harnesses(&machine),
        [
            "qoder",
            "kimi-code",
            "devin",
            "fx",
            "deepseek-harness",
            "copilot-cli",
            "snowflake-coco",
            "grok-build",
            "vscode-copilot",
            "antigravity",
        ]
    );
    let prompts = machine
        .types()
        .iter()
        .filter(|t| *t == "human.prompt.submit")
        .count();
    assert_eq!(prompts, 9, "DSH cannot prove a human submitted the turn");
    assert!(machine.types().contains(&"agent.tool.end".to_owned()));
}

/// Grok, Devin and fx run Claude Code's hooks as well as their own.
#[test]
fn another_harness_running_claude_hooks_is_not_counted_as_claude_code() {
    let machine = Machine::new("compat");
    let payload = |event: &str| json!({"hook_event_name": event, "session_id": "s", "cwd": machine.project, "fx_surface": "interactive"});
    // Without fx's own hooks, the report is kept and counted as fx.
    machine.hook("claude", payload("UserPromptSubmit"));
    assert_eq!(harnesses(&machine), ["fx"]);
    // With them, the copy from Claude Code's settings is a second report and is dropped.
    std::fs::create_dir_all(machine.home.join(".fx")).unwrap();
    std::fs::write(machine.home.join(".fx/hooks.json"), "hook fx --managed").unwrap();
    let before = machine.events().len();
    machine.hook("claude", payload("Stop"));
    assert_eq!(machine.events().len(), before);
}

#[test]
fn claude_hooks_run_by_snowflake_coco_are_counted_as_coco() {
    let machine = Machine::new("coco-compat");
    let payload =
        json!({"hook_event_name": "UserPromptSubmit", "session_id": "s", "cwd": machine.project});
    // CoCo loads Claude Code's user settings too, and names its project folder to every hook it runs.
    let first = machine.hook_with_env("claude", payload.clone(), &[("CORTEX_PROJECT_DIR", "/x")]);
    assert!(first.status.success());
    assert_eq!(harnesses(&machine), ["snowflake-coco"]);
    // With CoCo's own hooks in place the copy is a second report and is dropped.
    std::fs::create_dir_all(machine.home.join(".snowflake/cortex")).unwrap();
    std::fs::write(
        machine.home.join(".snowflake/cortex/hooks.json"),
        "hook coco --managed",
    )
    .unwrap();
    let before = machine.events().len();
    machine.hook_with_env("claude", payload, &[("CORTEX_PROJECT_DIR", "/x")]);
    assert_eq!(machine.events().len(), before);
}

#[test]
fn the_new_harnesses_are_connected_and_disconnected_cleanly() {
    let _alone = setup_runs_alone();
    let machine = Machine::new("new-tools");
    let kimi = "model = \"k2\"\n\n[providers.a]\nurl = \"x\"\n";
    for folder in [
        ".qoder",
        ".copilot",
        ".kimi-code",
        ".gemini/antigravity",
        ".config/devin",
        ".grok",
        ".fx",
        ".dsh",
        ".snowflake/cortex",
    ] {
        std::fs::create_dir_all(machine.home.join(folder)).unwrap();
    }
    std::fs::write(machine.home.join(".kimi-code/config.toml"), kimi).unwrap();
    let qoder = "{\n  \"model\": \"x\"\n}\n";
    std::fs::write(machine.home.join(".qoder/settings.json"), qoder).unwrap();
    let only = "qoder,kimi,antigravity-agent,devin,grok,fx,dsh,coco,copilot";
    let report = machine.ok(&["setup", "--yes", "--offline", "--only", only]);
    assert!(report.contains("DeepSeek Harness"), "{report}");
    // The older Copilot manifest ended with SessionEnd. Only the exact
    // managed file may be upgraded to include post-tool observations.
    let manifest = machine.home.join(".copilot/hooks/tandem.json");
    let current = std::fs::read_to_string(&manifest).unwrap();
    let (prefix, _) = current.split_once(",\n    \"PostToolUse\"").unwrap();
    std::fs::write(&manifest, prefix.to_owned() + "\n  }\n}\n").unwrap();
    machine.ok(&["connect", "copilot"]);
    assert_eq!(std::fs::read_to_string(&manifest).unwrap(), current);
    assert!(current.contains("PostToolUseFailure"));
    assert!(!current.contains("PreToolUse"));
    for (file, needle) in [
        (".qoder/settings.json", "hook qoder --managed"),
        (".kimi-code/config.toml", "hook kimi --managed"),
        (".gemini/config/hooks.json", "hook antigravity --managed"),
        (".config/devin/config.json", "hook devin --managed"),
        (".grok/hooks/tandem.json", "hook grok --managed"),
        (".fx/hooks.json", "hook fx --managed"),
        (".dsh/tandem.mjs", "session/event"),
        (".dsh/cordis.patch.yml", "name: ./tandem.mjs"),
        (".snowflake/cortex/hooks.json", "hook coco --managed"),
    ] {
        let text = std::fs::read_to_string(machine.home.join(file)).unwrap();
        assert!(text.contains(needle), "{file}: {text}");
    }
    let config = std::fs::read_to_string(machine.home.join(".kimi-code/config.toml")).unwrap();
    assert!(config.starts_with(kimi), "{config}");
    machine.ok(&["uninstall", "--yes"]);
    let config = std::fs::read_to_string(machine.home.join(".kimi-code/config.toml")).unwrap();
    assert_eq!(config, kimi);
    let settings = std::fs::read_to_string(machine.home.join(".qoder/settings.json")).unwrap();
    assert!(!settings.contains("tandem"), "{settings}");
    for gone in [
        ".gemini/config/hooks.json",
        ".grok/hooks/tandem.json",
        ".copilot/hooks/tandem.json",
        ".fx/hooks.json",
        ".dsh/tandem.mjs",
        ".dsh/cordis.patch.yml",
        ".snowflake/cortex/hooks.json",
    ] {
        assert!(!machine.home.join(gone).exists(), "{gone}");
    }
}

#[test]
fn hermes_preserves_existing_hooks_and_flow_style_settings() {
    let _alone = setup_runs_alone();
    let m = Machine::new("hermes");
    let dir = m.home.join(".hermes");
    std::fs::create_dir(&dir).unwrap();
    let config = dir.join("config.yaml");
    m.ok(&["setup", "--yes", "--offline", "--only", "hermes"]);
    let _stop = Stop(&m);
    for original in [
        r#"{"model":"custom"}"#,
        "# existing\n\"hooks\": {}\n",
        "model: local\n...\n",
    ] {
        std::fs::write(&config, original).unwrap();
        assert!(!m.run(&["connect", "hermes"]).status.success());
        assert_eq!(std::fs::read_to_string(&config).unwrap(), original);
    }
    let original = "model:\n  provider: custom\n";
    std::fs::write(&config, original).unwrap();
    m.ok(&["connect", "hermes"]);
    assert!(
        std::fs::read_to_string(&config)
            .unwrap()
            .contains("pre_llm_call")
    );
    m.ok(&["disconnect", "hermes"]);
    assert_eq!(std::fs::read_to_string(&config).unwrap(), original);
    m.ok(&["uninstall", "--yes"]);
}

#[test]
fn deepseek_plugin_preserves_custom_patches_and_refuses_conflicts() {
    let _alone = setup_runs_alone();
    let m = Machine::new("dsh");
    let dir = m.home.join(".dsh");
    std::fs::create_dir(&dir).unwrap();
    let patch = dir.join("cordis.patch.yml");
    let plugin = dir.join("tandem.mjs");
    let _stop = Stop(&m);
    m.ok(&["setup", "--yes", "--offline", "--only", "dsh"]);
    m.ok(&["disconnect", "dsh"]);
    for original in [
        "# disabled\n[]\n",
        "- id: custom\n  config:\n    nested:\n      []\n",
    ] {
        std::fs::write(&patch, original).unwrap();
        m.ok(&["connect", "dsh"]);
        m.ok(&["connect", "dsh"]);
        let text = std::fs::read_to_string(&patch).unwrap();
        assert_eq!(text.matches("name: ./tandem.mjs").count(), 1);
        m.ok(&["disconnect", "dsh"]);
        assert_eq!(std::fs::read_to_string(&patch).unwrap(), original);
        assert!(!plugin.exists());
    }
    for conflict in ["[ {id: private} ]", "- insert:\n    - name: ./tandem.mjs\n"] {
        std::fs::write(&patch, conflict).unwrap();
        assert!(!m.run(&["connect", "dsh"]).status.success());
        assert_eq!(std::fs::read_to_string(&patch).unwrap(), conflict);
        assert!(!plugin.exists());
    }
    m.ok(&["uninstall", "--yes"]);
}

#[cfg(target_os = "linux")]
#[test]
fn remote_input_is_scoped_to_the_submitting_pane_and_consumed_once() {
    use std::os::unix::fs::PermissionsExt;
    let _alone = setup_runs_alone();
    let machine = Machine::new("remote-timing");
    let _stop = Stop(&machine);
    let settings = machine.home.join(".claude/settings.json");
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    std::fs::write(&settings, SETTINGS).unwrap();
    // A test double for tmux's activity clock. No real sessions or terminal data.
    let tmux = machine.root.join("bin/tmux");
    std::fs::write(
        &tmux,
        r#"#!/bin/sh
[ "$1 $2 $3" = "-N list-clients -F" ] || exit 1
echo "42 %3 27 $(/bin/date +%s) 1 0 0 0 0 0 0"
"#,
    )
    .unwrap();
    std::fs::set_permissions(tmux, std::fs::Permissions::from_mode(0o755)).unwrap();
    let setup = ["setup", "--yes", "--remote", "--only", "claude"];
    let report = machine.ok(&setup);
    assert!(report.contains("tandem pair CODE"), "{report}");
    let installed = std::fs::read_to_string(&settings).unwrap();
    assert!(installed.contains("SessionStart") && installed.contains("say done"));
    let send = |server, pane, text| {
        let out = machine.hook_with_env(
            "claude",
            json!({
                "cwd":machine.project,"session_id":"test","hook_event_name":"UserPromptSubmit",
                "prompt":text
            }),
            &[("TMUX", server), ("TMUX_PANE", pane)],
        );
        assert!(out.status.success() && out.stdout.is_empty());
    };
    std::thread::sleep(Duration::from_millis(3400));
    send("/some,socket,42,0", "%3", "first test prompt");
    send("/some,socket,42,0", "%3", "second test prompt");
    send("/wrong,24,0", "%3", "other server");
    send("/some,socket,42,0", "%4", "other pane");
    let prompts: Vec<_> = machine
        .events()
        .into_iter()
        .filter(|e| e["event_type"] == "human.prompt.submit")
        .collect();
    assert_eq!(prompts.len(), 4);
    assert!(prompts[0]["payload"]["typed_ms"].as_u64().unwrap() >= 2000);
    assert_eq!(prompts[1]["payload"]["typed_ms"], 0);
    assert!(
        prompts[2..]
            .iter()
            .all(|e| e["payload"]["typed_ms"].is_null())
    );
    assert!(!serde_json::to_string(&prompts).unwrap().contains("socket"));
    machine.ok(&[
        "setup",
        "--yes",
        "--offline",
        "--remote",
        "--no-tmux",
        "--only",
        "claude",
    ]);
    send("/some,socket,42,0", "%3", "timing disabled");
    assert!(
        machine
            .events()
            .iter()
            .rev()
            .find(|e| e["event_type"] == "human.prompt.submit")
            .unwrap()["payload"]["typed_ms"]
            .is_null()
    );
    machine.ok(&["uninstall", "--yes"]);
    let kept = std::fs::read_to_string(settings).unwrap();
    assert!(kept.contains("say done") && !kept.contains("hook claude"));
}

#[test]
fn the_desktop_app_reads_days_and_settings_and_an_unpaired_board_is_refused() {
    let machine = Machine::new("history");
    let state: Value = serde_json::from_str(&machine.ok(&["history", "--days", "3"])).unwrap();
    assert_eq!(state["days"].as_array().unwrap().len(), 3);
    assert_eq!(state["sessions"], json!([]));
    assert_eq!(state["settings"]["repo_links"], true);
    machine.claude("UserPromptSubmit", json!({"prompt": "x"}));
    std::thread::sleep(Duration::from_millis(5));
    machine.claude("Stop", json!({}));
    let state: Value = serde_json::from_str(&machine.ok(&["history"])).unwrap();
    let agent = &state["sessions"][0]["agents"][0];
    assert_eq!(agent["source"], "claude");
    assert!(agent["ran_ms"].as_i64() >= agent["with_you_ms"].as_i64());
    assert!(agent["ran_ms"].as_i64() >= Some(5));
    machine.ok(&["repo-links", "off"]);
    let state: Value = serde_json::from_str(&machine.ok(&["history"])).unwrap();
    assert_eq!(state["days"].as_array().unwrap().len(), 31);
    assert_eq!(state["settings"]["repo_links"], false);
    let done = machine.command(&["board", "week"]).output().unwrap();
    assert!(!done.status.success());
    assert!(String::from_utf8_lossy(&done.stderr).contains("isn't paired"));
}

#[test]
fn source_health_separates_local_queue_dispositions_and_plain_configuration() {
    let machine = Machine::new("diagnostics");
    let read = || {
        let text = machine.ok(&["doctor", "--sources-json"]);
        assert!(!text.contains("secret-client") && !text.contains("canary"));
        serde_json::from_str::<Value>(&text).unwrap()
    };
    let empty = read();
    assert_eq!(empty["project_activity"], json!([]));
    assert_eq!(empty["ledger_visibility"], "unknown");
    let db = Connection::open(machine.state().join("recorder.sqlite3")).unwrap();
    db.execute_batch(
        "INSERT INTO projects(id,root,name) VALUES ('canary','canary','canary');
        INSERT INTO events(occurred_at_ms, source, event_type, project, body, sent, rejected, held_ms) VALUES
        (1,'pi','agent.run.start','canary','{}',0,NULL,NULL),
        (2,'pi','agent.run.start','canary','{}',0,NULL,2),
        (3,'pi','agent.run.start','canary','{}',1,NULL,NULL),
        (4,'pi','agent.run.start','canary','{}',1,'canary',NULL),
        (5,'pi','agent.run.start','canary','{}',2,NULL,NULL),
        (6,'pi','agent.run.end','canary','{}',1,NULL,NULL),
        (7,'recorder','source.health',NULL,'{}',1,NULL,NULL);"
    ).unwrap();
    assert_eq!(
        read()["project_activity"],
        json!([{"source":"pi","first_ms":1,"last_ms":5,"retained":5,
         "queued":1,"held":1,"acknowledged":1,"rejected":1,"local_only":1}])
    );
}

#[cfg(target_os = "linux")]
#[test]
fn setup_and_desktop_agree_on_detected_versions_and_aliases() {
    let m = Machine::new("host-versions");
    let bin = m.root.join("bin");
    std::fs::write(bin.join("opencode"), "").unwrap();
    std::fs::write(bin.join("freebuff"), "").unwrap();
    std::fs::write(
        bin.join("package.json"),
        r#"{"name":"opencode-ai","version":"2.1.0"}"#,
    )
    .unwrap();
    let preview = m.ok(&["setup", "--offline", "--dry-run", "--skip", "codebuff"]);
    assert!(preview.contains("OpenCode v2") && !preview.contains("OpenChamber"));
    assert!(!preview.contains("Freebuff"));
    let report: Value = serde_json::from_str(&m.ok(&["doctor", "--sources-json"])).unwrap();
    let detected = |name: &str| {
        report["integrations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == name && t["detected"] == true)
    };
    assert!(detected("opencode2") && !detected("opencode"));
    assert!(detected("freebuff"));
    std::fs::write(bin.join("cline"), "").unwrap();
    std::fs::write(
        bin.join("package.json"),
        r#"{"name":"cline","version":"2.0.0"}"#,
    )
    .unwrap();
    assert!(
        !m.ok(&["setup", "--offline", "--dry-run"])
            .contains("Cline 3")
    );
}

#[cfg(target_os = "linux")]
#[test]
fn opencode_v2_requires_explicit_choice_and_supports_the_shared_executable() {
    let _alone = setup_runs_alone();
    let m = Machine::new("opencode2");
    std::fs::write(m.root.join("bin/opencode"), "").unwrap();
    assert!(
        !m.ok(&["setup", "--dry-run", "--offline"])
            .contains("OpenCode v2")
    );
    let _stop = Stop(&m);
    let log = m.ok(&["setup", "--yes", "--offline", "--only", "opencode2"]);
    let plugins = m.home.join(".config/opencode/plugins");
    let installed = plugins.join("tandem-recorder/server.js");
    assert!(installed.is_file(), "{log}");
    assert!(!plugins.join("tandem.js").exists());
    let report = || {
        let report: Value = serde_json::from_str(&m.ok(&["doctor", "--sources-json"])).unwrap();
        assert_eq!(report["project_activity"], json!([]));
        report["integrations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == "opencode2")
            .unwrap()
            .clone()
    };
    assert_eq!(report()["current_template"], true);
    assert!(!m.run(&["connect", "openchamber"]).status.success());
    assert!(!plugins.join("tandem.js").exists());
    std::fs::write(
        &installed,
        "// Managed by tandem setup. Edited by the owner",
    )
    .unwrap();
    assert_eq!(report()["state"], "different_template");
    let refusal = m.command(&["uninstall", "--yes"]).output().unwrap();
    assert!(!refusal.status.success());
    assert_eq!(
        std::fs::read_to_string(installed).unwrap(),
        "// Managed by tandem setup. Edited by the owner"
    );
}

#[test]
fn additional_tool_hooks_pair_without_copying_payloads() {
    for source in ["gemini", "qwen", "droid", "copilot"] {
        let machine = Machine::new(source);
        let phases: &[&str] = match source {
            "gemini" => &["BeforeAgent", "BeforeTool", "AfterTool", "AfterAgent"],
            "copilot" => &["UserPromptSubmit", "PostToolUseFailure", "Stop"],
            "qwen" => &[
                "UserPromptSubmit",
                "PreToolUse",
                "PostToolUseFailure",
                "StopFailure",
            ],
            _ => &["UserPromptSubmit", "PreToolUse", "PostToolUse", "Stop"],
        };
        for phase in phases {
            let payload = json!({"hook_event_name":phase, "session_id":"canary-session", "cwd":machine.project,
                "tool_name":"Read","tool_use_id":"canary-tool","tool_input":{"path":"canary-file"},
                "tool_response":{"error":"canary-result"},"prompt":"canary-prompt"});
            assert!(machine.hook(source, payload).status.success());
        }
        let events = machine.events();
        assert!(!format!("{events:?}").contains("canary"), "{source}");
        let calls: Vec<_> = events
            .iter()
            .filter(|e| e["event_type"].as_str().unwrap().starts_with("agent.tool."))
            .collect();
        assert_eq!(calls.len(), 2, "{source} {events:?}");
        assert_eq!(
            calls[0]["payload"]["operation_id"],
            calls[1]["payload"]["operation_id"]
        );
        if source != "droid" {
            assert_eq!(calls[1]["payload"]["result"], "error", "{source}");
        }
        if source == "qwen" {
            assert_eq!(events.last().unwrap()["payload"]["status"], "failed");
        }
    }
}

#[cfg(unix)]
#[test]
fn acp_forwards_the_original_protocol_and_only_records_closed_machine_intervals() {
    use std::io::{BufRead, BufReader};
    for version in [1, 2] {
        let machine = Machine::new("acp");
        machine.ok(&["add", machine.project.to_str().unwrap()]);
        // The peer echoes each request before returning one response line.
        let mut child = machine.command(&["acp","--","/bin/sh","-c",
            r#"while IFS= read -r q && IFS= read -r r; do printf '%s\n%s\n' "$q" "$r"; done; exit 17"#])
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut input = child.stdin.take().unwrap();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        let mut exchange = |mut request: Value, mut response: Value| {
            request["jsonrpc"] = json!("2.0");
            response["jsonrpc"] = json!("2.0");
            writeln!(input, "{request}\n{response}").unwrap();
            for expected in [request, response] {
                let mut line = String::new();
                out.read_line(&mut line).unwrap();
                assert_eq!(line, format!("{expected}\n"));
            }
            std::thread::sleep(Duration::from_millis(12));
        };
        exchange(
            json!({"id":1,"method":"initialize"}),
            json!({"id":1,"result":{"protocolVersion":version}}),
        );
        exchange(
            json!({"id":2,"method":"session/new","params":{"cwd":machine.project}}),
            json!({"id":2,"result":{"sessionId":"canary"}}),
        );
        let prompt = |id| json!({"id":id,"method":"session/prompt","params":{"sessionId":"canary","prompt":[{"text":"canary-prompt"}]}});
        let noop = json!({"method":"unrelated"});
        if version == 1 {
            exchange(prompt(3), noop.clone());
            exchange(
                json!({"method":"session/cancel"}),
                json!({"id":3,"result":{"stopReason":"cancelled"}}),
            );
            exchange(prompt(4), noop.clone());
        } else {
            exchange(prompt(3), json!({"id":3,"result":{"messageId":"canary"}}));
            for state in [
                "running",
                "running",
                "requires_action",
                "running",
                "idle",
                "running",
            ] {
                exchange(
                    noop.clone(),
                    json!({"method":"session/update","params":{"sessionId":"canary","update":{"sessionUpdate":"state_update","state":state}}}),
                );
            }
        }
        exchange(
            json!({"id":5,"method":"session/load","params":{"sessionId":"canary","cwd":machine.project,"additionalDirectories":[machine.home]}}),
            json!({"id":5,"result":{}}),
        );
        exchange(prompt(6), noop.clone());
        exchange(
            noop.clone(),
            json!({"id":6,"result":{"stopReason":"end_turn"}}),
        );
        exchange(
            noop,
            json!({"method":"session/update","params":{"sessionId":"canary","update":{"sessionUpdate":"state_update","state":"idle"}}}),
        );
        drop(input);
        assert_eq!(child.wait().unwrap().code(), Some(17));
        let events = machine.events();
        assert_eq!(events.len(), version * 2);
        assert!(!format!("{events:?}").contains("canary"));
        assert!(
            events
                .iter()
                .all(|e| e["actor"] == "agent" && e["source_id"] == format!("acp-v{version}"))
        );
        for pair in events.as_chunks::<2>().0 {
            assert_eq!(pair[0]["run_id"], pair[1]["run_id"]);
            assert_eq!(pair[0]["event_type"], "agent.run.start");
            assert_eq!(pair[1]["event_type"], "agent.run.end");
        }
        if version == 1 {
            assert_eq!(events[1]["payload"]["status"], "interrupted");
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn native_agent_installers_execute_and_remove_only_their_entries() {
    let _alone = setup_runs_alone();
    let m = Machine::new("native-agents");
    let cases = [
        (
            "junie",
            ".junie/config.json",
            "UserPromptSubmit",
            "StopFailure",
        ),
        ("trae-agent", ".trae/hooks.json", "UserPromptSubmit", "Stop"),
        (
            "cascade",
            ".codeium/windsurf/hooks.json",
            "pre_user_prompt",
            "post_cascade_response",
        ),
        ("augment", ".augment/settings.json", "PreToolUse", "Stop"),
        (
            "commandcode",
            ".commandcode/settings.json",
            "PreToolUse",
            "Stop",
        ),
        ("crush", ".config/crush/crush.json", "TurnStart", "TurnEnd"),
        (
            "kiro-agent",
            ".kiro/hooks/tandem.json",
            "UserPromptSubmit",
            "Stop",
        ),
        ("vibe", ".vibe/hooks.toml", "pre_agent", "notification"),
    ];
    let original = json!({"theme":"light","hooks":{"Stop":[{"command":"keep me"}]}});
    for (agent, file, _, _) in cases {
        let path = m.home.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        if !matches!(agent, "vibe" | "kiro-agent") {
            std::fs::write(&path, original.to_string()).unwrap();
        }
    }
    std::fs::write(m.root.join("bin/cline"), "").unwrap();
    let _stop = Stop(&m);
    let report = m.ok(&["setup", "--offline", "--yes"]);
    assert!(
        m.home.join(".cline/plugins/tandem.js").is_file(),
        "{report}"
    );
    for (name, file, start, end) in cases {
        let path = m.home.join(file);
        let installed =
            std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("{name}: {report}"));
        m.ok(&["connect", name]);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), installed);
        let command = |event: &str| -> String {
            if name == "vibe" {
                return installed
                    .split("[[hooks]]")
                    .find(|t| t.contains(&format!("type = \"{event}\"")))
                    .unwrap()
                    .lines()
                    .find_map(|s| s.strip_prefix("command = "))
                    .map(|s| serde_json::from_str(s).unwrap())
                    .unwrap();
            }
            let config: Value = serde_json::from_str(&installed).unwrap();
            if name == "kiro-agent" {
                return config["hooks"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|v| v["trigger"] == event)
                    .unwrap()["action"]["command"]
                    .as_str()
                    .unwrap()
                    .to_owned();
            }
            let last = config["hooks"][event].as_array().unwrap().last().unwrap();
            last["command"]
                .as_str()
                .or_else(|| last["hooks"][0]["command"].as_str())
                .unwrap()
                .to_owned()
        };
        for event in [start, end, end] {
            let mut body = json!({"session_id":"session-canary","cwd":m.project,"hook_event_name":event,"prompt":"private-canary","last_assistant_message":"reply-canary"});
            match name {
                "junie" => {
                    body["cwd"] = json!(m.home.join(".junie"));
                    body["project_path"] = json!(m.project);
                }
                "vibe" => {
                    body["agent_name"] = json!("default");
                    body["parent_session_id"] = Value::Null;
                    body["notification_type"] = json!("turn_completed");
                }
                "augment" => {
                    body = json!({"conversation_id":"session-canary","workspace_roots":[m.project],"hook_event_name":event,"agent_stop_cause":"end_turn"})
                }
                "crush" => {
                    body = json!({"session_id":"session-canary","cwd":m.project,"event":event})
                }
                "cascade" => {
                    body = json!({"trajectory_id":"session-canary","agent_action_name":event})
                }
                _ => {}
            }
            let mut child = Command::new("/bin/sh")
                .args(["-c", &command(event)])
                .current_dir(&m.project)
                .env_clear()
                .env("HOME", &m.home)
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(body.to_string().as_bytes())
                .unwrap();
            assert!(child.wait().unwrap().success());
        }
        let events: Vec<_> = m
            .events()
            .into_iter()
            .filter(|v| v["source_id"] == name)
            .collect();
        assert_eq!(events.len(), 2, "{name}: {events:?}");
        assert_eq!(events[0]["event_type"], "agent.run.start");
        assert_eq!(events[1]["event_type"], "agent.run.end");
        assert_eq!(events[0]["run_id"], events[1]["run_id"]);
        assert!(events.iter().all(|v| v["actor"] == "agent"));
        assert!(!format!("{events:?}").contains("canary"));
        if name == "junie" {
            assert_eq!(events[1]["payload"]["status"], "failed");
        }
        if name == "vibe" {
            let edited = installed.replace("timeout = 3.0", "timeout = 4.0");
            std::fs::write(&path, &edited).unwrap();
            for action in ["connect", "disconnect"] {
                assert!(!m.run(&[action, name]).status.success());
                assert_eq!(std::fs::read_to_string(&path).unwrap(), edited);
            }
            std::fs::write(&path, &installed).unwrap();
        }
        m.ok(&["disconnect", name]);
        if !matches!(name, "kiro-agent" | "vibe") {
            let data: Value =
                serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
            assert_eq!(data["theme"], "light");
            assert_eq!(data["hooks"], original["hooks"]);
        }
    }
    assert!(
        !m.home
            .join(".local/share/tandem/bin/tandem-augment.sh")
            .exists()
    );
    m.ok(&["uninstall", "--yes"]);
}

#[test]
fn machine_callbacks_never_borrow_ambiguous_roots_or_other_projects() {
    let m = Machine::new("machine-edges");
    let elsewhere = m.home.join("other");
    std::fs::create_dir_all(elsewhere.join(".git")).unwrap();
    m.hook("augment",json!({"conversation_id":"x","workspace_roots":[m.project,elsewhere],"hook_event_name":"PreToolUse"}));
    m.hook("junie",json!({"session_id":"x","cwd":m.project,"project_path":"relative","hook_event_name":"UserPromptSubmit"}));
    for source in ["capy", "pi-durable", "roo", "dsh"] {
        let send = |event: &str, cwd: &Path, parent: Option<&str>| {
            m.hook(source,json!({"session_id":"private","hook_event_name":event,"cwd":cwd,"parent_session_id":parent}));
        };
        send("start", &m.project, Some("parent"));
        send("start", &m.project, None);
        send("stop", &elsewhere, None);
        send("stop", &m.project, None);
        send("stop", &m.project, None);
        if source == "roo" {
            m.ok(&["disconnect", "roo-code"]);
            send("start", &m.project, None);
            send("stop", &m.project, None);
        }
    }
    assert_eq!(m.types(), ["agent.run.start", "agent.run.end"].repeat(4));
}

#[cfg(unix)]
#[test]
fn aider_propagates_status_and_discards_local_log() {
    use std::os::unix::fs::PermissionsExt;
    let m = Machine::new("aider");
    m.ok(&["add", m.project.to_str().unwrap()]);
    let file = m.root.join("bin/aider");
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    std::fs::write(&file,format!(r#"#!/bin/sh
echo "$AIDER_ANALYTICS_LOG" > log-path
echo '{{"event":"message_send_starting","properties":{{"key":"canary"}},"time":{}}}' >> "$AIDER_ANALYTICS_LOG"
echo '{{"event":"message_send","time":{now}}}' >> "$AIDER_ANALYTICS_LOG"
exit 7
"#,now-2)).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700)).unwrap();
    let result = m
        .command(&["aider", "--", "--model", "test"])
        .current_dir(&m.project)
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(7), "{result:?}");
    let path = std::fs::read_to_string(m.project.join("log-path")).unwrap();
    assert!(!Path::new(path.trim()).exists());
    assert_eq!(m.types(), ["agent.run.start", "agent.run.end"]);
    assert!(!format!("{:?}", m.events()).contains("canary"));
}

/// Sends each message through the program and back, then returns what was recorded.
#[cfg(unix)]
fn relayed(name: &str, program: &[&str], messages: impl Fn(&Machine) -> Vec<Value>) -> Vec<Value> {
    use std::io::{BufRead, BufReader};
    let m = Machine::new(name);
    let project = m.project.to_str().unwrap();
    m.ok(&["add", project]);
    let mut args = program.to_vec();
    if name.starts_with("mcp") {
        args.extend(["--project", project]);
    }
    let echo = r#"while IFS= read -r q; do printf '%s\n' "$q"; done"#;
    args.extend(["--", "/bin/sh", "-c", echo]);
    let mut child = m
        .command(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    for mut message in messages(&m) {
        message["jsonrpc"] = json!("2.0");
        writeln!(input, "{message}").unwrap();
        out.read_line(&mut String::new()).unwrap();
        std::thread::sleep(Duration::from_millis(12));
    }
    drop(input);
    assert!(child.wait().unwrap().success());
    m.events()
}

#[cfg(unix)]
#[test]
fn mcp_calls_without_a_handshake_count_only_once_they_are_complete() {
    let meta = |version: &str| {
        json!({"io.modelcontextprotocol/protocolVersion":version,
            "io.modelcontextprotocol/clientInfo":{"name":"canary"},"io.modelcontextprotocol/clientCapabilities":{}})
    };
    let call = |id: i64, meta: Value| json!({"id":id,"method":"tools/call","params":{"name":"canary","_meta":meta}});
    let events = relayed("mcp-modern", &["mcp"], |_| {
        vec![
            call(1, meta("2026-07-28")),
            json!({"id":1,"result":{"resultType":"complete","content":[]}}),
            call(2, meta("2026-07-28")),
            json!({"id":2,"result":{"resultType":"complete","isError":true}}),
            call(3, meta("2026-07-28")),
            json!({"id":3,"result":{"resultType":"input_required"}}),
            call(4, meta("2026-07-28")),
            json!({"id":4,"error":{"code":-32602}}),
            call(5, meta("2031-01-01")),
            json!({"id":5,"result":{"resultType":"complete"}}),
            call(6, json!({"progressToken":1})),
            json!({"id":6,"result":{"content":[]}}),
        ]
    });
    let ends: Vec<_> = events
        .iter()
        .filter(|e| e["event_type"] == "agent.run.end")
        .map(|e| e["payload"]["status"].as_str().unwrap())
        .collect();
    assert_eq!(ends, ["completed", "failed"]);
    assert!(!format!("{events:?}").contains("canary"));

    // A peer with a handshake may send `_meta` too, for progress.
    let events = relayed("mcp-progress", &["mcp"], |_| {
        vec![
            json!({"id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}),
            json!({"id":1,"result":{"protocolVersion":"2025-11-25"}}),
            call(2, json!({"progressToken":1})),
            json!({"id":2,"result":{"content":[]}}),
        ]
    });
    assert_eq!(events.len(), 2);
}

#[cfg(unix)]
#[test]
fn reloading_an_acp_session_keeps_the_turn_running_in_it() {
    for (name, elsewhere) in [("acp-reload", false), ("acp-moved", true)] {
        let events = relayed(name, &["acp"], |m| {
            let cwd = if elsewhere { &m.home } else { &m.project };
            vec![
                json!({"id":1,"method":"initialize"}),
                json!({"id":1,"result":{"protocolVersion":1}}),
                json!({"id":2,"method":"session/new","params":{"cwd":m.project}}),
                json!({"id":2,"result":{"sessionId":"s"}}),
                json!({"id":3,"method":"session/prompt","params":{"sessionId":"s"}}),
                json!({"id":4,"method":"session/load","params":{"sessionId":"s","cwd":cwd}}),
                json!({"id":4,"result":{}}),
                json!({"id":3,"result":{"stopReason":"end_turn"}}),
            ]
        });
        assert_eq!(events.len(), if elsewhere { 0 } else { 2 }, "{name}");
    }
}

#[cfg(unix)]
#[test]
fn a_junie_turn_ends_where_it_began_however_its_folder_is_written() {
    let m = Machine::new("junie-paths");
    m.ok(&["add", m.project.to_str().unwrap()]);
    let link = m.home.join("link");
    std::os::unix::fs::symlink(&m.project, &link).unwrap();
    let inside = m.project.join("src");
    std::fs::create_dir_all(&inside).unwrap();
    for from in [&link, &inside] {
        for (event, path) in [("UserPromptSubmit", from), ("Stop", &m.project)] {
            m.hook(
                "junie",
                json!({"session_id":"one","cwd":m.home,"project_path":path,"hook_event_name":event}),
            );
        }
    }
    let events = m.events();
    assert_eq!(events.len(), 4, "{events:?}");
    for pair in events.as_chunks::<2>().0 {
        assert_eq!(pair[0]["run_id"], pair[1]["run_id"]);
        assert_eq!(pair[1]["payload"]["status"], "completed");
    }
}

#[cfg(unix)]
#[test]
fn mcp_is_transparent_and_pairs_concurrent_calls_by_id() {
    use std::io::{BufRead, BufReader};
    let m = Machine::new("mcp");
    let project = m.project.to_str().unwrap();
    m.ok(&["add", project]);
    let mut child = m
        .command(&[
            "mcp",
            "--project",
            project,
            "--",
            "/bin/sh",
            "-c",
            r#"while IFS= read -r q; do printf '%s\n' "$q"; done; exit 19"#,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut send = |mut msg: Value| {
        msg["jsonrpc"] = json!("2.0");
        writeln!(input, "{msg}").unwrap();
        let mut reply = String::new();
        out.read_line(&mut reply).unwrap();
        assert_eq!(reply, format!("{msg}\n"));
    };
    send(
        json!({"id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{"sampling":{}}}}),
    );
    send(json!({"id":1,"result":{"protocolVersion":"2025-11-25"}}));
    for id in [2, 3, 4] {
        send(
            json!({"id":id,"method":"tools/call","params":{"name":"secret","arguments":{"token":"canary"}}}),
        );
    }
    // The echo server initiates sampling with the same ID as an open tool.
    // The response below travels once in each direction, closing both.
    send(
        json!({"id":2,"method":"sampling/createMessage","params":{"messages":[{"content":{"type":"text","text":"canary"}}],"maxTokens":100}}),
    );
    std::thread::sleep(Duration::from_millis(25));
    send(json!({"id":3,"result":{"isError":true,"content":[{"text":"canary"}]}}));
    send(json!({"id":2,"result":{"content":[]}}));
    send(json!({"id":2,"error":{"message":"canary"}}));
    drop(input);
    assert_eq!(child.wait().unwrap().code(), Some(19));
    let events = m.events();
    assert_eq!(events.len(), 6);
    assert_eq!(events[1]["payload"]["status"], "failed");
    assert_eq!(events[3]["payload"]["status"], "completed");
    assert_eq!(events[5]["payload"]["status"], "completed");
    assert_ne!(events[3]["run_id"], events[5]["run_id"]);
    assert!(
        events
            .iter()
            .all(|v| v["source_id"] == "mcp" && v["actor"] == "agent")
    );
    assert!(!format!("{events:?}").contains("canary"));
}

#[cfg(target_os = "linux")]
#[test]
fn setup_detects_new_metadata_sources_and_zed_requires_its_own_opt_in() {
    let _alone = setup_runs_alone();
    let m = Machine::new("metadata");
    let desktop = m.home.join(".config/freebuff-desktop/projects/local");
    std::fs::create_dir_all(&desktop).unwrap();
    let host = Connection::open(desktop.join("desktop-v2.db")).unwrap();
    host.execute_batch("PRAGMA journal_mode=WAL;
        CREATE TABLE projects(id,root_path);
        CREATE TABLE threads(id,project_id,project_path,worktree_path,last_prompt_at,last_turn_finished_at,
            last_turn_outcome,turn_state,sponsored,auto_run,coordinator,execution_target);").unwrap();
    host.execute("INSERT INTO projects VALUES(1,?1)", [m.project.to_str()])
        .unwrap();
    let work = m.home.join(".config/manicode/projects/p/chats/chat");
    std::fs::create_dir_all(&work).unwrap();
    let t3 = m.home.join(".t3/userdata");
    std::fs::create_dir_all(&t3).unwrap();
    let db = Connection::open(t3.join("statev2.sqlite")).unwrap();
    db.execute_batch("CREATE TABLE orchestration_v2_projection_runs (run_id,thread_id,provider,status,requested_at,completed_at);
        CREATE TABLE orchestration_v2_projection_threads (thread_id,project_id,payload_json,deleted_at,archived_at);
        CREATE TABLE projection_projects (project_id,workspace_root,deleted_at,archived_at);
        INSERT INTO orchestration_v2_projection_threads VALUES('t',1,'{\"worktreePath\":null}',NULL,NULL);").unwrap();
    db.execute(
        "INSERT INTO projection_projects VALUES(1,?1,NULL,NULL)",
        [m.project.to_str()],
    )
    .unwrap();
    let zed = m.home.join(".config/zed/settings.json");
    std::fs::create_dir_all(zed.parent().unwrap()).unwrap();
    std::fs::create_dir_all(m.home.join(".local/share/zed")).unwrap();
    let original = "{\n // keep this\n \"log\":{\"project\":\"warn\",},\n \"font_size\":15,\n}";
    std::fs::write(&zed, original).unwrap();
    let _stop = Stop(&m);
    m.ok(&["add", m.project.to_str().unwrap()]);
    let report = m.ok(&["setup", "--offline", "--yes", "--skip", "wakatime"]);
    assert!(
        report.contains("Freebuff Desktop") && report.contains("T3 Code"),
        "{report}"
    );
    assert_eq!(std::fs::read_to_string(&zed).unwrap(), original);
    m.ok(&["connect", "zed-agent"]);
    let configured = std::fs::read_to_string(&zed).unwrap();
    assert!(configured.contains("trace") && configured.contains("// keep this"));
    m.ok(&["disconnect", "zed-agent"]);
    let after = std::fs::read_to_string(&zed).unwrap();
    assert!(!after.contains("trace") && after.contains("// keep this") && after.contains("warn"));
    let start = chrono::Utc::now();
    std::thread::sleep(Duration::from_millis(50));
    let end = chrono::Utc::now();
    host.execute(
        "INSERT INTO threads VALUES
        ('canary',1,?1,NULL,?2,?3,'completed','idle',NULL,0,0,'local'),
        ('incomplete',1,?1,NULL,?2,?3,'completed','running',NULL,0,0,'local'),
        ('sponsored',1,?1,NULL,?2,?3,'completed','idle','yes',0,0,'local'),
        ('automatic',1,?1,NULL,?2,?3,'completed','idle',NULL,1,0,'local'),
        ('unbound',1,'/unknown',NULL,?2,?3,'completed','idle',NULL,0,0,'cloud')",
        rusqlite::params![
            m.project.to_str(),
            start.timestamp_millis(),
            end.timestamp_millis()
        ],
    )
    .unwrap();
    db.execute("INSERT INTO orchestration_v2_projection_runs VALUES('canary','t','codex','completed',?1,?2)",
        [start.to_rfc3339(),end.to_rfc3339()]).unwrap();
    std::fs::write(
        work.join("run-state.json"),
        json!({"sessionState":{"fileContext":{"projectRoot":m.project},
        "mainAgentState":{"lastActivityAt":end.timestamp_millis()}}})
        .to_string(),
    )
    .unwrap();
    std::fs::write(work.join("chat-messages.json"),json!([{"variant":"user","id":format!("user-{}",start.timestamp_millis()),"content":"canary"},
        {"id":format!("ai-{}-abc",start.timestamp_millis()),"variant":"ai","isComplete":true}]).to_string()).unwrap();
    let runs = || {
        m.events()
            .into_iter()
            .filter(|v| {
                matches!(
                    v["source_id"].as_str(),
                    Some("freebuff" | "freebuff-desktop" | "t3code")
                )
            })
            .collect::<Vec<_>>()
    };
    let until = std::time::Instant::now() + Duration::from_secs(12);
    while runs().len() < 6 && std::time::Instant::now() < until {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(runs().len(), 6, "{report} {:?}", runs());
    assert_eq!(
        runs()
            .iter()
            .filter(|v| v["source_id"] == "freebuff-desktop" && v["actor"] == "agent")
            .count(),
        2
    );
    m.ok(&["disconnect", "freebuff-desktop"]);
    assert!(!format!("{:?}", runs()).contains("canary"));
    m.ok(&["disconnect", "codebuff"]);
    m.ok(&["disconnect", "t3code"]);
    m.ok(&["uninstall", "--yes"]);
}
