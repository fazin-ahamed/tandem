// SPDX-License-Identifier: AGPL-3.0-only
//! Everything the app knows comes from the `tandem` command on this computer, which prints JSON. The app never reads
//! the journal or the device key, and never talks to the server by itself.

use serde_json::Value;
use std::ops::Range;
use std::path::PathBuf;
use std::process::{Command, Stdio};

pub const MINUTE: i64 = 60_000;
pub const HOUR: i64 = 60 * MINUTE;

fn tandem() -> PathBuf {
    if let Some(chosen) = std::env::var_os("TANDEM_BIN") {
        return chosen.into();
    }
    let name = if cfg!(windows) {
        "tandem.exe"
    } else {
        "tandem"
    };
    let beside = std::env::current_exe()
        .ok()
        .and_then(|me| Some(me.parent()?.join(name)));
    let installed = std::env::home_dir().map(|home| home.join(".local/bin").join(name));
    beside
        .into_iter()
        .chain(installed)
        .find(|path| path.is_file())
        .unwrap_or_else(|| name.into())
}

/// Runs `tandem` and returns what it printed, or what it said went wrong. Blocks, so call it off the main thread.
pub fn run(args: &[&str]) -> Result<String, String> {
    let mut command = Command::new(tandem());
    command.args(args).stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // No console window flashes up for each call.
        command.creation_flags(0x0800_0000);
    }
    let out = command
        .output()
        .map_err(|e| format!("Couldn't run the tandem command: {e}"))?;
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_owned();
    if out.status.success() {
        return Ok(text(&out.stdout));
    }
    let said = [text(&out.stderr), text(&out.stdout)];
    let said = said.iter().find(|s| !s.is_empty()).cloned();
    let said = said.unwrap_or_else(|| format!("The tandem command failed ({})", out.status));
    Err(sentence(said.strip_prefix("tandem: ").unwrap_or(&said)))
}

/// The recorder's errors start small, for a terminal. Here they stand on their own.
fn sentence(said: &str) -> String {
    let mut letters = said.chars();
    letters.next().map_or(String::new(), |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

fn read(args: &[&str]) -> Result<Value, String> {
    let text = run(args)?;
    serde_json::from_str(&text).map_err(|_| "The recorder said something unexpected.".to_owned())
}

fn ms(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0)
}

fn text(v: &Value) -> Option<String> {
    v.as_str().filter(|s| !s.is_empty()).map(str::to_owned)
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

/// Time, split by who was there. `you` is just you.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Clock {
    pub you: i64,
    pub tandem: i64,
    pub alone: i64,
}

impl Clock {
    pub fn counted(&self) -> i64 {
        self.you + self.tandem
    }

    fn of_counted(v: &Value) -> Clock {
        let tandem = ms(&v["with_agent_ms"]);
        Clock {
            you: (ms(&v["counted_ms"]) - tandem).max(0),
            tandem,
            alone: ms(&v["agent_alone_ms"]),
        }
    }
}

impl std::iter::Sum for Clock {
    fn sum<I: Iterator<Item = Clock>>(all: I) -> Clock {
        all.fold(Clock::default(), |a, b| Clock {
            you: a.you + b.you,
            tandem: a.tandem + b.tandem,
            alone: a.alone + b.alone,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    You,
    Tandem,
    Alone,
}

impl Kind {
    pub fn said(self) -> &'static str {
        match self {
            Kind::You => "just you",
            Kind::Tandem => "in tandem",
            Kind::Alone => "agent alone",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub at: Range<i64>,
    pub kind: Kind,
}

fn kind(v: &Value) -> Option<Kind> {
    Some(match v.as_str()? {
        "you" => Kind::You,
        "with_agent" => Kind::Tandem,
        "agent_alone" => Kind::Alone,
        _ => return None,
    })
}

/// How long one agent ran, and how much of that was with you.
#[derive(Clone, Debug, PartialEq)]
pub struct Agent {
    pub source: String,
    pub with_you: i64,
    pub ran: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub at: Range<i64>,
    pub project: String,
    pub agents: Vec<Agent>,
    pub clock: Clock,
    pub pieces: Vec<Piece>,
}

impl Session {
    pub fn kind(&self) -> Kind {
        match self.clock {
            Clock { tandem: 1.., .. } => Kind::Tandem,
            Clock { you: 1.., .. } => Kind::You,
            _ => Kind::Alone,
        }
    }

    pub fn agent_names(&self) -> String {
        let names: Vec<_> = self.agents.iter().map(|a| agent_name(&a.source)).collect();
        names.join(" and ")
    }

    /// Enough to find it again after a refresh, when a running session has grown.
    pub fn key(&self) -> (i64, String) {
        (self.at.start, self.project.clone())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Day {
    pub at: Range<i64>,
    pub clock: Clock,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Settings {
    pub auto_connect: bool,
    pub auto_update: bool,
    pub repo_links: bool,
    pub window_check: bool,
}

/// The month this computer remembers. Days run oldest first and end with today. Sessions run newest first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct History {
    pub days: Vec<Day>,
    pub sessions: Vec<Session>,
    pub settings: Settings,
}

pub fn history() -> Result<History, String> {
    read(&["history"]).map(|v| history_of(&v))
}

fn history_of(v: &Value) -> History {
    let span = |v: &Value| ms(&v["start_ms"])..ms(&v["end_ms"]);
    let on = |key: &str| v["settings"][key].as_bool().unwrap_or(false);
    History {
        days: list(&v["days"])
            .iter()
            .map(|d| Day {
                at: span(d),
                clock: Clock::of_counted(d),
            })
            .collect(),
        sessions: list(&v["sessions"])
            .iter()
            .map(|s| Session {
                at: span(s),
                project: text(&s["project"]).unwrap_or_else(|| "Unnamed project".to_owned()),
                agents: list(&s["agents"])
                    .iter()
                    .filter_map(|a| {
                        Some(Agent {
                            source: text(&a["source"])?,
                            with_you: ms(&a["with_you_ms"]),
                            ran: ms(&a["ran_ms"]),
                        })
                    })
                    .collect(),
                clock: Clock::of_counted(s),
                pieces: list(&s["pieces"])
                    .iter()
                    .filter_map(|p| {
                        Some(Piece {
                            at: ms(&p[0])..ms(&p[1]),
                            kind: kind(&p[2])?,
                        })
                    })
                    .collect(),
            })
            .collect(),
        settings: Settings {
            auto_connect: on("auto_connect"),
            auto_update: on("auto_update"),
            repo_links: on("repo_links"),
            window_check: on("window_check"),
        },
    }
}

/// Work seen while paused. It waits here until you say whether it counts.
#[derive(Clone, Debug, PartialEq)]
pub struct Held {
    pub from: i64,
    pub counted: i64,
    pub project: Option<String>,
    pub agent: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Current {
    pub project: Option<String>,
    pub agent: Option<String>,
}

/// What the recorder is doing now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Now {
    pub at: i64,
    pub version: String,
    /// A newer release that isn't installed yet.
    pub update: Option<String>,
    pub computer: String,
    pub paired: bool,
    pub server: String,
    pub sent: Option<i64>,
    pub problem: Option<String>,
    /// Paused, and until when if it ends by itself.
    pub paused: Option<Option<i64>>,
    pub held: Option<Held>,
    pub current: Option<Current>,
    pub clock: Clock,
    pub pieces: Vec<Piece>,
}

pub fn now() -> Result<Now, String> {
    read(&["widget"]).map(|v| now_of(&v))
}

fn now_of(v: &Value) -> Now {
    let present = |key: &str| Some(&v[key]).filter(|v| v.is_object());
    let day = &v["day"];
    Now {
        at: ms(&v["now_ms"]),
        version: text(&v["version"]).unwrap_or_default(),
        update: text(&v["update"]),
        computer: text(&v["computer"]).unwrap_or_else(|| "This computer".to_owned()),
        paired: v["paired"].as_bool().unwrap_or(false),
        server: text(&v["dashboard"]).unwrap_or_default(),
        sent: v["sent_ms"].as_i64(),
        problem: text(&v["problem"]),
        paused: present("paused").map(|p| p["until_ms"].as_i64()),
        held: present("held").map(|h| Held {
            from: ms(&h["from_ms"]),
            counted: ms(&h["counted_ms"]),
            project: text(&h["project"]),
            agent: text(&h["agent"]),
        }),
        current: present("current").map(|c| Current {
            project: text(&c["project"]),
            agent: text(&c["agent"]),
        }),
        clock: Clock::of_counted(day),
        pieces: list(&v["segments"])
            .iter()
            .filter_map(|p| {
                Some(Piece {
                    at: ms(&p["start_ms"])..ms(&p["end_ms"]),
                    kind: kind(&p["kind"])?,
                })
            })
            .collect(),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tool {
    pub name: String,
    pub label: String,
    pub source: String,
    pub connected: bool,
    /// Connected by an older or an edited Tandem file.
    pub outdated: bool,
    pub last: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tools {
    pub running: bool,
    pub found: Vec<Tool>,
}

pub fn tools() -> Result<Tools, String> {
    read(&["doctor", "--sources-json"]).map(|v| tools_of(&v))
}

fn tools_of(v: &Value) -> Tools {
    let seen = list(&v["project_activity"]);
    Tools {
        running: v["running"].as_bool().unwrap_or(true),
        found: list(&v["integrations"])
            .iter()
            .filter(|t| t["detected"] == true)
            .filter_map(|t| {
                let source = text(&t["source"])?;
                let connected = t["configured"] == true;
                let last = seen.iter().find(|a| a["source"] == t["source"]);
                Some(Tool {
                    name: text(&t["name"])?,
                    label: text(&t["label"])?,
                    connected,
                    outdated: t["state"] == "different_template",
                    last: last.filter(|_| connected).map(|a| ms(&a["last_ms"])),
                    source,
                })
            })
            .collect(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Period {
    Week,
    Month,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub rank: i64,
    pub name: String,
    pub counted: i64,
    pub me: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Board {
    pub rows: Vec<Row>,
    /// Whether you have joined. Only members who join are ranked.
    pub joined: bool,
}

pub fn board(period: Period) -> Result<Board, String> {
    let period = match period {
        Period::Week => "week",
        Period::Month => "month",
    };
    read(&["board", period]).map(|v| board_of(&v))
}

fn board_of(v: &Value) -> Board {
    let mut rows: Vec<Row> = list(&v["entries"])
        .iter()
        .map(|e| Row {
            rank: ms(&e["rank"]),
            name: text(&e["display_name"])
                .or_else(|| text(&e["handle"]))
                .unwrap_or_else(|| "Someone".to_owned()),
            counted: ms(&e["seconds"]) * 1000,
            me: false,
        })
        .collect();
    if let Some(rank) = v["me"]["rank"].as_i64() {
        let counted = ms(&v["me"]["seconds"]) * 1000;
        let mut like_me = rows
            .iter_mut()
            .filter(|r| r.rank == rank && r.counted == counted);
        match (like_me.next(), like_me.next()) {
            (Some(only), None) => only.me = true,
            // Further down than the board goes.
            (None, _) => rows.push(Row {
                rank,
                name: "You".to_owned(),
                counted,
                me: true,
            }),
            // People can share a rank, and the board doesn't say which of them is you.
            _ => {}
        }
    }
    Board {
        rows,
        joined: v["me"].is_object(),
    }
}

pub fn agent_name(source: &str) -> String {
    match source {
        "claude" => "Claude Code",
        "codex" => "Codex",
        "cursor" => "Cursor",
        "gemini" => "Gemini CLI",
        "acp-v1" => "ACP v1 turn",
        "acp-v2" => "ACP v2 foreground",
        "mcp" => "MCP tools and sampling",
        "amp-orb" => "Amp Orb",
        "claude-cloud" => "Claude Code Cloud",
        "codex-cloud" => "Codex Cloud (managed)",
        "cursor-cloud" => "Cursor Cloud",
        "copilot-cloud" => "GitHub Copilot Cloud",
        "opencode" => "OpenCode",
        "kiro-agent" => "Kiro CLI",
        "junie" => "JetBrains Junie",
        "trae-agent" => "Trae agent",
        "cascade" => "Windsurf Cascade",
        "crush" => "Crush",
        "vibe" => "Mistral Vibe",
        "commandcode" => "Command Code",
        "augment" => "Augment",
        "roo" => "Roo Code",
        "t3code" => "T3 Code",
        "freebuff" => "Freebuff / Codebuff",
        "freebuff-desktop" => "Freebuff Desktop",
        "warp" => "Warp",
        "zed-agent" => "Zed Agent",
        "capy" => "Capy",
        "pi-durable" => "Pi Durable",
        "capy-cloud" => "Capy Cloud",
        "aider" => "Aider",
        "cline" => "Cline CLI",
        "amp" => "Amp",
        "droid" => "Factory Droid",
        "qwen" => "Qwen Code",
        "kimi" => "Kimi Code",
        "kilo" => "Kilo CLI",
        "copilot" => "GitHub Copilot",
        "grok" => "Grok Build",
        "dsh" => "DeepSeek Harness",
        "coco" => "Snowflake Cortex Code",
        "qoder" => "Qoder",
        "devin" => "Devin",
        "antigravity" => "Antigravity",
        "omp" => "Oh My Pi",
        "pi" => "Pi",
        "hermes" => "Hermes",
        "vscode" => "VS Code",
        other => return other.to_owned(),
    }
    .to_owned()
}

/// The tool's logo among the bundled ones.
pub fn agent_logo(source: &str, name: &str) -> Option<&'static str> {
    Some(match (source, name) {
        (_, "cursor-editor") | ("cursor", _) => "agents/cursor.svg",
        (_, "antigravity") | ("antigravity", _) => "agents/antigravity.svg",
        ("claude", _) => "agents/claude-code.svg",
        ("codex", _) => "agents/codex.svg",
        ("gemini", _) => "agents/gemini.svg",
        ("opencode", _) => "agents/opencode.svg",
        ("amp", _) => "agents/amp.svg",
        ("copilot", _) => "agents/github-copilot.svg",
        ("grok", _) => "agents/grok.svg",
        ("kimi", _) => "agents/kimi.svg",
        ("qoder", _) => "agents/qoder.svg",
        ("devin", _) => "agents/devin.svg",
        ("dsh", _) => "agents/deepseek.svg",
        ("coco", _) => "agents/snowflake.svg",
        ("omp", _) => "agents/omp.svg",
        ("pi", _) => "agents/pi.svg",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_day_and_its_sessions_are_read() {
        let h = history_of(&json!({
            "days": [{"start_ms": 0, "end_ms": 10, "counted_ms": 7, "with_agent_ms": 3, "agent_alone_ms": 2}],
            "sessions": [{"start_ms": 1, "end_ms": 9, "project": null, "counted_ms": 0, "with_agent_ms": 0,
                "agent_alone_ms": 8, "agents": [{"source": "codex", "with_you_ms": 0, "ran_ms": 8}],
                "pieces": [[1, 9, "agent_alone"], [1, 9, "something new"]]}],
            "settings": {"repo_links": true}
        }));
        let clock = Clock {
            you: 4,
            tandem: 3,
            alone: 2,
        };
        assert_eq!((h.days[0].clock, h.days[0].clock.counted()), (clock, 7));
        let s = &h.sessions[0];
        assert_eq!((s.kind(), s.pieces.len()), (Kind::Alone, 1));
        assert_eq!(s.agent_names(), "Codex");
        assert!(h.settings.repo_links && !h.settings.auto_update);
    }

    #[test]
    fn a_pause_with_and_without_an_end_differ_from_none() {
        let of = |paused: Value| now_of(&json!({ "paused": paused })).paused;
        assert_eq!(of(Value::Null), None);
        assert_eq!(of(json!({"since_ms": 1, "until_ms": null})), Some(None));
        assert_eq!(of(json!({"since_ms": 1, "until_ms": 5})), Some(Some(5)));
    }

    #[test]
    fn your_row_is_marked_or_added_but_never_guessed() {
        let entry = |rank: i64, name: &str| json!({"rank": rank, "handle": name, "seconds": 60});
        let of = |entries: Value| {
            board_of(&json!({"me": {"rank": 2, "seconds": 60}, "entries": entries})).rows
        };
        let rows = of(json!([entry(1, "mira"), entry(2, "sam")]));
        assert_eq!((rows.len(), rows[1].me), (2, true));
        let rows = of(json!([entry(1, "mira")]));
        assert_eq!((rows.len(), rows[1].name.as_str()), (2, "You"));
        let rows = of(json!([entry(2, "mira"), entry(2, "sam")]));
        assert!(rows.iter().all(|r| !r.me));
        assert!(!board_of(&json!({"me": null, "entries": []})).joined);
    }

    #[test]
    fn only_tools_on_this_computer_are_listed() {
        let t = tools_of(&json!({"running": false, "integrations": [
            {"name": "codex", "label": "Codex", "source": "codex", "detected": true, "configured": true, "state": "configured"},
            {"name": "amp", "label": "Amp", "source": "amp", "detected": false, "configured": null, "state": "not_detected"},
        ], "project_activity": [{"source": "codex", "last_ms": 9}]}));
        assert_eq!(
            (t.running, t.found.len(), t.found[0].last),
            (false, 1, Some(9))
        );
    }
}
