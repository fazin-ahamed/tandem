// SPDX-License-Identifier: AGPL-3.0-only
//! Where each browser looks for the native messaging host, and what its manifest says. Setup writes a manifest only
//! for a browser whose profile folder exists, and it names only our two extensions.

use crate::native::{CHROME_ID, FIREFOX_ID};
use crate::setup::OURS;
use serde_json::json;
use std::path::{Path, PathBuf};

/// The host's name. Browsers look for `<name>.json` in each browser's folder.
pub const HOST: &str = "surf.fazin.tandem";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Family {
    /// Chrome, Chromium, Edge and Brave: `allowed_origins`.
    Chromium,
    /// Firefox: `allowed_extensions`.
    Firefox,
}

pub struct Browser {
    pub name: &'static str,
    pub family: Family,
    /// Its profile folder, relative to the home folder. The browser is connected only when this exists.
    pub profile: &'static str,
    /// Where its per-user host manifests go, relative to the home folder.
    pub folder: &'static str,
}

#[cfg(target_os = "linux")]
pub const BROWSERS: &[Browser] = &[
    Browser {
        name: "Google Chrome",
        family: Family::Chromium,
        profile: ".config/google-chrome",
        folder: ".config/google-chrome/NativeMessagingHosts",
    },
    Browser {
        name: "Chromium",
        family: Family::Chromium,
        profile: ".config/chromium",
        folder: ".config/chromium/NativeMessagingHosts",
    },
    Browser {
        name: "Microsoft Edge",
        family: Family::Chromium,
        profile: ".config/microsoft-edge",
        folder: ".config/microsoft-edge/NativeMessagingHosts",
    },
    Browser {
        name: "Brave",
        family: Family::Chromium,
        profile: ".config/BraveSoftware/Brave-Browser",
        folder: ".config/BraveSoftware/Brave-Browser/NativeMessagingHosts",
    },
    Browser {
        name: "Firefox",
        family: Family::Firefox,
        profile: ".mozilla/firefox",
        folder: ".mozilla/native-messaging-hosts",
    },
];

#[cfg(target_os = "macos")]
pub const BROWSERS: &[Browser] = &[
    Browser {
        name: "Google Chrome",
        family: Family::Chromium,
        profile: "Library/Application Support/Google/Chrome",
        folder: "Library/Application Support/Google/Chrome/NativeMessagingHosts",
    },
    Browser {
        name: "Chromium",
        family: Family::Chromium,
        profile: "Library/Application Support/Chromium",
        folder: "Library/Application Support/Chromium/NativeMessagingHosts",
    },
    Browser {
        name: "Microsoft Edge",
        family: Family::Chromium,
        profile: "Library/Application Support/Microsoft Edge",
        folder: "Library/Application Support/Microsoft Edge/NativeMessagingHosts",
    },
    Browser {
        name: "Brave",
        family: Family::Chromium,
        profile: "Library/Application Support/BraveSoftware/Brave-Browser",
        folder: "Library/Application Support/BraveSoftware/Brave-Browser/NativeMessagingHosts",
    },
    Browser {
        name: "Firefox",
        family: Family::Firefox,
        profile: "Library/Application Support/Firefox",
        folder: "Library/Application Support/Mozilla/NativeMessagingHosts",
    },
];

/// Windows finds hosts through registry keys, which this build doesn't write yet.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub const BROWSERS: &[Browser] = &[];

pub fn manifest_path(home: &Path, browser: &Browser) -> PathBuf {
    home.join(browser.folder).join(format!("{HOST}.json"))
}

/// Whether this browser is installed here, judged by its profile folder.
pub fn present(home: &Path, browser: &Browser) -> bool {
    home.join(browser.profile).is_dir()
}

/// The manifest for one browser. `program` must be an absolute path, which Chrome and Firefox both require here.
pub fn manifest(program: &Path, family: Family) -> String {
    let mut value = json!({
        "name": HOST,
        "description": format!("{OURS}. Tandem's recorder, for activity in your browser"),
        "path": program.to_string_lossy(),
        "type": "stdio",
    });
    match family {
        Family::Chromium => {
            value["allowed_origins"] = json!([format!("chrome-extension://{CHROME_ID}/")]);
        }
        Family::Firefox => {
            value["allowed_extensions"] = json!([FIREFOX_ID]);
        }
    }
    let mut text = serde_json::to_string_pretty(&value).expect("manifests serialize");
    text.push('\n');
    text
}

/// The extensions a manifest names, for checks.
#[cfg(test)]
pub fn allowed(manifest: &serde_json::Value) -> Vec<String> {
    ["allowed_origins", "allowed_extensions"]
        .iter()
        .filter_map(|key| manifest.get(*key)?.as_array())
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn each_manifest_names_only_our_extension_in_its_family_key() {
        let program = Path::new("/home/a/.local/share/tandem/bin/tandem");
        let chrome: Value = serde_json::from_str(&manifest(program, Family::Chromium)).unwrap();
        assert_eq!(chrome["name"], HOST);
        assert_eq!(chrome["type"], "stdio");
        assert_eq!(chrome["path"], "/home/a/.local/share/tandem/bin/tandem");
        assert_eq!(
            allowed(&chrome),
            [format!("chrome-extension://{CHROME_ID}/")]
        );
        assert!(chrome.get("allowed_extensions").is_none());
        assert!(chrome["description"].as_str().unwrap().contains(OURS));

        let firefox: Value = serde_json::from_str(&manifest(program, Family::Firefox)).unwrap();
        assert_eq!(allowed(&firefox), [FIREFOX_ID]);
        assert!(firefox.get("allowed_origins").is_none());
    }

    // Windows has no folders to look in yet, so `BROWSERS` is empty there.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_browser_is_present_only_with_its_profile_folder() {
        let home =
            std::env::temp_dir().join(format!("tandem-browser-{}", uuid::Uuid::new_v4().simple()));
        let chrome = &BROWSERS[0];
        assert!(!present(&home, chrome));
        std::fs::create_dir_all(home.join(chrome.profile)).unwrap();
        assert!(present(&home, chrome));
        assert!(manifest_path(&home, chrome).starts_with(home.join(chrome.folder)));
        let _ = std::fs::remove_dir_all(home);
    }
}
