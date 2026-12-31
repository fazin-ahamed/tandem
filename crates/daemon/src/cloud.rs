// SPDX-License-Identifier: AGPL-3.0-only
//! Explicit, repo-local cloud connections. Never write a credential to the repo.
use crate::{json::Json, setup};
use anyhow::{Context, Result, ensure};
use clap::ValueEnum;
use std::path::Path;

#[derive(Clone, Copy, ValueEnum, PartialEq, Eq)]
pub enum Host {
    Claude,
    Cursor,
    Copilot,
    Amp,
    Capy,
}

const HELPERS: &str = include_str!("../../../apps/cloud/turn.mjs");
const COMMAND: &str = include_str!("../../../apps/cloud/hook.mjs");
const AMP: &str = include_str!("../../../apps/cloud/amp.mjs");

pub fn configure(ctx: &mut setup::Context, root: &Path, host: Host, remove: bool) -> Result<()> {
    ensure!(
        root.join(".git").exists(),
        "Run this at the root of your Git checkout."
    );
    if host == Host::Capy {
        return bundle(ctx, root, "capy", remove);
    }
    let (dir, settings, script, provider) = match host {
        Host::Capy => unreachable!(),
        Host::Claude => (
            ".claude",
            "settings.json",
            "tandem-cloud.mjs",
            "claude-cloud",
        ),
        Host::Copilot => (
            ".github/hooks",
            "tandem.json",
            "tandem-cloud.mjs",
            "copilot-cloud",
        ),
        Host::Cursor => (".cursor", "hooks.json", "tandem-cloud.mjs", "cursor-cloud"),
        Host::Amp => (".amp/plugins", "", "tandem-cloud.ts", "amp-orb"),
    };
    let folder = root.join(dir);
    let file = folder.join(script);
    let path = folder.join(settings);
    for component in [
        root.join(dir.split('/').next().unwrap()),
        folder.clone(),
        file.clone(),
        path.clone(),
    ] {
        ensure!(
            !component.is_symlink(),
            "Refusing linked path {}",
            component.display()
        );
    }
    let code = if host == Host::Amp {
        format!("{HELPERS}\n{AMP}")
    } else {
        format!("{HELPERS}\nconst provider = \"{provider}\";\n{COMMAND}")
    };
    let prior = setup::read(&file)?;
    ensure!(
        prior.as_ref().is_none_or(|old| old == &code),
        "{} has local changes. Left it alone.",
        file.display()
    );
    if host == Host::Amp {
        if !remove {
            setup::write(ctx, &file, &code)?;
        }
    } else {
        let old = setup::read(&path)?;
        let mut data: Json = serde_json::from_str(old.as_deref().unwrap_or("{}"))?;
        let original = data.clone();
        if host != Host::Claude {
            let version = Json::Number(1.into());
            ensure!(
                data.get("version").is_none_or(|v| v == &version),
                "Unsupported hooks version."
            );
            if !remove {
                data.entry("version", version)
                    .context("Expected a hooks object")?;
            }
        }
        let hooks = data
            .entry("hooks", Json::Object(vec![]))
            .context("Expected an object")?;
        let events: &[&str] = match host {
            Host::Cursor => &[
                "beforeSubmitPrompt",
                "postToolUse",
                "postToolUseFailure",
                "stop",
            ],
            Host::Claude => &[
                "UserPromptSubmit",
                "PostToolUse",
                "PostToolUseFailure",
                "Stop",
                "StopFailure",
                "Interrupt",
                "SessionEnd",
            ],
            _ => &[
                "UserPromptSubmit",
                "PostToolUse",
                "PostToolUseFailure",
                "Stop",
                "SessionEnd",
            ],
        };
        let cmd = if host == Host::Claude {
            format!("node \"$CLAUDE_PROJECT_DIR/{dir}/{script}\"")
        } else {
            format!("node {dir}/{script}")
        };
        for event in events {
            let command = if *event == "beforeSubmitPrompt" {
                Json::text(format!("{cmd} {event}"))
            } else {
                Json::text(&cmd)
            };
            let handler = match host {
                Host::Cursor => {
                    Json::object([("command", command), ("timeout", Json::Number(5.into()))])
                }
                Host::Copilot => Json::object([
                    ("type", Json::text("command")),
                    ("command", command),
                    ("timeoutSec", Json::Number(5.into())),
                ]),
                _ => Json::object([(
                    "hooks",
                    Json::Array(vec![Json::object([
                        ("type", Json::text("command")),
                        ("command", command),
                        ("timeout", Json::Number(5.into())),
                    ])]),
                )]),
            };
            if remove && hooks.get(event).is_none() {
                continue;
            }
            let Some(Json::Array(entries)) = hooks.entry(event, Json::Array(vec![])) else {
                anyhow::bail!("Invalid {event} hooks. Left settings alone.");
            };
            if remove {
                let before = entries.len();
                entries.retain(|entry| entry != &handler);
                if before > 0 && entries.is_empty() {
                    hooks.remove(event);
                }
            } else if !entries.contains(&handler) {
                entries.push(handler);
            }
        }
        if remove && matches!(hooks,Json::Object(fields) if fields.is_empty()) {
            data.remove("hooks");
        }
        if remove {
            ensure!(
                !data.pretty("  ").contains(script),
                "A custom hook still uses {script}. Left it alone."
            );
        } else {
            setup::write(ctx, &file, &code)?;
        }
        let empty = data == Json::Object(vec![])
            || data == Json::object([("version", Json::Number(1.into()))]);
        if remove && empty && host == Host::Copilot && prior.is_some() && data != original {
            std::fs::remove_file(&path)?;
        } else if data != original {
            setup::write(ctx, &path, &data.pretty("  "))?;
        }
    }
    if remove {
        if prior.is_some() {
            std::fs::remove_file(&file)?;
        }
        println!("Review the changes in {dir} and revoke the key in Settings → Computers.");
    } else {
        println!(
            "Review and commit the files in {dir}. Set TANDEM_AGENT_KEY and TANDEM_AGENT_URL in the cloud environment only. Get them from the project's Manage tab."
        );
    }
    Ok(())
}

/// These hosts require an explicit registry install or plugin approval. Put
/// portable files in the selected repository without editing the host program.
pub fn bundle(ctx: &mut setup::Context, root: &Path, name: &str, remove: bool) -> Result<()> {
    ensure!(
        root.join(".git").exists(),
        "Run this at the root of your Git checkout."
    );
    let (folder, files, note) = if name == "capy" {
        let uploader = format!(
            "{HELPERS}\nimport {{readFileSync}} from 'node:fs';\nawait submit(JSON.parse(readFileSync(0,'utf8')));"
        );
        let hook = include_str!("../../../apps/cloud/capy.js")
            .replace("__TANDEM_UPLOAD__", &serde_json::to_string(&uploader)?);
        (
            ".capy/tandem",
            vec![
                (
                    "plugin.json",
                    include_str!("../../../apps/cloud/capy.json").to_owned(),
                ),
                ("hooks.js", hook),
            ],
            "In Capy, save .capy/tandem with plugin_save and approve the plugin for this project. Approve paired devices separately. Cloud machines need TANDEM_AGENT_KEY and TANDEM_AGENT_URL.",
        )
    } else {
        (
            ".tandem",
            vec![(
                "pi-durable.mjs",
                include_str!("../../../apps/adapters/pi-durable.mjs").to_owned(),
            )],
            "Import { Tandem } from './.tandem/pi-durable.mjs' and call registry.install(Tandem) in your Pi Durable host.",
        )
    };
    let target = root.join(folder);
    ensure!(
        !target.is_symlink() && !root.join(".capy").is_symlink(),
        "Refusing linked plugin directory"
    );
    for (name, text) in &files {
        let path = target.join(name);
        ensure!(
            !path.is_symlink() && setup::read(&path)?.is_none_or(|s| s == *text),
            "{} was edited and was left alone.",
            path.display()
        );
    }
    for (name, text) in files {
        let path = target.join(name);
        if remove {
            if path.is_file() {
                std::fs::remove_file(path)?;
            }
        } else {
            setup::write(ctx, &path, &text)?;
        }
    }
    if remove {
        let _ = std::fs::remove_dir(target);
        println!(
            "Remove the plugin from its host and revoke any cloud key in Settings → Computers."
        );
    } else {
        println!("{note}")
    }
    Ok(())
}
