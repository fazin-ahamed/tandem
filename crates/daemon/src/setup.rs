// SPDX-License-Identifier: AGPL-3.0-only
//! `tandem setup`: put the recorder somewhere stable, start it, and connect every supported tool found here.
//!
//! It only adds entries it can later recognise and remove, backs up a file before the first change, never
//! rewrites a file it cannot parse, and scopes Codex approval to confirmed setup.

use crate::autostart;
use crate::browser;
use crate::feeds;
use crate::json::Json;
use crate::local::{DEFAULT_PORT, Keys};
use crate::login;
use crate::report;
use crate::store::Store;
use crate::upload::{self, lock};
use crate::{now_ms, write_private};
use anyhow::{Context as _, Result, bail};
use std::collections::BTreeSet;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

/// Marks a file as Tandem's from first byte to last. The Python recorder uses the same words.
pub const OURS: &str = "Managed by tandem setup";
pub(crate) const INSTALLED: &str = ".installed-by-tandem-setup";
const BEGIN: &str = "# tandem setup (begin)";
const END: &str = "# tandem setup (end)";
const EXTENSION_ID: &str = "tandem.tandem-recorder";
const EXTENSION: &[u8] = include_bytes!("../../../apps/vscode-extension/tandem-recorder.vsix");
const PI_PLUGIN: &str = include_str!("../../../apps/adapters/tandem.ts");
const OPENCODE_PLUGIN: &str = include_str!("../../../apps/adapters/opencode.js");
const OPENCODE_V2: &str = include_str!("../../../apps/adapters/opencode-v2.js");
const CLINE_PLUGIN: &str = include_str!("../../../apps/adapters/cline.js");
const AMP_PLUGIN: &str = include_str!("../../../apps/adapters/amp.ts");
const DSH_PATCH: &str = "# tandem setup (begin)\n- insert:\n    - id: tandem-recorder\n      name: ./tandem.mjs\n# tandem setup (end)\n";
const DSH_EMPTY: &str = "# tandem setup (replaces [])\n";
const CLAUDE_TURNS: [&str; 3] = ["UserPromptSubmit", "Stop", "SessionEnd"];
/// Reported in the background, so the agent never waits for Tandem.
const CLAUDE_TOOLS: [&str; 4] = [
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "PermissionRequest",
];

#[derive(Clone)]
pub struct Context {
    pub home: PathBuf,
    /// Where setup keeps the program, your journal and backups.
    pub data: PathBuf,
    pub state: PathBuf,
    pub port: u16,
    pub wakatime_key: String,
    pub also_wakatime: bool,
    pub remote: bool,
    backed_up: BTreeSet<PathBuf>,
}

/// Setup leaves the file alone and tells the person what to do instead.
#[derive(Debug)]
struct Manual(String);

impl std::fmt::Display for Manual {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Manual {}

fn manual<T>(message: String) -> Result<T> {
    Err(Manual(message).into())
}

fn variable(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

impl Context {
    pub fn new(home: PathBuf, data: PathBuf, state: PathBuf) -> Self {
        Context {
            home,
            data,
            state,
            port: DEFAULT_PORT,
            wakatime_key: String::new(),
            also_wakatime: false,
            remote: false,
            backed_up: BTreeSet::new(),
        }
    }

    fn folder(&self, name: Option<&str>, default: &str) -> PathBuf {
        name.and_then(variable)
            .unwrap_or_else(|| self.home.join(default))
    }

    fn config_home(&self) -> PathBuf {
        variable("XDG_CONFIG_HOME")
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| self.home.join(".config"))
    }

    /// Snowflake Cortex Code keeps its settings and global hooks under `~/.snowflake/cortex`, or where
    /// `SNOWFLAKE_HOME` puts the `.snowflake` folder.
    fn coco_folder(&self) -> PathBuf {
        self.folder(Some("SNOWFLAKE_HOME"), ".snowflake")
            .join("cortex")
    }

    fn augment_folder(&self) -> PathBuf {
        variable("AUGGIE_CODING_AGENT_DIR")
            .unwrap_or_else(|| self.folder(Some("AUGMENT_CACHE_DIR"), ".augment"))
    }

    fn augment_script(&self) -> PathBuf {
        self.data.join("bin").join(if cfg!(windows) {
            "tandem-augment.cmd"
        } else {
            "tandem-augment.sh"
        })
    }

    fn augment_code(&self) -> String {
        let command = self.hook_command("augment");
        if cfg!(windows) {
            format!("@echo off\r\nrem {OURS}\r\n{command}\r\n")
        } else {
            format!("#!/bin/sh\n# {OURS}\n{command}\n")
        }
    }

    fn crush_folder(&self) -> PathBuf {
        if cfg!(windows) {
            self.folder(Some("LOCALAPPDATA"), "AppData/Local")
        } else {
            self.config_home()
        }
        .join("crush")
    }

    fn devin_folder(&self) -> PathBuf {
        if cfg!(windows) {
            self.folder(Some("APPDATA"), "AppData/Roaming")
                .join("devin")
        } else {
            self.config_home().join("devin")
        }
    }

    pub fn program(&self) -> PathBuf {
        self.data.join("bin").join(if cfg!(windows) {
            "tandem.exe"
        } else {
            "tandem"
        })
    }

    /// The tray widget, kept beside the program so it finds `tandem` there.
    pub fn tray(&self) -> PathBuf {
        self.data.join("bin").join(TRAY_NAME)
    }

    fn hook_argv(&self, source: &str) -> Vec<String> {
        [
            &self.program().to_string_lossy(),
            "--state",
            &self.state.to_string_lossy(),
            "hook",
            source,
            "--managed",
        ]
        .map(str::to_owned)
        .into()
    }

    /// The command line a harness runs. It always succeeds: if the program is ever removed, a failing hook must
    /// not block a prompt.
    fn hook_command(&self, source: &str) -> String {
        format!("{} || exit 0", command_line(&self.hook_argv(source)))
    }

    fn short(&self, path: &Path) -> String {
        match path.strip_prefix(&self.home) {
            Ok(inside) => format!("~/{}", inside.display()),
            Err(_) => path.display().to_string(),
        }
    }
}

pub fn command_line(argv: &[String]) -> String {
    let plain = |a: &str| {
        !a.is_empty()
            && a.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_./:\\=".contains(c))
    };
    argv.iter()
        .map(|a| {
            if cfg!(windows) {
                if plain(a) {
                    a.clone()
                } else {
                    format!("\"{}\"", a.replace('"', "\\\""))
                }
            } else if plain(a) && !a.contains('\\') {
                a.clone()
            } else {
                format!("'{}'", a.replace('\'', "'\"'\"'"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn marker(source: &str) -> String {
    format!("hook {source} --managed")
}

pub(super) fn read(path: &Path) -> Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("could not read {}", path.display())),
    }
}

/// Backs up once, then replaces the file atomically. A linked dotfile stays a link and keeps its permissions.
pub(super) fn write(ctx: &mut Context, path: &Path, text: &str) -> Result<()> {
    let target = if path.is_symlink() {
        path.canonicalize()?
    } else {
        path.to_owned()
    };
    let previous = read(&target)?;
    if previous.as_deref() == Some(text) {
        return Ok(());
    }
    let permissions = previous
        .is_some()
        .then(|| target.metadata().map(|m| m.permissions()))
        .transpose()?;
    if let Some(previous) = &previous {
        if !ctx.backed_up.contains(&target) {
            let folder = ctx.data.join("backups");
            std::fs::create_dir_all(&folder)?;
            let parent = target
                .parent()
                .and_then(Path::file_name)
                .map(|n| n.to_string_lossy().trim_start_matches('.').to_owned())
                .unwrap_or_default();
            let name = target.file_name().unwrap_or_default().to_string_lossy();
            write_private(
                &folder.join(format!("{}-{parent}-{name}", now_ms())),
                previous,
            )?;
            ctx.backed_up.insert(target.clone());
        }
    }
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    write_private(&target, text)?;
    if let Some(permissions) = permissions {
        std::fs::set_permissions(&target, permissions)?;
    }
    Ok(())
}

/// Removes the marked block a YAML or INI file got.
fn remove_blocks(text: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    let mut lines = text.split_inclusive('\n');
    for line in lines.by_ref() {
        match line.trim_end() {
            l if l == BEGIN => inside = true,
            l if l == END && inside => inside = false,
            _ if inside => {}
            _ => out.push_str(line),
        }
    }
    // An unfinished block is left as it was.
    if inside { text.to_owned() } else { out }
}

#[derive(Clone, Copy, PartialEq)]
enum Style {
    /// `{type, command, timeout}` inside a `{hooks: [..]}` group, as Claude Code does it.
    Claude,
    Codex,
    Cursor,
    Gemini,
    Cascade,
    Crush,
    Augment,
}

#[derive(Clone, Copy)]
enum Kind {
    /// Command hooks merged into a harness's JSON settings.
    Hooks(Style),
    Feed,
    /// A plugin or hook file that is Tandem's alone.
    Plugin,
    Hermes,
    Dsh,
    /// `[[hooks]]` tables appended to Kimi Code's TOML.
    Kimi,
    /// A named set of hooks in Antigravity's `hooks.json`.
    Antigravity,
    VsCode,
    WakaTime,
    /// A native messaging host manifest for each installed browser.
    Browser,
}

pub struct Tool {
    pub name: &'static str,
    pub label: &'static str,
    /// The source its events carry.
    pub source: &'static str,
    kind: Kind,
}

const fn tool(name: &'static str, label: &'static str, kind: Kind) -> Tool {
    Tool {
        name,
        label,
        source: name,
        kind,
    }
}

const fn editor(command: &'static str, label: &'static str) -> Tool {
    Tool {
        name: command,
        label,
        source: "vscode",
        kind: Kind::VsCode,
    }
}

pub static TOOLS: [Tool; 48] = [
    tool(
        "claude",
        "Claude Code (also in T3 Code)",
        Kind::Hooks(Style::Claude),
    ),
    tool(
        "codex",
        "Codex (also in T3 Code)",
        Kind::Hooks(Style::Codex),
    ),
    tool("freebuff", "Freebuff / Codebuff", Kind::Feed),
    tool("freebuff-desktop", "Freebuff Desktop", Kind::Feed),
    tool("t3code", "T3 Code", Kind::Feed),
    tool("warp", "Warp (query timestamps only)", Kind::Feed),
    tool(
        "zed-agent",
        "Zed Agent (enables local client trace logging)",
        Kind::Feed,
    ),
    tool("omp", "oh-my-pi (omp)", Kind::Plugin),
    tool("pi", "pi", Kind::Plugin),
    tool("opencode", "OpenCode (including OpenChamber)", Kind::Plugin),
    tool("kiro-agent", "Kiro CLI v3", Kind::Plugin),
    tool("junie", "JetBrains Junie", Kind::Hooks(Style::Claude)),
    tool("trae-agent", "Trae agent", Kind::Hooks(Style::Claude)),
    Tool {
        name: "trae-cn",
        source: "trae-agent",
        label: "Trae CN agent",
        kind: Kind::Hooks(Style::Claude),
    },
    tool("cascade", "Windsurf Cascade", Kind::Hooks(Style::Cascade)),
    tool("augment", "Augment / Auggie", Kind::Hooks(Style::Augment)),
    tool("commandcode", "Command Code", Kind::Hooks(Style::Claude)),
    tool("crush", "Crush", Kind::Hooks(Style::Crush)),
    tool("vibe", "Mistral Vibe", Kind::Kimi),
    Tool {
        name: "opencode2",
        label: "OpenCode v2",
        source: "opencode",
        kind: Kind::Plugin,
    },
    tool(
        "copilot",
        "GitHub Copilot (CLI and VS Code agent)",
        Kind::Plugin,
    ),
    tool("qoder", "Qoder", Kind::Hooks(Style::Claude)),
    tool("kimi", "Kimi Code", Kind::Kimi),
    Tool {
        name: "antigravity-agent",
        label: "Antigravity agent",
        source: "antigravity",
        kind: Kind::Antigravity,
    },
    tool(
        "devin",
        "Devin (CLI and Desktop, formerly Windsurf)",
        Kind::Hooks(Style::Claude),
    ),
    tool("grok", "Grok Build", Kind::Hooks(Style::Claude)),
    tool("fx", "fx", Kind::Hooks(Style::Claude)),
    tool("dsh", "DeepSeek Harness", Kind::Dsh),
    tool(
        "coco",
        "Snowflake Cortex Code (CoCo)",
        Kind::Hooks(Style::Claude),
    ),
    tool("cursor", "Cursor agent", Kind::Hooks(Style::Cursor)),
    tool("gemini", "Gemini CLI", Kind::Hooks(Style::Gemini)),
    tool("droid", "Factory Droid", Kind::Hooks(Style::Claude)),
    tool("qwen", "Qwen Code", Kind::Hooks(Style::Claude)),
    tool("kilo", "Kilo CLI", Kind::Plugin),
    tool("cline", "Cline 3 CLI (JS plugins)", Kind::Plugin),
    tool("amp", "Amp (untested)", Kind::Plugin),
    tool("hermes", "Hermes Agent", Kind::Hermes),
    editor("code", "VS Code (including Roo Code)"),
    editor("code-insiders", "VS Code Insiders"),
    editor("codium", "VSCodium"),
    Tool {
        name: "cursor-editor",
        label: "Cursor editor",
        source: "vscode",
        kind: Kind::VsCode,
    },
    editor("windsurf", "Windsurf"),
    editor("antigravity", "Antigravity"),
    editor("trae", "Trae"),
    editor("kiro", "Kiro"),
    editor("positron", "Positron"),
    tool(
        "browser",
        "Chrome, Chromium, Edge, Brave and Firefox (activity in previews and research)",
        Kind::Browser,
    ),
    tool(
        "wakatime",
        "Other editors, through WakaTime plugins",
        Kind::WakaTime,
    ),
];

fn on_path(command: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    let extensions: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd", ".bat"]
    } else {
        &[""]
    };
    // The recorder started at sign-in gets the system's PATH, not the shell's, so the usual places a person's own
    // tools land are looked in too.
    let own = variable("HOME").into_iter().flat_map(|home| {
        [".local/bin", ".bun/bin", ".cargo/bin", ".npm-global/bin"].map(|f| home.join(f))
    });
    std::env::split_paths(&paths).chain(own).find_map(|folder| {
        extensions
            .iter()
            .map(|e| folder.join(format!("{command}{e}")))
            .find(|p| p.is_file())
    })
}

// Read the npm launcher manifest when present. Discovery never executes a
// candidate CLI, downloads an update or asks for a provider login.
fn package_major(binary: &str, package: &str) -> Option<u64> {
    let bin = on_path(binary)?.canonicalize().ok()?;
    for dir in bin.ancestors().skip(1).take(2) {
        let path = dir.join("package.json");
        if !path.is_file() || path.metadata().ok()?.len() > 256 * 1024 {
            continue;
        }
        let value: serde_json::Value = serde_json::from_str(&read(&path).ok()??).ok()?;
        if value["name"] == package {
            return Some(
                semver::Version::parse(value["version"].as_str()?)
                    .ok()?
                    .major,
            );
        }
    }
    None
}

/// Only an explicit Zed connection enables its local log. Preserve comments,
/// trailing commas and other log filters. Don't remove somebody else's trace.
fn zed_logging(ctx: &mut Context, enable: bool) -> Result<()> {
    use jsonc_parser::cst::CstRootNode;
    let path = if cfg!(windows) {
        ctx.folder(Some("APPDATA"), "AppData/Roaming").join("Zed")
    } else {
        ctx.config_home().join("zed")
    }
    .join("settings.json");
    let owner = feeds::marker(ctx, "zed-log");
    if !enable && !owner.exists() {
        return Ok(());
    }
    let text = read(&path)?.unwrap_or_default();
    let tree = CstRootNode::parse(&text, &Default::default())
        .context("Zed settings are invalid and were left alone")?;
    let root = tree
        .object_value_or_create()
        .context("Zed settings must be an object")?;
    let log = root
        .object_value_or_create("log")
        .context("Zed log settings must be an object")?;
    let existing = log.get("client");
    let trace = existing
        .as_ref()
        .and_then(|v| v.value())
        .is_some_and(|v| v.to_string() == r#""trace""#);
    if enable {
        if trace {
            return Ok(());
        }
        if existing.is_some() {
            return manual(
                "Zed already has a custom client log level. Set it to trace first.".into(),
            );
        }
        log.append("client", "trace".into());
        if owner.exists() || owner.is_symlink() {
            return manual("Zed has a previous logging marker. Disconnect it first.".into());
        }
        write(ctx, &owner, &path.to_string_lossy())?;
        if let Err(error) = write(ctx, &path, &tree.to_string()) {
            std::fs::remove_file(owner)?;
            return Err(error);
        }
    } else {
        anyhow::ensure!(
            !owner.is_symlink() && read(&owner)?.as_deref() == path.to_str(),
            "Zed settings location changed. The client log level was left alone."
        );
        if trace && let Some(entry) = existing {
            entry.remove();
            write(ctx, &path, &tree.to_string())?;
        }
        std::fs::remove_file(owner)?;
    }
    Ok(())
}

impl Tool {
    /// The editor's command-line name.
    fn editor_command(&self) -> &str {
        if self.name == "cursor-editor" {
            "cursor"
        } else {
            self.name
        }
    }

    // Sharing a host is not evidence that two different versions of its
    // plugin API should be installed. Respect existing explicit v2 installs.
    fn automatic(&self, ctx: &Context) -> bool {
        match self.name {
            // Verbose logging requires its own Connect action, even during setup.
            "zed-agent" => false,
            "opencode2" | "opencode" => {
                let plugins = Self::opencode_folder(ctx).join("plugins");
                let v2 = plugins.join("tandem-recorder/server.js").is_file()
                    || (!plugins.join("tandem.js").is_file()
                        && (package_major("opencode", "opencode-ai") == Some(2)
                            || (on_path("opencode2").is_some() && on_path("opencode").is_none())));
                (self.name == "opencode2") == v2
            }
            "cline" => package_major("cline", "cline").is_none_or(|major| major == 3),
            _ => true,
        }
    }

    fn opencode_folder(ctx: &Context) -> PathBuf {
        variable("OPENCODE_CONFIG_DIR").unwrap_or_else(|| ctx.config_home().join("opencode"))
    }

    // The desktop Connect button and doctor should offer the same API as
    // setup. Keep an existing installation visible so it can be removed.
    fn listed(&self, ctx: &Context) -> bool {
        if matches!(self.kind, Kind::Feed) && self.installed(ctx) {
            return true;
        }
        self.detect(ctx)
            && (!matches!(self.name, "opencode" | "opencode2" | "cline")
                || self.automatic(ctx)
                || self.installed(ctx))
    }

    pub fn detect(&self, ctx: &Context) -> bool {
        let (commands, folders): (&[&str], Vec<PathBuf>) = match self.name {
            "freebuff" => (&["freebuff", "codebuff"], vec![feeds::path(ctx, self.name)]),
            name if feeds::NAMES.contains(&name) => return feeds::path(ctx, name).exists(),
            "claude" => (&["claude"], vec![ctx.home.join(".claude")]),
            "codex" => (&["codex"], vec![ctx.home.join(".codex")]),
            "omp" => (&["omp"], vec![ctx.home.join(".omp")]),
            "pi" => (&["pi"], vec![ctx.home.join(".pi/agent")]),
            "kiro-agent" => (&["kiro-cli"], vec![ctx.home.join(".kiro")]),
            "junie" => (&["junie"], vec![ctx.home.join(".junie")]),
            "trae-agent" => (&["trae"], vec![ctx.home.join(".trae")]),
            "trae-cn" => (&["trae-cn"], vec![ctx.home.join(".trae-cn")]),
            "cascade" => (&["windsurf"], vec![ctx.home.join(".codeium/windsurf")]),
            "augment" => (&["auggie"], vec![ctx.augment_folder()]),
            "commandcode" => (
                if cfg!(windows) {
                    &["commandcode", "cmdc"]
                } else {
                    &["commandcode", "cmd"]
                },
                vec![ctx.home.join(".commandcode")],
            ),
            "crush" => (&["crush"], vec![ctx.crush_folder()]),
            "vibe" => (&["vibe"], vec![ctx.folder(Some("VIBE_HOME"), ".vibe")]),
            "opencode" => (
                &["opencode", "openchamber"],
                vec![
                    Self::opencode_folder(ctx),
                    ctx.home.join(".opencode"),
                    ctx.config_home().join("openchamber"),
                ],
            ),
            // Both generations can ship the same executable. automatic() chooses one API.
            "opencode2" => (
                &["opencode", "opencode2"],
                vec![Self::opencode_folder(ctx), ctx.home.join(".opencode")],
            ),
            // VS Code's agent reads the same hook folder, so VS Code alone is reason enough.
            "copilot" => (
                &["copilot", "code", "code-insiders"],
                vec![ctx.home.join(".copilot")],
            ),
            "qoder" => (&["qodercli", "qoder"], vec![ctx.home.join(".qoder")]),
            "kimi" => (&["kimi"], vec![ctx.home.join(".kimi-code")]),
            "antigravity-agent" => (
                &["agy", "antigravity"],
                ["antigravity", "antigravity-cli", "antigravity-ide"]
                    .map(|f| ctx.home.join(".gemini").join(f))
                    .to_vec(),
            ),
            "devin" => (&["devin"], vec![ctx.devin_folder()]),
            "grok" => (&["grok"], vec![ctx.home.join(".grok")]),
            // Other programs are also called fx and dsh, so only their folders count.
            "fx" => (&[], vec![ctx.home.join(".fx")]),
            "dsh" => (&[], vec![ctx.folder(Some("DSH_HOME"), ".dsh")]),
            "coco" => (&["cortex", "coco"], vec![ctx.coco_folder()]),
            "cursor" => (&["cursor-agent", "cursor"], vec![ctx.home.join(".cursor")]),
            "gemini" => (&["gemini"], vec![]),
            "droid" => (&["droid"], vec![ctx.home.join(".factory")]),
            "qwen" => (&["qwen"], vec![ctx.home.join(".qwen")]),
            "kilo" => (&["kilo", "kilocode"], vec![ctx.config_home().join("kilo")]),
            "cline" => (&["cline"], vec![]),
            "amp" => (&["amp"], vec![ctx.config_home().join("amp")]),
            "hermes" => (&["hermes"], vec![]),
            "wakatime" => return true,
            "browser" => {
                return browser::BROWSERS
                    .iter()
                    .any(|b| browser::present(&ctx.home, b));
            }
            _ => return on_path(self.editor_command()).is_some(),
        };
        commands.iter().any(|c| on_path(c).is_some()) || folders.iter().any(|f| f.is_dir())
    }

    /// The settings file or plugin files this tool's connection lives in.
    fn files(&self, ctx: &Context) -> Vec<PathBuf> {
        match self.name {
            "kiro-agent" => vec![ctx.home.join(".kiro/hooks/tandem.json")],
            "junie" => vec![ctx.home.join(".junie/config.json")],
            "trae-agent" => vec![ctx.home.join(".trae/hooks.json")],
            "trae-cn" => vec![ctx.home.join(".trae-cn/hooks.json")],
            "cascade" => vec![ctx.home.join(".codeium/windsurf/hooks.json")],
            "augment" => vec![ctx.augment_folder().join("settings.json")],
            "commandcode" => vec![ctx.home.join(".commandcode/settings.json")],
            "crush" => vec![ctx.crush_folder().join("crush.json")],
            "vibe" => vec![ctx.folder(Some("VIBE_HOME"), ".vibe").join("hooks.toml")],
            "claude" => vec![
                ctx.folder(Some("CLAUDE_CONFIG_DIR"), ".claude")
                    .join("settings.json"),
            ],
            "codex" => vec![ctx.folder(Some("CODEX_HOME"), ".codex").join("hooks.json")],
            "cursor" => vec![ctx.home.join(".cursor/hooks.json")],
            "qoder" => vec![ctx.home.join(".qoder/settings.json")],
            "kimi" => vec![
                ctx.folder(Some("KIMI_CODE_HOME"), ".kimi-code")
                    .join("config.toml"),
            ],
            "antigravity-agent" => vec![ctx.home.join(".gemini/config/hooks.json")],
            "devin" => vec![ctx.devin_folder().join("config.json")],
            "grok" => vec![
                ctx.folder(Some("GROK_HOME"), ".grok")
                    .join("hooks/tandem.json"),
            ],
            "fx" => vec![ctx.home.join(".fx/hooks.json")],
            // The global file CoCo loads at start-up, apart from the settings it shares with Claude Code.
            "coco" => vec![ctx.coco_folder().join("hooks.json")],
            "dsh" => {
                let home = ctx.folder(Some("DSH_HOME"), ".dsh");
                vec![home.join("tandem.mjs"), home.join("cordis.patch.yml")]
            }
            "gemini" => vec![ctx.home.join(".gemini/settings.json")],
            "droid" => vec![ctx.home.join(".factory/settings.json")],
            "qwen" => vec![ctx.home.join(".qwen/settings.json")],
            "omp" => {
                let root = ctx
                    .home
                    .join(variable("PI_CONFIG_DIR").unwrap_or_else(|| PathBuf::from(".omp")));
                let mut agents = vec![root.join("agent")];
                let mut profiles: Vec<PathBuf> = std::fs::read_dir(root.join("profiles"))
                    .map(|entries| entries.flatten().map(|e| e.path()).collect())
                    .unwrap_or_default();
                profiles.sort();
                agents.extend(
                    profiles
                        .iter()
                        .filter(|p| p.is_dir())
                        .map(|p| p.join("agent")),
                );
                agents
                    .into_iter()
                    .map(|a| a.join("extensions/tandem.ts"))
                    .collect()
            }
            "pi" => vec![
                variable("PI_CODING_AGENT_DIR")
                    .unwrap_or_else(|| ctx.home.join(".pi/agent"))
                    .join("extensions/tandem.ts"),
            ],
            "opencode" => vec![Self::opencode_folder(ctx).join("plugins/tandem.js")],
            "opencode2" => {
                vec![Self::opencode_folder(ctx).join("plugins/tandem-recorder/server.js")]
            }
            "copilot" => vec![
                ctx.folder(Some("COPILOT_HOME"), ".copilot")
                    .join("hooks/tandem.json"),
            ],
            "kilo" => vec![ctx.config_home().join("kilo/plugin/tandem.js")],
            "cline" => vec![ctx.home.join(".cline/plugins/tandem.js")],
            "amp" => vec![ctx.config_home().join("amp/plugins/tandem.ts")],
            "hermes" => vec![
                ctx.folder(Some("HERMES_HOME"), ".hermes")
                    .join("config.yaml"),
            ],
            "wakatime" => vec![wakatime_file(ctx)],
            "browser" => browser::BROWSERS
                .iter()
                .filter(|b| browser::present(&ctx.home, b))
                .map(|b| browser::manifest_path(&ctx.home, b))
                .collect(),
            _ => Vec::new(),
        }
    }

    pub fn describe(&self, ctx: &Context) -> String {
        let names = || {
            self.files(ctx)
                .iter()
                .map(|p| ctx.short(p))
                .collect::<Vec<_>>()
                .join(", ")
        };
        match self.kind {
            Kind::Hooks(_) | Kind::Hermes | Kind::Kimi | Kind::Antigravity => {
                format!("add hooks to {}", names())
            }
            Kind::Feed => format!(
                "read new agent metadata under {} for tracked projects",
                ctx.short(&feeds::path(ctx, self.name))
            ),
            Kind::Plugin | Kind::Dsh => format!("add {}", names()),
            Kind::VsCode => "install the Tandem extension, which connects by itself".into(),
            Kind::Browser => {
                let found: Vec<&str> = browser::BROWSERS
                    .iter()
                    .filter(|b| browser::present(&ctx.home, b))
                    .map(|b| b.name)
                    .collect();
                if found.is_empty() {
                    "no supported browser found".into()
                } else {
                    format!(
                        "add a native messaging host for {} (the extension's native connection)",
                        found.join(", ")
                    )
                }
            }
            Kind::WakaTime => match read(&wakatime_file(ctx)).ok().flatten() {
                None => format!(
                    "create {} so any WakaTime plugin reports to Tandem",
                    names()
                ),
                Some(t) if t.starts_with(&format!("# {OURS}")) => format!("update {}", names()),
                Some(_) if ctx.also_wakatime => {
                    format!("add Tandem as a second destination in {}", names())
                }
                Some(_) => format!(
                    "leave your WakaTime or Hackatime settings in {} as they are",
                    names()
                ),
            },
        }
    }

    pub fn installed(&self, ctx: &Context) -> bool {
        let contains = |needle: &str| {
            self.files(ctx)
                .iter()
                .any(|p| read(p).ok().flatten().is_some_and(|t| t.contains(needle)))
        };
        match self.kind {
            Kind::Hooks(Style::Augment) => {
                contains(&ctx.augment_script().to_string_lossy().replace('\\', "\\\\"))
                    && read(&ctx.augment_script()).ok().flatten() == Some(ctx.augment_code())
            }
            Kind::Hooks(_) => contains(&marker(self.source)),
            Kind::Feed => feeds::enrolled(ctx, self.name).is_some(),
            Kind::Plugin => contains(OURS),
            Kind::Dsh => {
                let files = self.files(ctx);
                !files.iter().any(|p| p.is_symlink())
                    && read(&files[0]).ok().flatten() == Some(self.plugin(ctx))
                    && read(&files[1])
                        .ok()
                        .flatten()
                        .is_some_and(|s| s.contains(DSH_PATCH))
            }
            Kind::Browser => browser::BROWSERS.iter().any(|b| {
                read(&browser::manifest_path(&ctx.home, b))
                    .ok()
                    .flatten()
                    .is_some_and(|t| t.contains(OURS))
            }),
            Kind::Hermes | Kind::Kimi => contains(BEGIN),
            Kind::Antigravity => contains(&marker(self.source)),
            Kind::WakaTime => contains(BEGIN) || contains(&format!("# {OURS}")),
            Kind::VsCode => self.run_editor(&["--list-extensions"]).is_ok_and(|out| {
                out.to_lowercase()
                    .split_whitespace()
                    .any(|l| l == EXTENSION_ID)
            }),
        }
    }

    fn run_editor(&self, arguments: &[&str]) -> Result<String> {
        let Some(program) = on_path(self.editor_command()) else {
            return manual(format!(
                "the {} command is not on your PATH",
                self.editor_command()
            ));
        };
        let done = Command::new(program)
            .args(arguments)
            .stdin(Stdio::null())
            .output()?;
        if !done.status.success() {
            let text = String::from_utf8_lossy(if done.stderr.is_empty() {
                &done.stdout
            } else {
                &done.stderr
            });
            bail!(
                "{}",
                text.trim()
                    .lines()
                    .last()
                    .unwrap_or("the editor command failed")
            );
        }
        Ok(String::from_utf8_lossy(&done.stdout).into_owned())
    }

    /// Connects the tool and returns anything the person still has to do.
    fn install(&self, ctx: &mut Context) -> Result<String> {
        match self.kind {
            Kind::Feed => {
                let path = feeds::marker(ctx, self.name);
                if path.is_symlink() || (path.exists() && !self.installed(ctx)) {
                    return manual(format!(
                        "{} was edited and was left alone",
                        ctx.short(&path)
                    ));
                }
                if self.name == "zed-agent" {
                    zed_logging(ctx, true)?;
                }
                if !self.installed(ctx)
                    && let Err(error) = write(ctx, &path, &format!("tandem-v1 {}", now_ms()))
                {
                    if self.name == "zed-agent" {
                        zed_logging(ctx, false)?;
                    }
                    return Err(error);
                }
                Ok("Only new activity in tracked projects can report.".into())
            }
            Kind::Hooks(style) => self.install_hooks(ctx, style),
            Kind::Plugin => {
                if self.source == "opencode" {
                    let other = if self.name == "opencode" {
                        "opencode2"
                    } else {
                        "opencode"
                    };
                    if named(other)?
                        .files(ctx)
                        .iter()
                        .any(|p| p.exists() || p.is_symlink())
                    {
                        return manual(format!(
                            "Only one OpenCode plugin can run. Use `tandem disconnect {other}` before switching."
                        ));
                    }
                }
                let content = self.plugin(ctx);
                for path in self.files(ctx) {
                    if path.is_symlink()
                        || (if let Some(t) = read(&path)? {
                            t != content && !known_old_plugin(self, ctx, &t)?
                        } else {
                            false
                        })
                    {
                        return manual(format!(
                            "{} already exists and is not Tandem's exact managed template, so it was left alone",
                            ctx.short(&path)
                        ));
                    }
                    write(ctx, &path, &content)?;
                }
                Ok(if self.name == "opencode" {
                    "Before loading any plugin, opencode downloads its plugin library from npm. Offline, each \
                     start can wait about a minute for that."
                        .into()
                } else {
                    String::new()
                })
            }
            Kind::Dsh => {
                self.configure_dsh(ctx, false)?;
                Ok("Restart DeepSeek Harness to load the Tandem plugin.".into())
            }
            Kind::Hermes => self.install_hermes(ctx),
            Kind::Kimi => self.install_kimi(ctx),
            Kind::Antigravity => self.install_antigravity(ctx),
            Kind::VsCode => {
                let package = ctx.data.join("tandem-recorder.vsix");
                std::fs::create_dir_all(&ctx.data)?;
                std::fs::write(&package, EXTENSION)?;
                self.run_editor(&["--install-extension", &package.to_string_lossy(), "--force"])?;
                Ok(String::new())
            }
            Kind::WakaTime => install_wakatime(ctx),
            Kind::Browser => self.install_browsers(ctx),
        }
    }

    /// One manifest per installed browser. A manifest someone else wrote is left alone and named in the note.
    fn install_browsers(&self, ctx: &mut Context) -> Result<String> {
        if browser::BROWSERS.is_empty() {
            return manual(
                "Windows finds browser hosts through registry keys, which Tandem doesn't write yet"
                    .into(),
            );
        }
        let program = ctx.program();
        let mut left = Vec::new();
        let targets: Vec<&browser::Browser> = browser::BROWSERS
            .iter()
            .filter(|b| browser::present(&ctx.home, b))
            .collect();
        for found in targets {
            let path = browser::manifest_path(&ctx.home, found);
            if read(&path)?.is_some_and(|t| !t.contains(OURS)) {
                left.push(format!(
                    "{} already has a host named {}",
                    ctx.short(&path),
                    browser::HOST
                ));
                continue;
            }
            write(ctx, &path, &browser::manifest(&program, found.family))?;
        }
        Ok(left.join("; "))
    }

    fn copilot_manifest(&self, ctx: &Context, events: &[&str]) -> String {
        let handler = Json::object([
            ("type", Json::text("command")),
            ("command", Json::text(ctx.hook_command(self.source))),
            ("timeoutSec", Json::Number(10.into())),
        ]);
        let hooks = events
            .iter()
            .map(|&e| (e.to_owned(), Json::Array(vec![handler.clone()])))
            .collect();
        Json::object([
            ("description", Json::text(OURS)),
            ("version", Json::Number(1.into())),
            ("hooks", Json::Object(hooks)),
        ])
        .pretty("  ")
    }

    fn plugin(&self, ctx: &Context) -> String {
        if self.name == "kiro-agent" {
            let hooks: Vec<_> = ["UserPromptSubmit", "Stop"]
                .into_iter()
                .map(|trigger| {
                    serde_json::json!({
                        "name":format!("{OURS} ({trigger})"),"trigger":trigger,"timeout":3,
                        "action":{"type":"command","command":ctx.hook_command(self.source)}
                    })
                })
                .collect();
            return serde_json::json!({"version":"v1","hooks":hooks}).to_string() + "\n";
        }
        if self.name == "copilot" {
            return self.copilot_manifest(
                ctx,
                &[
                    "UserPromptSubmit",
                    "Stop",
                    "SessionEnd",
                    "PostToolUse",
                    "PostToolUseFailure",
                ],
            );
        }
        let template = match self.name {
            "opencode" | "kilo" => OPENCODE_PLUGIN,
            "opencode2" => OPENCODE_V2,
            "cline" => CLINE_PLUGIN,
            "amp" => AMP_PLUGIN,
            "dsh" => include_str!("../../../apps/adapters/dsh.mjs"),
            _ => PI_PLUGIN,
        };
        let argv = serde_json::to_string(&ctx.hook_argv(self.source)).expect("strings serialize");
        template.replace("__TANDEM_COMMAND__", &argv)
    }

    /// The settings file as JSON, with the text it came from.
    fn load(&self, ctx: &Context, path: &Path) -> Result<(Json, Option<String>)> {
        let text = read(path)?;
        let Some(content) = text.as_deref().filter(|t| !t.trim().is_empty()) else {
            return Ok((Json::Object(Vec::new()), text));
        };
        let Ok(data) = serde_json::from_str::<Json>(content) else {
            return manual(format!(
                "{} is not plain JSON, so it was left alone",
                ctx.short(path)
            ));
        };
        let shaped = matches!(data, Json::Object(_))
            && data.get("hooks").is_none_or(|h| match h {
                Json::Object(events) => events.iter().all(|e| matches!(e.1, Json::Array(_))),
                _ => false,
            });
        if !shaped {
            return manual(format!(
                "{} has an unexpected shape, so it was left alone",
                ctx.short(path)
            ));
        }
        Ok((data, text))
    }

    // Keep the user's status command and its options. Claude sends usage only to the status line.
    fn status_line(&self, data: &mut Json, ctx: Option<&Context>) -> bool {
        if self.name != "claude" {
            return false;
        }
        let Some(line) = data.get("statusLine") else {
            if let Some(ctx) = ctx {
                data.entry(
                    "statusLine",
                    Json::object([
                        ("type", Json::text("command")),
                        ("command", Json::text(ctx.hook_command("claude-status"))),
                    ]),
                );
            }
            return false;
        };
        if line.get("type").and_then(Json::as_str) != Some("command") {
            return false;
        }
        let Some(cmd) = line.get("command").and_then(Json::as_str) else {
            return false;
        };
        if cmd.ends_with("hook claude-status --managed || exit 0") {
            if ctx.is_none() {
                data.remove("statusLine");
            }
            return true;
        }
        // POSIX pipelines only. A missing recorder must still pass stdin to the original command.
        if cfg!(windows) {
            return false;
        }
        let replacement = if let Some(ctx) = ctx {
            let pipe = command_line(&ctx.hook_argv("claude-status-pipe"));
            let exe = command_line(&[ctx.program().to_string_lossy().into_owned()]);
            format!("if [ -x {exe} ]; then {pipe}; else cat; fi | (\n{cmd}\n)")
        } else {
            let Some((_, suffix)) =
                cmd.split_once("hook claude-status-pipe --managed; else cat; fi | (\n")
            else {
                return false;
            };
            let Some(original) = suffix.strip_suffix("\n)") else {
                return false;
            };
            original.to_owned()
        };
        if let Some(slot) = data
            .entry("statusLine", Json::Null)
            .and_then(|v| v.entry("command", Json::Null))
        {
            *slot = Json::text(replacement);
        }
        true
    }

    /// Removes only entries that carry our marker. Returns whether there were any.
    fn strip(&self, data: &mut Json, ctx: &Context) -> bool {
        let marker = marker(self.source);
        let ours = |handler: &Json| {
            handler
                .get("command")
                .and_then(Json::as_str)
                .is_some_and(|c| {
                    if self.name == "augment" {
                        Path::new(c) == ctx.augment_script()
                    } else {
                        c.contains(&marker)
                    }
                })
        };
        let mut removed = self.status_line(data, None);
        let Json::Object(fields) = data else {
            return removed;
        };
        let Some((_, Json::Object(events))) = fields.iter_mut().find(|f| f.0 == "hooks") else {
            return removed;
        };
        events.retain_mut(|(_, entries)| {
            let Json::Array(entries) = entries else {
                return true;
            };
            let before = entries.len();
            let mut touched = false;
            entries.retain_mut(|entry| {
                if let Some(Json::Array(handlers)) = entry.get("hooks") {
                    let kept: Vec<Json> = handlers.iter().filter(|h| !ours(h)).cloned().collect();
                    if kept.len() == handlers.len() {
                        return true;
                    }
                    touched = true;
                    if kept.is_empty() {
                        return false;
                    }
                    if let Some(slot) = entry.entry("hooks", Json::Null) {
                        *slot = Json::Array(kept);
                    }
                    true
                } else if ours(entry) {
                    touched = true;
                    false
                } else {
                    true
                }
            });
            removed |= touched;
            // An event is dropped only when removing our entries emptied it.
            !(touched && entries.is_empty() && before > 0)
        });
        let empty = events.is_empty();
        if removed && empty {
            data.remove("hooks");
        }
        removed
    }

    fn save(
        &self,
        ctx: &mut Context,
        path: &Path,
        data: &Json,
        previous: Option<&str>,
    ) -> Result<()> {
        // Keep the file's own indentation.
        let indent = previous
            .and_then(|t| {
                t.lines().find_map(|l| {
                    let spaces = l.len() - l.trim_start_matches([' ', '\t']).len();
                    (spaces > 0 && !l.trim().is_empty()).then(|| &l[..spaces])
                })
            })
            .unwrap_or("  ");
        write(ctx, path, &data.pretty(indent))
    }

    fn install_hooks(&self, ctx: &mut Context, style: Style) -> Result<String> {
        let path = self.files(ctx).remove(0);
        let (mut data, previous) = self.load(ctx, &path)?;
        if style == Style::Codex
            && let Json::Object(fields) = &data
            && fields
                .iter()
                .any(|(name, _)| !matches!(name.as_str(), "description" | "hooks"))
        {
            return manual(format!(
                "{} has unsupported top-level fields. Codex expects events inside `hooks`, so the file was left alone",
                ctx.short(&path)
            ));
        }
        let before = data.clone();
        self.strip(&mut data, ctx);
        if std::env::var_os("TANDEM_NO_LIMITS").is_none() {
            self.status_line(&mut data, Some(ctx));
        }
        let command = Json::text(ctx.hook_command(self.source));
        let number = |n: u32| Json::Number(n.into());
        let handler = match style {
            Style::Cascade => {
                Json::object([("command", command), ("show_output", Json::Bool(false))])
            }
            Style::Crush => Json::object([("command", command), ("timeout", number(3))]),
            Style::Augment => {
                // Augment only accepts a path to a script, never a shell command line.
                let script = ctx.augment_script();
                let code = ctx.augment_code();
                if script.is_symlink() || read(&script)?.is_some_and(|v| v != code) {
                    return manual(format!(
                        "{} is not Tandem's script. It was left alone.",
                        ctx.short(&script)
                    ));
                }
                write(ctx, &script, &code)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700))?;
                }
                Json::object([
                    ("type", Json::text("command")),
                    ("command", Json::text(script.to_string_lossy())),
                    ("timeout", number(3000)),
                ])
            }
            Style::Claude => Json::object([
                ("type", Json::text("command")),
                ("command", command),
                ("timeout", number(10)),
            ]),
            // Codex caps SessionEnd and Interrupt hooks at 3 seconds and warns about anything longer.
            Style::Codex => Json::object([
                ("type", Json::text("command")),
                ("command", command),
                ("timeout", number(3)),
            ]),
            Style::Cursor => Json::object([("command", command), ("timeout", number(3))]),
            Style::Gemini => Json::object([
                ("name", Json::text("tandem")),
                ("type", Json::text("command")),
                ("command", command),
                ("timeout", number(10_000)),
            ]),
        };
        let events: &[&str] = match style {
            Style::Cascade => &["pre_user_prompt", "post_cascade_response"],
            Style::Crush => &[
                "TurnStart",
                "TurnEnd",
                "Interrupt",
                "StopFailure",
                "SessionEnd",
            ],
            Style::Augment => &["PreToolUse", "Stop", "SessionEnd"],
            Style::Claude if self.name == "commandcode" => &["PreToolUse", "Stop"],
            Style::Claude if self.source == "trae-agent" => &["UserPromptSubmit", "Stop"],
            Style::Claude => &CLAUDE_TURNS,
            Style::Codex => &["UserPromptSubmit", "Stop", "SessionEnd", "Interrupt"],
            Style::Cursor => &["beforeSubmitPrompt", "stop"],
            Style::Gemini => &["BeforeAgent", "AfterAgent", "SessionEnd"],
        };
        let hooks = data
            .entry("hooks", Json::Object(Vec::new()))
            .context("settings are an object")?;
        let mut add = |event: &str, entry: Json| {
            if let Some(Json::Array(list)) = hooks.entry(event, Json::Array(Vec::new())) {
                list.push(entry);
            }
        };
        let group = |handler: Json| Json::object([("hooks", Json::Array(vec![handler]))]);
        for event in events {
            // Cursor lists handlers directly; the others group them.
            let entry = if matches!(style, Style::Cursor | Style::Cascade | Style::Crush) {
                handler.clone()
            } else {
                group(handler.clone())
            };
            add(event, entry);
        }
        // Tool calls are watched in the background: Tandem never holds up a command or an edit.
        let background = |handler: &Json| {
            let mut copy = handler.clone();
            if let Json::Object(fields) = &mut copy {
                fields.push(("async".into(), Json::Bool(true)));
            }
            copy
        };
        if style == Style::Gemini {
            for event in ["BeforeTool", "AfterTool"] {
                add(event, group(handler.clone()));
            }
        }
        if style == Style::Codex {
            let background = background(&handler);
            for event in ["PreToolUse", "PostToolUse", "PermissionRequest"] {
                add(event, group(background.clone()));
            }
        }
        if self.name == "claude" {
            if ctx.remote {
                add("SessionStart", group(handler.clone()));
            }
            // A turn that ends on an API error reports this instead of Stop.
            add("StopFailure", group(handler.clone()));
            let background = background(&handler);
            for event in CLAUDE_TOOLS {
                add(
                    event,
                    Json::object([
                        ("matcher", Json::text("*")),
                        ("hooks", Json::Array(vec![background.clone()])),
                    ]),
                );
            }
        }
        // The others that copy Claude Code's shape don't all run a hook in the background, so these are short.
        let (turns, calls): (&[&str], &[&str]) = match self.name {
            "junie" => (&["StopFailure"], &[]),
            "droid" => (&[], &["PreToolUse", "PostToolUse"]),
            "qwen" => (
                &["StopFailure"],
                &["PreToolUse", "PostToolUse", "PostToolUseFailure"],
            ),
            "qoder" => (
                &[],
                &[
                    "PreToolUse",
                    "PostToolUse",
                    "PostToolUseFailure",
                    "PermissionRequest",
                ],
            ),
            "devin" => (&[], &["PreToolUse", "PostToolUse", "PermissionRequest"]),
            "grok" => (
                &["StopFailure"],
                &["PreToolUse", "PostToolUse", "PostToolUseFailure"],
            ),
            "fx" => (
                &["StopFailure"],
                &[
                    "PreToolUse",
                    "PostToolUse",
                    "PostToolUseFailure",
                    "PermissionRequest",
                ],
            ),
            "coco" => (&[], &["PreToolUse", "PostToolUse", "PermissionRequest"]),
            _ => (&[], &[]),
        };
        if !turns.is_empty() || !calls.is_empty() {
            let short = Json::object([
                ("type", Json::text("command")),
                ("command", Json::text(ctx.hook_command(self.source))),
                ("timeout", number(3)),
            ]);
            for event in turns.iter().chain(calls) {
                add(event, group(short.clone()));
            }
        }
        // Cursor reports a finished call, an edit and the end of its session apart from the turn itself. Its
        // permission hooks are the ones that block on a malformed reply, so Tandem registers none of them.
        if style == Style::Cursor {
            for event in [
                "sessionEnd",
                "postToolUse",
                "postToolUseFailure",
                "afterFileEdit",
            ] {
                add(event, handler.clone());
            }
            data.entry("version", Json::Number(1.into()));
        }
        if self.source == "trae-agent" {
            data.entry("version", Json::Number(1.into()));
        }
        if data != before {
            self.save(ctx, &path, &data, previous.as_deref())?;
        }
        if data.get("disableAllHooks") == Some(&Json::Bool(true)) {
            return Ok(format!(
                "{} turns off all hooks (disableAllHooks), so nothing reports until that changes.",
                ctx.short(&path)
            ));
        }
        Ok(match self.name {
            "claude" => "Restart open Claude Code sessions so they pick up the hooks.".into(),
            "codex" => "One step left: open Codex, run /hooks and approve the Tandem hooks. Codex skips new \
                        hooks until you do."
                .into(),
            "trae-agent" | "trae-cn" => "Allow Global hooks in Trae Settings → Hooks.".into(),
            "qoder" => "Restart Qoder so it picks up the hooks.".into(),
            "coco" => "Restart CoCo sessions so they pick up the hooks. Run /hooks inside CoCo to check them.".into(),
            "devin" => "Restart Devin sessions so they pick up the hooks.".into(),
            "grok" => "Grok runs your own hooks only in folders you trust. In a new folder, run /hooks-trust.".into(),
            "fx" => "Review the Tandem entries with `fx hook list`, then approve them with `fx hook trust` and restart fx.".into(),
            _ => String::new(),
        })
    }

    // DSH accepts local plugin paths relative to the patch. Restrict edits to
    // top-level block sequences and our own exact entry. An empty document
    // breaks DSH startup, so restore an empty list when the last row goes.
    fn configure_dsh(&self, ctx: &mut Context, remove: bool) -> Result<bool> {
        let files = self.files(ctx);
        let (plugin, patch) = (&files[0], &files[1]);
        let code = self.plugin(ctx);
        let old = read(plugin)?;
        let original = read(patch)?;
        let text = original.as_deref().unwrap_or_default();
        let ours = text.contains(DSH_PATCH);
        if remove && !ours && old.is_none() {
            return Ok(false);
        }
        let empty_patch = format!("{DSH_EMPTY}{DSH_PATCH}");
        let rest = if text.contains(&empty_patch) {
            text.replacen(&empty_patch, "[]\n", 1)
        } else {
            text.replacen(DSH_PATCH, "", 1)
        };
        if plugin.is_symlink()
            || patch.is_symlink()
            || old.as_ref().is_some_and(|s| s != &code)
            || ["tandem.mjs", "tandem-recorder", BEGIN, END, DSH_EMPTY]
                .iter()
                .any(|v| rest.contains(v))
        {
            return manual(format!(
                "Check {} and {}. Linked or edited files were left alone.",
                ctx.short(plugin),
                ctx.short(patch)
            ));
        }
        if remove {
            if ours {
                if rest.is_empty() {
                    std::fs::remove_file(patch)?;
                } else if rest
                    .lines()
                    .all(|line| line.trim().is_empty() || line.trim_start().starts_with('#'))
                {
                    write(ctx, patch, &format!("{rest}[]\n"))?;
                } else {
                    write(ctx, patch, &rest)?;
                }
            }
            if old.is_some() {
                std::fs::remove_file(plugin)?;
            }
            return Ok(true);
        }
        if rest.contains("tandem-hooks.json") {
            return manual(
                "Remove the old Tandem bridge entry from cordis.patch.yml first.".into(),
            );
        }
        // Prepend to a block list without reformatting existing YAML or touching nested lists.
        let mut lines = rest
            .lines()
            .filter(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#'));
        let updated = match lines.next() {
            None => format!("{DSH_PATCH}{rest}"),
            Some("[]") if lines.next().is_none() => rest
                .split_inclusive('\n')
                .map(|line| {
                    if line.trim_end() == "[]" {
                        empty_patch.as_str()
                    } else {
                        line
                    }
                })
                .collect(),
            Some(first)
                if first.starts_with("- ") && lines.all(|line| line.starts_with([' ', '-'])) =>
            {
                format!("{DSH_PATCH}{rest}")
            }
            _ => {
                return manual(format!(
                    "{} needs a YAML block list. The file was left alone.",
                    ctx.short(patch)
                ));
            }
        };
        if old.is_none() {
            write(ctx, plugin, &code)?;
        }
        if !ours && let Err(error) = write(ctx, patch, &updated) {
            if old.is_none() {
                let _ = std::fs::remove_file(plugin);
            }
            return Err(error);
        }
        Ok(true)
    }

    fn hermes_block(&self, ctx: &Context) -> String {
        let command = command_line(&ctx.hook_argv(self.source)).replace('\'', "''");
        let mut lines = vec![BEGIN.to_owned(), "hooks:".to_owned()];
        for event in ["pre_llm_call", "post_llm_call", "on_session_end"] {
            lines.push(format!("  {event}:"));
            lines.push(format!("    - command: '{command}'"));
            lines.push("      timeout: 10".to_owned());
        }
        lines.push(END.to_owned());
        lines.join("\n") + "\n"
    }

    fn vibe_block(ctx: &Context) -> Result<String> {
        let command = serde_json::to_string(&ctx.hook_command("vibe"))?;
        let mut text = format!("{BEGIN}\n");
        for (kind, matcher) in [
            ("pre_agent", "main"),
            ("notification", "re:turn_completed|turn_failed"),
            ("session_end", ""),
        ] {
            text.push_str(&format!("[[hooks]]\nname = \"tandem-{kind}\"\ntype = \"{kind}\"\ncommand = {command}\ntimeout = 3.0\n"));
            if !matcher.is_empty() {
                text.push_str(&format!("match = \"{matcher}\"\n"));
            }
        }
        text.push_str(END);
        text.push('\n');
        Ok(text)
    }

    fn strip_toml(&self, ctx: &Context, original: &str) -> Result<String> {
        if self.name != "vibe" {
            return Ok(remove_blocks(original));
        }
        let stripped = original.replacen(&Self::vibe_block(ctx)?, "", 1);
        if stripped
            .lines()
            .any(|line| matches!(line.trim(), BEGIN | END))
        {
            return manual("The Tandem block in Vibe hooks was edited and was left alone.".into());
        }
        Ok(stripped)
    }

    /// Kimi Code and Mistral Vibe read hooks from TOML. Tables can be appended to any file, so setup adds its own marked block.
    fn install_kimi(&self, ctx: &mut Context) -> Result<String> {
        let path = self.files(ctx).remove(0);
        let original = read(&path)?.unwrap_or_default();
        if self.name == "vibe" && toml::from_str::<toml::Table>(&original).is_err() {
            return manual(format!(
                "{} is invalid TOML, so it was left alone",
                ctx.short(&path)
            ));
        }
        let mut text = self.strip_toml(ctx, &original)?;
        // An inline `hooks = [...]` can't be extended by a table.
        if text.lines().any(|l| {
            l.strip_prefix("hooks")
                .is_some_and(|r| r.trim_start().starts_with('='))
        }) {
            return manual(format!(
                "{} already sets `hooks` on one line. Turn it into [[hooks]] tables, then run setup again",
                ctx.short(&path)
            ));
        }
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        // A JSON string is also a TOML basic string.
        let command = serde_json::to_string(&ctx.hook_command(self.source))?;
        if self.name == "vibe" {
            text.push_str(&Self::vibe_block(ctx)?);
            if toml::from_str::<toml::Table>(&text).is_err() {
                return manual(format!(
                    "{} cannot accept additional hook tables",
                    ctx.short(&path)
                ));
            }
            write(ctx, &path, &text)?;
            return Ok("Start a new Vibe session to load these hooks.".into());
        }
        text.push_str(BEGIN);
        text.push('\n');
        for event in [
            "UserPromptSubmit",
            "Stop",
            "StopFailure",
            "Interrupt",
            "SessionEnd",
            "PreToolUse",
            "PostToolUse",
            "PostToolUseFailure",
            "PermissionRequest",
        ] {
            text.push_str(&format!(
                "[[hooks]]\nevent = \"{event}\"\ncommand = {command}\ntimeout = 3\n"
            ));
        }
        text.push_str(END);
        text.push('\n');
        write(ctx, &path, &text)?;
        Ok("Open Kimi Code sessions pick the hooks up by themselves, or after /reload.".into())
    }

    /// Antigravity keys each set of hooks by a name, so Tandem's is one entry of its own.
    fn install_antigravity(&self, ctx: &mut Context) -> Result<String> {
        let path = self.files(ctx).remove(0);
        let (mut data, previous) = self.load(ctx, &path)?;
        let before = data.clone();
        let handler = Json::object([
            ("type", Json::text("command")),
            ("command", Json::text(ctx.hook_command(self.source))),
            ("timeout", Json::Number(3.into())),
        ]);
        let plain = Json::Array(vec![handler.clone()]);
        // No PreToolUse: its answer decides whether the call may run, which is not Tandem's to say.
        let ours = Json::object([
            ("PreInvocation", plain.clone()),
            (
                "PostToolUse",
                Json::Array(vec![Json::object([
                    ("matcher", Json::text("*")),
                    ("hooks", plain.clone()),
                ])]),
            ),
            ("Stop", plain),
        ]);
        let slot = data
            .entry("tandem", Json::Null)
            .context("hooks are an object")?;
        if *slot != Json::Null && !slot.pretty("").contains(&marker(self.source)) {
            return manual(format!(
                "{} already has hooks named tandem that setup did not write",
                ctx.short(&path)
            ));
        }
        *slot = ours;
        if data != before {
            self.save(ctx, &path, &data, previous.as_deref())?;
        }
        Ok("Restart Antigravity, then /hooks should list tandem.".into())
    }

    /// Hermes reads hooks from YAML. Rather than rewrite YAML, setup appends its own marked block.
    fn install_hermes(&self, ctx: &mut Context) -> Result<String> {
        let path = self.files(ctx).remove(0);
        let mut text = remove_blocks(&read(&path)?.unwrap_or_default());
        // A block mapping cannot be appended to a complete flow-style
        // document. A second hooks key can silently shadow the user's hooks.
        let mut lines = text
            .lines()
            .map(str::trim_start)
            .filter(|line| !line.is_empty() && !line.starts_with('#') && *line != "---")
            .peekable();
        if lines.peek().is_some_and(|l| l.starts_with(['{', '[']))
            || lines.any(|l| {
                l == "..."
                    || ["hooks", "'hooks'", "\"hooks\""].iter().any(|key| {
                        l.strip_prefix(key)
                            .is_some_and(|r| r.trim_start().starts_with(':'))
                    })
            })
        {
            return manual(format!(
                "Cannot append a hooks block safely to {}. Merge the following into your YAML settings:\n{}",
                ctx.short(&path),
                self.hermes_block(ctx)
            ));
        }
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&self.hermes_block(ctx));
        write(ctx, &path, &text)?;
        Ok("Hermes asks you to allow each hook the first time it runs.".into())
    }

    /// Removes this tool's connection. Returns whether there was one.
    fn uninstall(&self, ctx: &mut Context) -> Result<bool> {
        match self.kind {
            Kind::Feed => {
                if self.name == "zed-agent" {
                    zed_logging(ctx, false)?;
                }
                if !self.installed(ctx) {
                    return Ok(false);
                }
                std::fs::remove_file(feeds::marker(ctx, self.name))?;
                Ok(true)
            }
            Kind::Dsh | Kind::Hooks(_) => {
                let dsh = matches!(self.kind, Kind::Dsh);
                let removed = dsh && self.configure_dsh(ctx, true)?;
                // Also retire the beta.26 bridge manifest, preserving unrelated hooks.
                let path = if dsh {
                    ctx.folder(Some("DSH_HOME"), ".dsh")
                        .join("tandem-hooks.json")
                } else {
                    self.files(ctx).remove(0)
                };
                let (mut data, previous) = match self.load(ctx, &path) {
                    Ok(found) => found,
                    Err(error) => {
                        let ours = read(&path)?.is_some_and(|t| t.contains(&marker(self.source)));
                        return if ours { Err(error) } else { Ok(removed) };
                    }
                };
                if !self.strip(&mut data, ctx) {
                    return Ok(removed);
                }
                let nothing_left =
                    matches!(&data, Json::Object(f) if f.iter().all(|f| f.0 == "version"));
                if nothing_left {
                    std::fs::remove_file(&path)?;
                } else {
                    self.save(ctx, &path, &data, previous.as_deref())?;
                }
                if self.name == "augment"
                    && !ctx.augment_script().is_symlink()
                    && read(&ctx.augment_script())? == Some(ctx.augment_code())
                {
                    std::fs::remove_file(ctx.augment_script())?;
                }
                Ok(true)
            }
            Kind::Plugin => {
                let mut removed = false;
                for path in self.files(ctx) {
                    if path.is_symlink() {
                        return manual(format!("{} is a symlink; left alone", ctx.short(&path)));
                    }
                    if let Some(t) = read(&path)? {
                        if t != self.plugin(ctx) && !known_old_plugin(self, ctx, &t)? {
                            if t.contains(OURS) {
                                return manual(format!(
                                    "{} was edited; left alone",
                                    ctx.short(&path)
                                ));
                            }
                            continue;
                        }
                        std::fs::remove_file(&path)?;
                        removed = true;
                    }
                }
                Ok(removed)
            }
            Kind::Antigravity => {
                let path = self.files(ctx).remove(0);
                if !read(&path)?.is_some_and(|t| t.contains(&marker(self.source))) {
                    return Ok(false);
                }
                let (mut data, previous) = self.load(ctx, &path)?;
                data.remove("tandem");
                if data == Json::Object(Vec::new()) {
                    std::fs::remove_file(&path)?;
                } else {
                    self.save(ctx, &path, &data, previous.as_deref())?;
                }
                Ok(true)
            }
            Kind::Hermes | Kind::Kimi => {
                let path = self.files(ctx).remove(0);
                match read(&path)? {
                    Some(text) if text.contains(BEGIN) => {
                        let cleaned = self.strip_toml(ctx, &text)?;
                        write(ctx, &path, &cleaned)?;
                        Ok(true)
                    }
                    _ => Ok(false),
                }
            }
            Kind::WakaTime => {
                let path = wakatime_file(ctx);
                match read(&path)? {
                    Some(text) if text.starts_with(&format!("# {OURS}")) => {
                        std::fs::remove_file(&path)?;
                        Ok(true)
                    }
                    Some(text) if text.contains(BEGIN) => {
                        write(ctx, &path, &remove_blocks(&text))?;
                        Ok(true)
                    }
                    _ => Ok(false),
                }
            }
            Kind::VsCode => {
                if !self.installed(ctx) {
                    return Ok(false);
                }
                self.run_editor(&["--uninstall-extension", EXTENSION_ID])?;
                Ok(true)
            }
            Kind::Browser => {
                // Every browser's manifest, installed or not, so none is left behind.
                let mut removed = false;
                for found in browser::BROWSERS {
                    let path = browser::manifest_path(&ctx.home, found);
                    if read(&path)?.is_some_and(|t| t.contains(OURS)) {
                        std::fs::remove_file(&path)?;
                        removed = true;
                    }
                }
                Ok(removed)
            }
        }
    }
}

/// Every WakaTime plugin (JetBrains, Vim, Neovim, Sublime, Zed, Emacs and more) reads this one file.
fn wakatime_file(ctx: &Context) -> PathBuf {
    if let Some(folder) = variable("WAKATIME_HOME") {
        return folder.join(".wakatime.cfg");
    }
    let standard = ctx.home.join(".wakatime.cfg");
    let xdg = ctx.config_home().join("wakatime/wakatime.cfg");
    if xdg.is_file() && !standard.exists() {
        xdg
    } else {
        standard
    }
}

fn install_wakatime(ctx: &mut Context) -> Result<String> {
    let path = wakatime_file(ctx);
    let url = format!("http://127.0.0.1:{}/api/v1", ctx.port);
    let key = ctx.wakatime_key.clone();
    let text = read(&path)?;
    if text
        .as_deref()
        .is_none_or(|t| t.starts_with(&format!("# {OURS}")))
    {
        write(
            ctx,
            &path,
            &format!(
                "# {OURS}\n[settings]\napi_url = {url}\napi_key = {key}\nsync_ai_disabled = true\n"
            ),
        )?;
        return Ok("Install any WakaTime editor plugin and it reports to Tandem.".into());
    }
    let mut text = text.unwrap_or_default();
    if !ctx.also_wakatime && !text.contains(BEGIN) {
        return manual(
            "kept as it is, so WakaTime or Hackatime keeps working. To also send editor activity to Tandem, run \
             setup with --also-wakatime (VS Code does not need it)"
                .into(),
        );
    }
    text = remove_blocks(&text);
    let entry = format!(".* = {url}|{key}");
    let mut lines: Vec<&str> = text.lines().collect();
    match lines.iter().position(|l| l.trim_end() == "[api_urls]") {
        Some(at) => {
            let catch_all = lines[at + 1..]
                .iter()
                .take_while(|l| !l.starts_with('['))
                .any(|l| {
                    l.trim_start()
                        .strip_prefix(".*")
                        .is_some_and(|r| r.trim_start().starts_with('='))
                });
            if catch_all {
                return manual(
                    "your [api_urls] section already sends everything somewhere else, so it was left alone".into(),
                );
            }
            lines.splice(at + 1..at + 1, [BEGIN, entry.as_str(), END]);
        }
        None => lines.extend([BEGIN, "[api_urls]", entry.as_str(), END]),
    }
    let text = lines.join("\n") + "\n";
    write(ctx, &path, &text)?;
    // wakatime-cli sends to destinations one at a time and stops at the first failure.
    Ok("While the Tandem recorder is stopped, WakaTime holds back your other uploads until it runs again.".into())
}

// The recorder itself.

async fn admin(
    key: &str,
    port: u16,
    method: reqwest::Method,
    path: &str,
) -> Option<reqwest::Response> {
    let client = crate::upload::client().ok()?;
    let mut request = client.request(method, format!("http://127.0.0.1:{port}{path}"));
    if path == "/admin/idle"
        && let Some(pane) = crate::tmux::current()
    {
        request = request.header(crate::tmux::HEADER, pane);
    }
    let response = request
        .bearer_auth(key)
        .timeout(Duration::from_secs(40))
        .send()
        .await
        .ok()?;
    Some(response)
}

/// The port and admin key of the recorder serving this journal.
fn recorder(ctx: &Context) -> Option<(u16, String)> {
    let store = Store::open(&ctx.state, &ctx.home).ok()?;
    // The daemon writes its port beside the extension's key.
    let code = std::fs::read_to_string(ctx.state.join("editor.code")).ok()?;
    let port = code.split(':').next()?.parse().ok()?;
    Some((port, Keys::of(&store).admin))
}

pub async fn alive(ctx: &Context) -> bool {
    let Some((port, key)) = recorder(ctx) else {
        return false;
    };
    admin(&key, port, reqwest::Method::GET, "/admin/health")
        .await
        .is_some_and(|r| r.status().is_success())
}

/// Asks the running recorder to upload now. `None` when none is running.
pub async fn ask_to_sync(ctx: &Context) -> Option<Result<u64>> {
    if !alive(ctx).await {
        return None;
    }
    let (port, key) = recorder(ctx)?;
    let response = admin(&key, port, reqwest::Method::POST, "/admin/sync").await?;
    let value: serde_json::Value = match response.bytes().await {
        Ok(body) => serde_json::from_slice(&body).unwrap_or_default(),
        Err(error) => return Some(Err(error.into())),
    };
    Some(match value["error"].as_str() {
        Some(error) => Err(anyhow::anyhow!("{error}")),
        None => Ok(value["sent"].as_u64().unwrap_or(0)),
    })
}

/// What the running recorder says about its idle reading.
async fn idle_status(ctx: &Context) -> Option<(String, bool, bool, String)> {
    let (port, key) = recorder(ctx)?;
    let response = admin(&key, port, reqwest::Method::GET, "/admin/idle").await?;
    let value: serde_json::Value = serde_json::from_slice(&response.bytes().await.ok()?).ok()?;
    Some((
        match value["source"].as_str() {
            Some(source) => format!("on ({source})"),
            None => format!(
                "not available: {}. Unmarked automated prompts are harder to spot, and scrolling isn't counted",
                value["unavailable"].as_str().unwrap_or("no reading")
            ),
        },
        value["proves_input"].as_bool().unwrap_or(false),
        value["lately"].is_object(),
        value["t3"].as_str().unwrap_or("unavailable").to_owned(),
    ))
}

/// Stops only a recorder that proves it serves this journal.
async fn stop(ctx: &Context) -> bool {
    if !alive(ctx).await {
        return true;
    }
    if let Some((port, key)) = recorder(ctx) {
        admin(&key, port, reqwest::Method::POST, "/admin/stop").await;
    }
    for _ in 0..50 {
        if !alive(ctx).await {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
}

// A headless login does not run desktop autostart entries. Reuse the
// installed recorder after a reboot without waiting for it in the hook.
pub(crate) fn wake_remote(store: &Store, home: &Path) {
    if !matches!(store.meta("presence_check"), Ok(Some(v)) if v == "off") {
        return;
    }
    let Some(port) = store
        .meta("port")
        .ok()
        .flatten()
        .and_then(|s| s.parse::<u16>().ok())
    else {
        return;
    };
    let addr = ([127, 0, 0, 1], port).into();
    if std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(30))
        .is_err_and(|e| e.kind() == std::io::ErrorKind::ConnectionRefused)
    {
        let ctx = Context::new(
            home.to_owned(),
            crate::data_folder(home),
            store.state.clone(),
        );
        if ctx.data.join("bin").join(INSTALLED).is_file()
            && std::env::current_exe().is_ok_and(|p| p == ctx.program())
        {
            let _ = launch(&ctx);
        }
    }
}

fn launch(ctx: &Context) -> Result<()> {
    let log = std::fs::File::create(ctx.state.join("recorder.log"))?;
    let mut command = Command::new(ctx.program());
    command
        .arg("--state")
        .arg(&ctx.state)
        .arg("daemon")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log);
    // Its own process group, so closing this terminal doesn't take it along.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0000_0008 | 0x0000_0200);
    command.spawn()?;
    Ok(())
}

pub(crate) async fn start(ctx: &Context) -> Result<bool> {
    launch(ctx)?;
    for _ in 0..80 {
        if alive(ctx).await {
            return Ok(true);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(false)
}

fn free_port(preferred: u16) -> Result<u16> {
    std::iter::once(preferred)
        .chain(DEFAULT_PORT..DEFAULT_PORT + 20)
        .find(|&port| std::net::TcpListener::bind(("127.0.0.1", port)).is_ok())
        .context("no free local port between 8765 and 8784")
}

/// Copies this program somewhere stable, so hooks keep working if the download is deleted.
fn install_program(ctx: &Context) -> Result<()> {
    let current = std::env::current_exe()?;
    let target = ctx.program();
    let folder = target.parent().expect("the program has a folder");
    std::fs::create_dir_all(folder)?;
    if target.canonicalize().ok() != current.canonicalize().ok() {
        let new = target.with_extension("new");
        std::fs::copy(&current, &new)?;
        std::fs::rename(&new, &target)?;
        write_private(&folder.join(INSTALLED), &format!("{OURS}\n"))?;
    }
    Ok(())
}

const TRAY_NAME: &str = if cfg!(windows) {
    "tandem-tray.exe"
} else {
    "tandem-tray"
};

/// The tray widget that came with this program: beside it, or in the same app bundle.
pub fn bundled_tray() -> Option<PathBuf> {
    let tray = std::env::current_exe().ok()?.parent()?.join(TRAY_NAME);
    tray.is_file().then_some(tray)
}

/// Whether there is a desktop to show the tray on.
pub fn desktop() -> bool {
    cfg!(any(windows, target_os = "macos"))
        || ["WAYLAND_DISPLAY", "DISPLAY"]
            .iter()
            .any(|name| std::env::var_os(name).is_some_and(|v| !v.is_empty()))
}

/// Copies the tray widget beside the installed program. Returns where it is, if there is one.
fn install_tray(ctx: &Context) -> Result<Option<PathBuf>> {
    let target = ctx.tray();
    let Some(current) = bundled_tray() else {
        return Ok(target.is_file().then_some(target));
    };
    if target.canonicalize().ok() != current.canonicalize().ok() {
        let new = target.with_extension("new");
        std::fs::copy(&current, &new)?;
        #[cfg(unix)]
        std::fs::set_permissions(&new, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
        // A running tray keeps its old file open; the new one takes over at the next sign-in.
        std::fs::rename(&new, &target)?;
    }
    Ok(Some(target))
}

fn start_tray(tray: &Path, show: bool) -> Result<()> {
    let mut command = std::process::Command::new(tray);
    if !show {
        command.arg("--hidden");
    }
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    Ok(())
}

/// A `tandem` command in `~/.local/bin`, when that folder is on PATH and nothing else owns the name.
fn launcher(ctx: &Context) -> Option<PathBuf> {
    if cfg!(windows) {
        return None;
    }
    let folder = ctx.home.join(".local/bin");
    if !std::env::split_paths(&std::env::var_os("PATH")?).any(|p| p == folder) {
        return None;
    }
    let path = folder.join("tandem");
    // The shell installer placed this very executable on PATH. Replace it with
    // the normal launcher so CLI calls follow the managed copy after updates.
    if !path.is_symlink() && std::env::current_exe().is_ok_and(|p| p == path) {
        return Some(path);
    }
    match read(&path) {
        Ok(None) if !path.exists() => Some(path),
        Ok(Some(text)) if text.contains(OURS) => Some(path),
        _ => None,
    }
}

pub struct Options {
    pub yes: bool,
    pub show_app: bool,
    pub approve_codex_hooks: bool,
    pub dry_run: bool,
    pub only: Vec<String>,
    pub skip: Vec<String>,
    pub auto_projects: bool,
    /// Off sends no repository links. Setup leaves the setting alone when this is on, so re-running it can't
    /// quietly turn links back on after `tandem repo-links off`.
    pub repo_links: bool,
    pub idle_check: bool,
    pub tmux_timing: bool,
    /// Pairs this computer through the browser with this server once the recorder runs. Left out, setup pairs
    /// with Tandem's hosted service, or keeps the server this computer is already paired with.
    pub server: Option<String>,
    /// Set up without pairing, so nothing leaves this computer until `tandem login` or `tandem pair` runs.
    pub offline: bool,
    /// Whether tools installed later are connected by themselves. `None` asks once, or keeps the earlier answer.
    pub auto_connect: Option<bool>,
}

/// Every tool setup knows how to connect.
pub fn tool_names() -> Vec<String> {
    TOOLS.iter().map(|t| t.name.to_owned()).collect()
}

fn selected(ctx: &Context, options: &Options) -> Vec<&'static Tool> {
    TOOLS
        .iter()
        .filter(|t| {
            t.detect(ctx)
                && (!options.only.is_empty() || t.automatic(ctx))
                && !options.skip.iter().any(|s| s == t.name)
                && (options.only.is_empty() || options.only.iter().any(|o| o == t.name))
        })
        .collect()
}

fn confirmed(yes: bool, question: &str) -> Result<bool> {
    if yes {
        return Ok(true);
    }
    if !std::io::stdin().is_terminal() {
        println!("Run again with --yes to apply these changes without a prompt.");
        return Ok(false);
    }
    print!("\n{question} [Y/n] ");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    Ok(matches!(
        answer.trim().to_lowercase().as_str(),
        "" | "y" | "yes"
    ))
}

pub async fn setup(ctx: &mut Context, mut options: Options) -> Result<bool> {
    let only_roo = options.only.iter().any(|name| is_roo(name));
    let skip_roo = options.skip.iter().any(|name| is_roo(name));
    options.skip.retain(|name| !is_roo(name));
    for name in options.only.iter_mut().chain(&mut options.skip) {
        *name = named(name)?.name.to_owned();
    }
    ctx.remote = !options.idle_check;
    let found = selected(ctx, &options);
    // Checked before anything changes, so a bad address costs nothing.
    let given = options.server.as_deref().map(upload::origin).transpose()?;
    // With no --server and no --offline, this computer pairs with the hosted service.
    let server = match (options.offline, given) {
        (true, _) => None,
        (false, Some(server)) => Some(server),
        (false, None) => Some(upload::origin(&upload::default_server())?),
    };
    println!("Tandem setup\n");
    println!(
        "  recorder   copy to {}, start it now and at every sign-in",
        ctx.short(&ctx.program())
    );
    println!(
        "  journal    {} (paths stay on this computer)",
        ctx.short(&ctx.state)
    );
    println!(
        "  projects   {}",
        if options.auto_projects {
            "git projects appear by themselves the first time a tool reports from them"
        } else {
            "only folders you add with `tandem add`"
        }
    );
    println!(
        "  repo links {}",
        if options.repo_links {
            "a project's git remote is sent, only for GitHub, GitLab, Codeberg and Bitbucket"
        } else {
            "off, so no repository links are sent"
        }
    );
    println!(
        "  idle check {}",
        if options.idle_check {
            "reads only how long your keyboard and mouse have been idle"
        } else if options.tmux_timing {
            "desktop off, tmux prompt timing on (active pane timestamps only)"
        } else {
            "off, because you work on this machine from another one"
        }
    );
    println!(
        "  auto-connect {}",
        match options.auto_connect {
            Some(true) => "on: tools installed later are connected within minutes",
            Some(false) => "off: tools installed later are left alone",
            None =>
                "on unless you say no: asked after you confirm, and on with --yes. --no-auto-connect stops it",
        }
    );
    if bundled_tray().is_some() {
        println!(
            "  tray       {}",
            if !options.idle_check {
                "off, because you work on this machine from another one"
            } else if desktop() {
                "the tray widget starts at sign-in, showing today's time and pause"
            } else {
                "off, because there is no desktop here to show it on"
            }
        );
    }
    if let Some(server) = &server {
        if ctx.remote {
            println!("  pairing    with a code from Settings on {server}");
        } else {
            println!("  pairing    in your browser, with {server}, once the recorder runs");
        }
    } else {
        println!("  pairing    off, so nothing leaves this computer until you pair it");
    }
    if server.is_some() && crate::release_version().starts_with('v') {
        println!(
            "  updates    daily signed updates on hosted Tandem. Use tandem auto-update off to disable."
        );
    }
    println!("\nFound on this computer:");
    for tool in &found {
        println!("  {:40} {}", tool.label, tool.describe(ctx));
        if tool.name == "codex" && options.approve_codex_hooks {
            println!(
                "  Approve Tandem’s seven Codex activity hooks for this user. Use --skip codex to opt out."
            );
        }
    }
    if options.dry_run {
        println!("\nDry run: nothing was changed.");
        return Ok(true);
    }
    if !confirmed(options.yes, "Go ahead?")? {
        return Ok(false);
    }
    // Asked only now, so a dry run or a refusal records no answer.
    let auto = auto_connect_choice(ctx, &options)?;

    // A running recorder keeps its port and program file; stop it so the new copy takes over.
    if !stop(ctx).await {
        println!("\n  An older recorder is still running. Stop it, then run setup again.");
        return Ok(false);
    }
    install_program(ctx)?;
    {
        let store = Store::open(&ctx.state, &ctx.home)?;
        let preferred = store
            .meta("port")?
            .and_then(|p| p.parse().ok())
            .unwrap_or(DEFAULT_PORT);
        ctx.port = free_port(preferred)?;
        ctx.wakatime_key = Keys::of(&store).wakatime;
        store.set_meta("port", Some(&ctx.port.to_string()))?;
        store.set_meta(
            "auto_projects",
            Some(if options.auto_projects { "on" } else { "off" }),
        )?;
        if !options.repo_links {
            store.set_meta("repo_links", Some("off"))?;
        }
        store.set_meta(
            "presence_check",
            Some(if options.idle_check { "on" } else { "off" }),
        )?;
        store.set_meta("tmux_timing", options.tmux_timing.then_some("on"))?;
        store.set_meta("auto_connect", Some(if auto { "on" } else { "off" }))?;
    }

    // Every tool ends with a decision. Only a tool with no decision, or one setup found missing, may be connected
    // later by itself. A skipped or excluded tool never is, and neither is one setup has already connected.
    let store = Store::open(&ctx.state, &ctx.home)?;
    if only_roo || skip_roo {
        store.set_meta("tool.roo", skip_roo.then_some("disconnected"))?;
    }
    for tool in &TOOLS {
        let skipped = options.skip.iter().any(|s| s == tool.name);
        let excluded = !options.only.is_empty() && !options.only.iter().any(|o| o == tool.name);
        if skipped {
            decide(&store, tool, "skipped")?;
        } else if excluded {
            decide(&store, tool, "excluded")?;
        } else if !found.iter().any(|f| f.name == tool.name)
            && store.meta(&decision_key(tool))?.is_none()
        {
            decide(&store, tool, "absent")?;
        }
    }

    println!();
    let mut next_steps = Vec::new();
    for tool in &found {
        let result = tool.install(ctx);
        decide(
            &store,
            tool,
            if result.is_ok() { "connected" } else { "left" },
        )?;
        match result {
            Err(error) if error.is::<Manual>() => println!("  [skipped] {}: {error}", tool.label),
            Err(error) => println!("  [failed]  {}: {error:#}", tool.label),
            Ok(note) => {
                println!("  [ok]      {}", tool.label);
                if tool.name == "codex"
                    && options.approve_codex_hooks
                    && crate::codex::trusted(
                        &ctx.home,
                        &tool.files(ctx)[0],
                        &ctx.hook_command(tool.source),
                        true,
                    )
                    .await
                    .unwrap_or(false)
                {
                    next_steps.push(
                        "Codex: Tandem hooks approved. Restart open sessions to begin tracking."
                            .into(),
                    );
                } else if !note.is_empty() {
                    next_steps.push(format!("{}: {note}", tool.label));
                }
            }
        }
    }
    if let Some(path) = launcher(ctx) {
        let argv = command_line(&[ctx.program().to_string_lossy().into_owned()]);
        let script = format!("#!/bin/sh\n# {OURS}\nexec {argv} \"$@\"\n");
        if std::env::current_exe().is_ok_and(|p| p == path) {
            write_private(&path, &script)?;
        } else {
            write(ctx, &path, &script)?;
        }
        #[cfg(unix)]
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
    }
    if let Err(error) = autostart::set(&ctx.home, &ctx.program(), &ctx.state, true) {
        println!("  [failed]  start at sign-in: {error:#}");
    }
    // The tray widget, when it came with this program and there is a desktop to show it on.
    let mut app = None;
    match install_tray(ctx) {
        Ok(Some(tray)) if options.idle_check && desktop() => {
            match autostart::set_tray(&ctx.home, &tray, true) {
                Ok(()) => {
                    app = Some(tray);
                    println!("  [ok]      desktop app, widget at sign-in");
                }
                Err(error) => println!("  [failed]  tray widget at sign-in: {error:#}"),
            }
        }
        Ok(_) => {
            let _ = autostart::set_tray(&ctx.home, &ctx.tray(), false);
        }
        Err(error) => println!("  [failed]  tray widget: {error:#}"),
    }
    if !start(ctx).await? {
        println!(
            "\nThe recorder did not start. See {}.",
            ctx.short(&ctx.state.join("recorder.log"))
        );
        return Ok(false);
    }
    if !next_steps.is_empty() {
        println!("\nWorth knowing:");
        for step in next_steps {
            println!("  - {step}");
        }
    }
    println!("\nDone. Open a git project and work as usual.");
    let journal = Mutex::new(store);
    let paired_to = lock(&journal).meta("server")?;
    let mut paired = true;
    // With no --server, a computer already paired somewhere keeps that server: setup doesn't move it to the
    // hosted service by itself.
    let server = match (&server, &paired_to) {
        (Some(url), Some(remembered)) if options.server.is_none() && remembered != url => {
            println!(
                "\nThis computer stays paired with {remembered}. To pair it with {url}, run `tandem login \
                 --server {url}`."
            );
            None
        }
        (server, _) => server.clone(),
    };
    match server {
        Some(server) if ctx.remote && paired_to.is_none() => {
            println!(
                "\nGet a pairing code in Settings on {server}, then run `tandem pair CODE --server {server}` on this host."
            );
        }
        Some(server) if paired_to.as_deref() != Some(server.as_str()) => {
            match login::login(
                &journal,
                &server,
                None,
                login::WAIT,
                login::browser_wanted(),
                login::show,
            )
            .await
            {
                Ok(kept) => {
                    println!("\nPaired. The device key is kept in {kept}.");
                }
                Err(error) => {
                    println!("\n  {error:#}");
                    println!("  Run `tandem login` to pair this computer.");
                    paired = false;
                }
            }
        }
        Some(_) => println!("\nThis computer is already paired with that server."),
        None if paired_to.is_none() => {
            println!(
                "To see your time online, run `tandem login` to pair this computer with Tandem's hosted \
                 service. Where there's no browser, use a pairing code from Settings: `tandem pair CODE`."
            );
        }
        None => {}
    }
    println!("Check connections any time with: tandem doctor");
    if let Some(tray) = app
        && let Err(error) = start_tray(&tray, options.show_app)
    {
        println!("  [failed]  desktop app: {error:#}");
    }
    Ok(paired)
}

fn decision_key(tool: &Tool) -> String {
    format!("tool.{}", tool.name)
}

/// Setup's decision for a tool, kept in the journal. See `setup` for what each one allows.
fn decide(store: &Store, tool: &Tool, decision: &str) -> Result<()> {
    store.set_meta(&decision_key(tool), Some(decision))?;
    Ok(())
}

/// Only a tool setup never decided about, or found missing, may be connected by itself later.
fn may_connect_by_itself(decision: Option<&str>) -> bool {
    matches!(decision, None | Some("absent"))
}

/// Whether tools installed later are connected by themselves. On unless the person says no: asked once, unless
/// `--auto-connect` or `--no-auto-connect` answers it, or an earlier setup did.
fn auto_connect_choice(ctx: &Context, options: &Options) -> Result<bool> {
    if let Some(answer) = options.auto_connect {
        return Ok(answer);
    }
    let store = Store::open(&ctx.state, &ctx.home)?;
    if let Some(earlier) = store.meta("auto_connect")? {
        return Ok(earlier == "on");
    }
    confirmed_or_default(options.yes, "Connect tools you install later by yourself?")
}

/// A yes-or-no question whose answer is yes unless the person says otherwise, or nobody can be asked.
fn confirmed_or_default(yes: bool, question: &str) -> Result<bool> {
    if yes || !std::io::stdin().is_terminal() {
        return Ok(true);
    }
    confirmed(false, question)
}

/// The tools the daemon may connect now: auto-connect is on, the recorder isn't paused, and the tool turned up since
/// setup. A look at PATH and a few folders, so it is cheap to ask every few minutes.
pub fn due(store: &Store, ctx: &Context) -> Result<Vec<&'static Tool>> {
    if store.meta("auto_connect")?.as_deref() != Some("on") || store.paused()? {
        return Ok(Vec::new());
    }
    let mut due = Vec::new();
    for tool in &TOOLS {
        if !matches!(tool.kind, Kind::Feed)
            && tool.automatic(ctx)
            && may_connect_by_itself(store.meta(&decision_key(tool))?.as_deref())
            && tool.detect(ctx)
        {
            due.push(tool);
        }
    }
    Ok(due)
}

/// Upgrade only previously connected integrations in a managed, updating install.
/// Treat a removed, edited or linked file as a user decision. Do not run setup
/// again or change the defaults of any integration.
pub fn refreshable(store: &Store) -> Result<Vec<&'static Tool>> {
    let mut tools = vec![];
    if store.paused()? {
        return Ok(tools);
    }
    for tool in &TOOLS {
        if matches!(tool.kind, Kind::VsCode | Kind::Plugin)
            && store
                .meta(&decision_key(tool))?
                .is_some_and(|s| s == "connected" || s.starts_with("auto:"))
        {
            tools.push(tool);
        }
    }
    Ok(tools)
}

pub fn refresh_connected(ctx: &mut Context, tool: &Tool) -> Result<()> {
    use sha2::{Digest, Sha256};
    if matches!(tool.kind, Kind::VsCode) {
        let package = ctx.data.join("tandem-recorder.vsix");
        if package.is_symlink() || !package.is_file() || !tool.detect(ctx) {
            return Ok(());
        }
        let installed = std::fs::read(&package)?;
        if installed != EXTENSION
            && !matches!(
                format!("{:x}", Sha256::digest(&installed)).as_str(),
                "51d9e9883b49787f44b043386e06c6fb977fdccf5fe14a4f62fa2b60389943d7"
                    | "5283544da820ec00bacf436102818d6cd7cbac041b6b950cb7d1d9a2386dfc0a"
            )
        {
            return Ok(());
        }
        let versions = tool.run_editor(&["--list-extensions", "--show-versions"])?;
        if versions.lines().any(|line| {
            line.trim()
                .eq_ignore_ascii_case("tandem.tandem-recorder@0.7.0")
                || line
                    .trim()
                    .eq_ignore_ascii_case("tandem.tandem-recorder@0.8.0")
        }) {
            tool.install(ctx)?;
        }
        return Ok(());
    }
    for file in tool.files(ctx) {
        if file.is_symlink() || !file.is_file() || file.metadata()?.len() > 16_384 {
            continue;
        }
        let current = std::fs::read_to_string(&file)?;
        if known_old_plugin(tool, ctx, &current)? {
            write(ctx, &file, &tool.plugin(ctx))?;
        }
    }
    Ok(())
}

/// Only exact shipped templates after installation-path substitution belong to us.
fn known_old_plugin(tool: &Tool, ctx: &Context, current: &str) -> Result<bool> {
    use sha2::{Digest, Sha256};
    // Exact beta.18, beta.20, beta.22 and beta.24 templates before substitution of the local command.
    let prior: &[&str] = match tool.name {
        "copilot" => return Ok(current == tool.copilot_manifest(ctx, &CLAUDE_TURNS)),
        "pi" | "omp" => &[
            "06a3c35287511423ad7c4ca3a10857fee2bf81ef9b4812843b628065b919a9f0",
            "3c4d8ab952c2f3744053cf4be08681a7996480775c3084ffd5cda822b26402cd",
            "e87712f1fc506011eae550d8a49137d091d5a47060ecb00dbfcd745522d0275a",
            "850077b133556f36bb6efd891bdd473608f31530be25fbd73c56b2682a2f1f8f",
            "6e85fa4bbf56e35f50b8a3638954c3f9ba8a847f5d6504f821ecf235de0e1090",
        ],
        "opencode" | "kilo" => &[
            "9487b3e93486fe134ccf2917409b1cf3f8848db33222857f4e757adeb074a119",
            "f5259712e197f2ea084551e78b7a66710ea07e16e27f00308219d90dd20b1bc3",
            "39728c8dd336fe21dd2e98330889e2d9ba1a7d056035b453ef00e66739f336ef",
            "d9ac6778986da58e37b5ff4a04757a561c63111e7c2a7427a2863f2bd62a0f48",
        ],
        "amp" => &[
            "de4c675877d035980a5ad4920aa83f750470682ba120f4f239f4bd2bb53ab6d7",
            "a21037002e5329d5de47ae4cbee7725f841b5ae28054c189cc2b03d8ef2b65ce",
            "f70ce85e5fa816476d13af8cd6925f2197d925ab1e62584d19dec695b2c783c9",
            "0acd4e9165739af5e66542e0fa7c277c74827bb8919e1acc7ab3706e0015bc81",
        ],
        _ => return Ok(false),
    };
    let argv = serde_json::to_string(&ctx.hook_argv(tool.source))?;
    let template = current.replacen(&argv, "__TANDEM_COMMAND__", 1);
    Ok(current != template
        && prior.contains(&format!("{:x}", Sha256::digest(template.as_bytes())).as_str()))
}

/// Connects one tool exactly as setup does, and returns the decision to keep for it.
pub fn connect_by_itself(ctx: &mut Context, tool: &Tool) -> String {
    match tool.install(ctx) {
        Ok(note) => {
            eprintln!("tandem: connected {} by itself", tool.label);
            if !note.is_empty() {
                eprintln!("tandem: {}: {note}", tool.label);
            }
            format!("auto:{}", now_ms())
        }
        Err(error) => {
            eprintln!(
                "tandem: could not connect {} by itself: {error:#}",
                tool.label
            );
            "left".to_owned()
        }
    }
}

/// Makes the daemon's decision for a tool, after `connect_by_itself`.
pub fn record(store: &Store, tool: &Tool, decision: &str) -> Result<()> {
    decide(store, tool, decision)
}

fn is_roo(name: &str) -> bool {
    matches!(name, "roo" | "roo-code")
}

fn named(name: &str) -> Result<&'static Tool> {
    let name = match name {
        "codebuff" => "freebuff",
        "t3" | "t3-code" => "t3code",
        "openchamber" => "opencode",
        "auggie" => "augment",
        "command-code" => "commandcode",
        "zed" => "zed-agent",
        name if is_roo(name) => "code",
        name => name,
    };
    TOOLS.iter().find(|t| t.name == name).with_context(|| {
        let known: Vec<&str> = TOOLS.iter().map(|t| t.name).collect();
        format!("unknown tool {name}; choose from {}", known.join(", "))
    })
}

/// Connects one tool on a computer that is already set up. Every other tool and setting is left as it is, which
/// `setup --only` doesn't promise.
pub fn connect(ctx: &mut Context, store: &Store, name: &str) -> Result<String> {
    let tool = named(name)?;
    let Some(port) = store.meta("port")?.and_then(|p| p.parse().ok()) else {
        bail!("run `tandem setup` first");
    };
    ctx.port = port;
    ctx.wakatime_key = Keys::of(store).wakatime;
    ctx.remote = store.meta("presence_check")?.as_deref() == Some("off");
    let note = tool.install(ctx)?;
    decide(store, tool, "connected")?;
    if is_roo(name) {
        store.set_meta("tool.roo", None)?;
    }
    Ok(format!("Connected {}. {note}", tool.label)
        .trim_end()
        .to_owned())
}

/// Removes one tool's connection, and keeps Tandem from connecting it by itself again.
pub fn disconnect(ctx: &mut Context, store: &Store, name: &str) -> Result<String> {
    if is_roo(name) {
        store.set_meta("tool.roo", Some("disconnected"))?;
        return Ok("Disconnected Roo Code. The shared editor extension is still installed.".into());
    }
    let tool = named(name)?;
    let removed = tool.uninstall(ctx)?;
    decide(store, tool, "disconnected")?;
    Ok(if removed {
        format!(
            "Disconnected {}. Tandem won't connect it by itself again. `tandem setup --only {name}` connects it.",
            tool.label
        )
    } else {
        format!("{} wasn't connected.", tool.label)
    })
}

/// What `tandem status` and `tandem doctor` say about connecting tools by themselves.
pub fn describe_automatic(store: &Store, now: i64) -> Result<Vec<String>> {
    let mut lines = Vec::new();
    lines.push(
        if store.meta("auto_connect")?.as_deref() == Some("on") {
            "  auto       on: tools installed later are connected within minutes. `tandem auto-connect off` stops it"
        } else {
            "  auto       off: tools installed later are left alone. `tandem auto-connect on` turns it on"
        }
        .to_owned(),
    );
    for tool in &TOOLS {
        let at = store
            .meta(&decision_key(tool))?
            .and_then(|d| d.strip_prefix("auto:").and_then(|t| t.parse::<i64>().ok()));
        if let Some(at) = at {
            lines.push(format!(
                "  auto       {} connected itself {}. `tandem disconnect {}` undoes it",
                tool.label,
                report::ago(at, now),
                tool.name
            ));
        }
    }
    Ok(lines)
}

/// Forgets this computer's pairing. Returns whether there was one.
fn unpair_for_uninstall(ctx: &Context) -> Result<bool> {
    let store = Store::open(&ctx.state, &ctx.home)?;
    let paired = store.meta("server")?.is_some();
    crate::upload::unpair(&store)?;
    Ok(paired)
}

pub async fn uninstall(ctx: &mut Context, yes: bool, purge: bool) -> Result<bool> {
    println!(
        "This removes Tandem's hooks, plugins, editor extension and sign-in entry, and stops the recorder."
    );
    if purge {
        println!(
            "It also deletes your journal and backups in {}.",
            ctx.short(&ctx.data)
        );
    }
    if !confirmed(yes, "Remove Tandem?")? {
        return Ok(false);
    }
    // Before anything is removed, so a later start of the recorder can't connect a tool again.
    if ctx.state.join("recorder.sqlite3").is_file() {
        Store::open(&ctx.state, &ctx.home)?.set_meta("auto_connect", Some("off"))?;
    }
    let mut failures = 0;
    for tool in &TOOLS {
        match tool.uninstall(ctx) {
            Ok(true) => println!("  [removed] {}", tool.label),
            Ok(false) => {}
            Err(error) => {
                failures += 1;
                println!("  [failed]  {}: {error:#}", tool.label);
            }
        }
    }
    let command = ctx.home.join(".local/bin/tandem");
    if read(&command)?.is_some_and(|t| t.contains(OURS)) {
        std::fs::remove_file(&command)?;
    }
    if let Err(error) = autostart::set(&ctx.home, &ctx.program(), &ctx.state, false) {
        failures += 1;
        println!("  [failed]  sign-in entry: {error:#}");
    }
    if let Err(error) = autostart::set_tray(&ctx.home, &ctx.tray(), false) {
        failures += 1;
        println!("  [failed]  tray sign-in entry: {error:#}");
    }
    if !stop(ctx).await {
        failures += 1;
        println!("  [failed]  the recorder is still running");
    }
    if failures > 0 {
        return Ok(false);
    }
    // The device key leaves the system store, or the journal, with the pairing. Stopped first, so no upload is
    // using it.
    if ctx.state.join("recorder.sqlite3").is_file() {
        match unpair_for_uninstall(ctx) {
            Ok(true) => println!("  [removed] this computer's pairing and device key"),
            Ok(false) => {}
            Err(error) => {
                failures += 1;
                println!("  [failed]  device key: {error:#}");
            }
        }
    }
    if failures > 0 {
        return Ok(false);
    }
    // Only files setup made are deleted. TANDEM_HOME can point anywhere, so no folder is removed whole.
    let folder = ctx.data.join("bin");
    if folder.join(INSTALLED).is_file() {
        std::fs::remove_file(folder.join(INSTALLED))?;
        std::fs::remove_file(ctx.program())?;
        for file in [ctx.program(), ctx.tray()] {
            let _ = std::fs::remove_file(file.with_extension("previous"));
        }
        // A running tray keeps its file open; on Windows that file stays until the tray quits.
        let _ = std::fs::remove_file(ctx.tray());
        let _ = std::fs::remove_dir(&folder);
    }
    let _ = std::fs::remove_file(ctx.data.join("tandem-recorder.vsix"));
    if purge {
        for name in [
            "recorder.sqlite3",
            "recorder.sqlite3-wal",
            "recorder.sqlite3-shm",
            "editor.code",
            "recorder.log",
            "upload.lock",
        ] {
            let _ = std::fs::remove_file(ctx.state.join(name));
        }
        let backups = ctx.data.join("backups");
        for entry in std::fs::read_dir(&backups).into_iter().flatten().flatten() {
            // Backups are named with the time first.
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.split_once('-').is_some_and(|(time, _)| {
                time.len() >= 13 && time.bytes().all(|b| b.is_ascii_digit())
            }) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        for folder in [&backups, &ctx.state, &ctx.data] {
            // Only empty folders go.
            let _ = std::fs::remove_dir(folder);
        }
        println!("  [removed] journal and backups");
    } else {
        println!(
            "\nYour journal is kept in {}. Use --purge-data to delete it.",
            ctx.short(&ctx.state)
        );
    }
    Ok(true)
}

/// Source totals are not per-integration totals. Several editors share the
/// vscode source, and a successful local append says nothing about scoring.
pub fn sources_json(ctx: &Context, running: bool) -> Result<()> {
    use serde_json::json;
    let store = Store::open(&ctx.state, &ctx.home)?;
    let tools: Vec<_> = TOOLS
        .iter()
        .map(|tool| {
            let detected = tool.listed(ctx);
            let configured = detected.then(|| tool.installed(ctx));
            let template = match tool.name {
                "cline" => Some("cline-cli-plugin-v3"),
                "opencode2" => Some("opencode-server-v2"),
                "opencode" | "kilo" => Some("opencode-plugin-v1"),
                "pi" | "omp" => Some("pi-events-v1"),
                _ => None,
            };
            // A marker can survive edits or an older build. Exact equality
            // describes this template, never the host version or a live callback.
            let current = template.filter(|_| configured == Some(true)).map(|_| {
                let expected = tool.plugin(ctx);
                tool.files(ctx)
                    .iter()
                    .any(|p| read(p).ok().flatten().as_ref() == Some(&expected))
            });
            json!({"name":tool.name, "label":tool.label, "source":tool.source, "detected":detected,
            "configured":configured, "expected_protocol":template, "current_template":current,
            "state":match (configured,current) {
               (None,_)=>"not_detected", (Some(false),_)=>"not_configured",
               (_,Some(false))=>"different_template", _=>"configured",
            }})
        })
        .collect();
    let tx = store.db.unchecked_transaction()?;
    let mut counts = tx.prepare(
        "SELECT source, min(occurred_at_ms), max(occurred_at_ms), count(*),
           count(*) FILTER (WHERE sent=0 AND held_ms IS NULL),
           count(*) FILTER (WHERE sent=0 AND held_ms IS NOT NULL),
           count(*) FILTER (WHERE sent=1 AND rejected IS NULL),
           count(*) FILTER (WHERE sent=1 AND rejected IS NOT NULL),
           count(*) FILTER (WHERE sent=2)
         FROM events WHERE project IS NOT NULL AND event_type IN
          ('editor.heartbeat','human.activity.span','human.prompt.submit','agent.run.start',
           'artifact.change','terminal.run.start','test.result','build.result')
         GROUP BY source ORDER BY source",
    )?;
    let activity = counts.query_map([], |r| Ok(json!({
        "source":r.get::<_,String>(0)?, "first_ms":r.get::<_,i64>(1)?, "last_ms":r.get::<_,i64>(2)?,
        "retained":r.get::<_,i64>(3)?, "queued":r.get::<_,i64>(4)?, "held":r.get::<_,i64>(5)?,
        "acknowledged":r.get::<_,i64>(6)?, "rejected":r.get::<_,i64>(7)?, "local_only":r.get::<_,i64>(8)?,
    })))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut dispositions = tx.prepare(
        "SELECT source, disposition, count(*) FROM adapter_status
         GROUP BY source, disposition ORDER BY source, disposition",
    )?;
    let receipts = dispositions.query_map([], |r| Ok(json!({
        "source":r.get::<_,String>(0)?, "disposition":r.get::<_,String>(1)?, "count":r.get::<_,i64>(2)?
    })))?.collect::<rusqlite::Result<Vec<_>>>()?;
    println!(
        "{}",
        json!({"version":1,"recorder_version":crate::release_version(), "running":running,
        "paused":store.paused()?, "project_activity":activity, "integrations":tools,
        "receipts":receipts, "ledger_visibility":"unknown"})
    );
    Ok(())
}

pub async fn doctor(ctx: &Context) -> Result<bool> {
    let running = alive(ctx).await;
    println!("Tandem doctor\n");
    println!(
        "  recorder   {}",
        if running {
            "running"
        } else {
            "not running: run `tandem setup` again, or `tandem daemon`"
        }
    );
    let store = Store::open(&ctx.state, &ctx.home)?;
    crate::print_status(&store)?;
    let quarantined: i64 = store
        .db
        .query_row("SELECT count(*) FROM quarantine", [], |r| r.get(0))?;
    if quarantined > 0 {
        println!(
            "  journal    {quarantined} old events without a project mapping isolated locally until expiry"
        );
    }
    match store
        .meta("hook_commit_ms")?
        .and_then(|s| s.parse::<i64>().ok())
    {
        Some(at) => println!(
            "  hooks      last queued or held event {}s ago, server acknowledgement separate",
            (crate::now_ms() - at).max(0) / 1000
        ),
        None => println!("  hooks      no confirmed journal change since upgrade"),
    }
    if let Some(outcome) = store.meta("hook_disposition")? {
        println!("  intake     last receipt outcome — {outcome}");
    }
    if ctx.state.join("hook-loss").is_file() {
        println!(
            "  capture    A hook could not be confirmed. Coverage may be incomplete. See the local hook-loss marker."
        );
    }
    println!("  device key {}", crate::secrets::describe(&store));
    println!("  screen lock {}", crate::lock::describe(&store));
    let links = if store.meta("repo_links")?.as_deref() == Some("off") {
        "off: no project's git remote is sent"
    } else {
        "on: only GitHub, GitLab, Codeberg and Bitbucket remotes are sent, never their credentials"
    };
    println!("  repo links {links}");
    if store.meta("window_check")?.as_deref() == Some("on") {
        println!(
            "  windows    {}",
            match crate::front::Front::open() {
                Ok(_) =>
                    "input counts only with a terminal, an editor or an agent's app in front".into(),
                Err(why) => format!("on, but not available: {why}"),
            }
        );
    }
    let reading = idle_status(ctx).await;
    if let Some((status, ..)) = &reading {
        println!("  idle check {status}");
    }
    let now = now_ms();
    let timing = if store.paused()? || store.meta("presence_check")?.as_deref() == Some("off") {
        "disabled"
    } else if !running || reading.is_none() {
        "offline"
    } else if matches!(reading, Some((_, false, false, _))) {
        "unsupported on this input source"
    } else if matches!(reading, Some((_, true, false, _))) {
        "enabled, waiting for an input history"
    } else if store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM events WHERE event_type='human.prompt.submit'
         AND occurred_at_ms BETWEEN ?1 AND ?2 AND json_valid(body) AND json_extract(body,'$.actor')='human'
         AND json_extract(body,'$.payload.typed_ms') IS NOT NULL)",
        [now - 7 * crate::store::DAY_MS, now],
        |r| r.get::<_, bool>(0),
    )? {
        "recorded in the past 7 days"
    } else {
        "enabled, no timed prompt observed in the past 7 days"
    };
    println!("  prompt timing   {timing} (device input estimate across tools)");
    if store.meta("t3_desktop")?.is_some() {
        let status = if store.paused()? {
            "paused"
        } else if crate::lock::open_since(&store)?.is_some() {
            "locked"
        } else {
            match reading.as_ref() {
                None => "offline",
                Some((_, false, _, _)) => "waiting for verified desktop input",
                Some(s) => s.3.as_str(),
            }
        };
        println!("  T3 Desktop   {status} (private). See tandem recovery for recorded segments.");
        println!("  thread scope  {}", crate::desktop::health(&store, now)?);
    } else {
        println!("  T3 Desktop   off. See tandem recovery --help for private estimates.");
    }
    println!("  For editor selections use Tandem: Capture Health in VS Code.");
    let coverage = report::prompt_coverage(&store, now_ms())?;
    if !coverage.is_empty() {
        println!("  Prompt timing on this computer over the past 7 days");
        for line in coverage {
            println!("    {line}");
        }
    }
    println!();
    for tool in &TOOLS {
        if !tool.listed(ctx) {
            continue;
        }
        let last: Option<i64> = store.db.query_row(
            "SELECT max(occurred_at_ms) FROM events WHERE source = ?1",
            [tool.source],
            |r| r.get(0),
        )?;
        let installed = tool.installed(ctx);
        let last = match last {
            Some(at) => format!("last report {}", report::ago(at, now_ms())),
            None if installed && tool.name == "codex" => match crate::codex::trusted(
                &ctx.home,
                &tool.files(ctx)[0],
                &ctx.hook_command(tool.source),
                false,
            )
            .await
            {
                Ok(true) => "hooks trusted, no reports yet. Restart open Codex sessions",
                Ok(false) => {
                    "approval pending. Run tandem setup --only codex or use /hooks in Codex"
                }
                Err(_) => "no reports yet. Check /hooks in Codex for Tandem",
            }
            .to_owned(),
            None => "no reports yet".to_owned(),
        };
        let by_itself = store
            .meta(&decision_key(tool))?
            .is_some_and(|d| d.starts_with("auto:"));
        let state = match (installed, by_itself) {
            (true, true) => "auto-connected",
            (true, false) => "connected",
            (false, _) => "not connected",
        };
        println!("  {:40} {state:14} {last}", tool.label);
    }
    Ok(running)
}

#[test]
fn refresh_respects_connection_decisions_and_pause() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("state"), dir.path()).unwrap();
    let tool = TOOLS.iter().find(|t| t.name == "omp").unwrap();
    for (decision, expected) in [
        ("absent", false),
        ("skipped", false),
        ("left", false),
        ("disconnected", false),
        ("connected", true),
        ("auto:1", true),
    ] {
        decide(&store, tool, decision).unwrap();
        assert_eq!(refreshable(&store).unwrap().len(), usize::from(expected));
    }
    store.set_meta("paused", Some("1")).unwrap();
    assert!(refreshable(&store).unwrap().is_empty());
}

/// Release rehearsal. Use a throwaway home and the original templates from
/// the previous release. Never populate the user's real integration folders.
#[test]
#[ignore = "requires the beta.22 Git objects and an isolated configuration environment"]
fn beta22_managed_plugins_refresh_without_replacing_customizations() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut ctx = Context::new(
        root.path().into(),
        root.path().join("data"),
        root.path().join("state"),
    );
    for (name, file) in [
        ("opencode", "opencode.js"),
        ("kilo", "opencode.js"),
        ("amp", "amp.ts"),
        ("pi", "tandem.ts"),
        ("omp", "tandem.ts"),
    ] {
        let tool = TOOLS.iter().find(|t| t.name == name).unwrap();
        let old = Command::new("git")
            .args([
                "show",
                &format!("8f13f85b0a08046e651d69ca79fca2f6bd78cf8b:apps/adapters/{file}"),
            ])
            .output()?;
        assert!(old.status.success());
        let old = String::from_utf8(old.stdout)?.replace(
            "__TANDEM_COMMAND__",
            &serde_json::to_string(&ctx.hook_argv(tool.source))?,
        );
        let paths = tool.files(&ctx);
        assert_eq!(paths.len(), 1);
        let path = &paths[0];
        assert!(
            path.starts_with(root.path())
                && !path
                    .components()
                    .any(|c| c == std::path::Component::ParentDir)
        );
        std::fs::create_dir_all(path.parent().unwrap())?;
        let custom = format!("{old}\n// my edits");
        std::fs::write(path, &custom)?;
        refresh_connected(&mut ctx, tool)?;
        assert_eq!(std::fs::read_to_string(path)?, custom);
        std::fs::write(path, old)?;
        refresh_connected(&mut ctx, tool)?;
        assert_eq!(std::fs::read_to_string(path)?, tool.plugin(&ctx), "{name}");
        std::fs::remove_file(path)?;
        refresh_connected(&mut ctx, tool)?;
        assert!(!path.exists());
    }
    Ok(())
}
