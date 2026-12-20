// SPDX-License-Identifier: AGPL-3.0-only
//! Per-user sign-in entries, added only by `tandem setup`: one for the recorder and one for the tray widget. The
//! recorder's uses the Python recorder's names, so setup replaces that recorder's entry and the two never both start.

use anyhow::{Context, Result, bail};
use std::path::Path;

/// What an entry is called: the Windows Run value, and the macOS label and Linux desktop file name.
struct Names {
    windows: &'static str,
    label: &'static str,
}

const RECORDER: Names = Names {
    windows: "Tandem",
    label: "org.tandem.recorder",
};
const TRAY: Names = Names {
    windows: "Tandem tray",
    label: "org.tandem.tray",
};

pub fn set(home: &Path, program: &Path, state: &Path, enabled: bool) -> Result<()> {
    let command = [
        program.to_string_lossy().into_owned(),
        "--state".into(),
        state.to_string_lossy().into_owned(),
        "daemon".into(),
    ];
    entry(home, &RECORDER, &command, enabled)
}

/// The tray widget, started in the tray only.
pub fn set_tray(home: &Path, tray: &Path, enabled: bool) -> Result<()> {
    let command = [tray.to_string_lossy().into_owned(), "--hidden".into()];
    entry(home, &TRAY, &command, enabled)?;
    #[cfg(target_os = "linux")]
    {
        let data = std::env::var_os("XDG_DATA_HOME")
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(".local/share"));
        let launcher = data.join("applications/surf.fazin.tandem.tray.desktop");
        let exec = desktop_command(&command[..1]);
        let content = format!(
            "[Desktop Entry]\nType=Application\nName=Tandem\nComment=Local coding time and agent activity\nExec={exec}\nIcon=surf.fazin.tandem.tray\nTerminal=false\nCategories=Development;\nActions=Widget;\n\n[Desktop Action Widget]\nName=Show widget\nExec={exec} --widget\n"
        );
        let icon = data.join("icons/hicolor/128x128/apps/surf.fazin.tandem.tray.png");
        if enabled {
            std::fs::create_dir_all(icon.parent().unwrap())?;
            std::fs::write(
                &icon,
                include_bytes!("../../../apps/recorder/src-tauri/icons/128x128.png"),
            )?;
        } else if icon.is_file() {
            std::fs::remove_file(icon)?;
        }
        write_entry(&launcher, &content, enabled)?;
    }
    Ok(())
}

fn desktop_command(command: &[String]) -> String {
    // Escape arguments for the desktop entry's string and Exec parsers.
    command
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
        .collect::<Vec<_>>()
        .join(" ")
}

fn entry(home: &Path, names: &Names, command: &[String], enabled: bool) -> Result<()> {
    if cfg!(windows) {
        let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
        let mut reg = std::process::Command::new("reg");
        if enabled {
            let line = crate::setup::command_line(command);
            reg.args([
                "add",
                key,
                "/v",
                names.windows,
                "/t",
                "REG_SZ",
                "/d",
                &line,
                "/f",
            ]);
        } else {
            reg.args(["delete", key, "/v", names.windows, "/f"]);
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
            home.join(format!("Library/LaunchAgents/{}.plist", names.label)),
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
                 \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict>\
                 <key>Label</key><string>{label}</string><key>ProgramArguments</key>\
                 <array>{arguments}</array><key>RunAtLoad</key><true/></dict></plist>\n",
                label = names.label
            ),
        )
    } else {
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(".config"));
        (
            config.join(format!("autostart/{}.desktop", names.label)),
            format!(
                "[Desktop Entry]\nType=Application\nName=Tandem\nTerminal=false\nExec={}\n",
                desktop_command(command)
            ),
        )
    };
    write_entry(&path, &content, enabled)
}

fn write_entry(path: &Path, content: &str, enabled: bool) -> Result<()> {
    if enabled {
        std::fs::create_dir_all(path.parent().expect("the entry has a folder"))?;
        crate::write_private(path, content)?;
    } else if let Err(error) = std::fs::remove_file(path) {
        if error.kind() != std::io::ErrorKind::NotFound {
            return Err(error.into());
        }
    }
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn the_tray_gets_its_own_entry_that_starts_it_hidden() {
        let home = std::env::temp_dir().join(format!(
            "tandem-autostart-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(".config"));
        if config.starts_with(&home) && std::env::var_os("XDG_DATA_HOME").is_none() {
            let tray = home.join("bin/tandem-tray");
            set_tray(&home, &tray, true).unwrap();
            let entry =
                std::fs::read_to_string(config.join("autostart/org.tandem.tray.desktop")).unwrap();
            assert!(
                entry.contains(&format!("Exec=\"{}\" \"--hidden\"", tray.display())),
                "{entry}"
            );
            assert!(
                !config
                    .join("autostart/org.tandem.recorder.desktop")
                    .exists()
            );
            let app = home.join(".local/share/applications/surf.fazin.tandem.tray.desktop");
            let menu = std::fs::read_to_string(&app).unwrap();
            assert!(menu.contains("--widget") && !menu.contains("--hidden"));
            set_tray(&home, &tray, false).unwrap();
            assert!(!app.exists());
            assert!(!config.join("autostart/org.tandem.tray.desktop").exists());
            // Removing it again is fine.
            set_tray(&home, &tray, false).unwrap();
        }
        let _ = std::fs::remove_dir_all(&home);
    }
}
