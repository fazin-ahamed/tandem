// SPDX-License-Identifier: AGPL-3.0-only
//! A per-user sign-in entry, added only by `tandem setup`. It uses the Python recorder's names, so setup replaces
//! that recorder's entry and the two never both start.

use anyhow::{Context, Result, bail};
use std::path::Path;

pub fn set(home: &Path, program: &Path, state: &Path, enabled: bool) -> Result<()> {
    let command = [
        program.to_string_lossy().into_owned(),
        "--state".into(),
        state.to_string_lossy().into_owned(),
        "daemon".into(),
    ];
    if cfg!(windows) {
        let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
        let mut reg = std::process::Command::new("reg");
        if enabled {
            let line = crate::setup::command_line(&command);
            reg.args([
                "add", key, "/v", "Tandem", "/t", "REG_SZ", "/d", &line, "/f",
            ]);
        } else {
            reg.args(["delete", key, "/v", "Tandem", "/f"]);
        }
        let done = reg.output().context("could not run reg")?;
        // Deleting an entry that isn't there is fine.
        if enabled && !done.status.success() {
            bail!("Windows did not save the sign-in entry");
        }
        return Ok(());
    }
    if command.iter().any(|part| part.contains(['\n', '\r'])) {
        bail!("the sign-in entry requires paths on a single line");
    }
    let (path, content) = if cfg!(target_os = "macos") {
        let escape = |s: &str| {
            s.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
        };
        let arguments: String = command
            .iter()
            .map(|a| format!("<string>{}</string>", escape(a)))
            .collect();
        (
            home.join("Library/LaunchAgents/org.tandem.recorder.plist"),
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
                 \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict>\
                 <key>Label</key><string>org.tandem.recorder</string><key>ProgramArguments</key>\
                 <array>{arguments}</array><key>RunAtLoad</key><true/></dict></plist>\n"
            ),
        )
    } else {
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(".config"));
        // Escape arguments for the desktop entry's string and Exec parsers.
        let parts: Vec<String> = command
            .iter()
            .map(|part| {
                let mut argument = String::new();
                for c in part.replace('%', "%%").chars() {
                    if "\\\"`$".contains(c) {
                        argument.push('\\');
                    }
                    argument.push(c);
                }
                format!("\"{}\"", argument.replace('\\', "\\\\"))
            })
            .collect();
        (
            config.join("autostart/org.tandem.recorder.desktop"),
            format!(
                "[Desktop Entry]\nType=Application\nName=Tandem\nTerminal=false\nExec={}\n",
                parts.join(" ")
            ),
        )
    };
    if enabled {
        std::fs::create_dir_all(path.parent().expect("the entry has a folder"))?;
        crate::write_private(&path, &content)?;
    } else if let Err(error) = std::fs::remove_file(&path) {
        if error.kind() != std::io::ErrorKind::NotFound {
            return Err(error.into());
        }
    }
    Ok(())
}
