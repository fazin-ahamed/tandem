// SPDX-License-Identifier: AGPL-3.0-only
//! The colours, in light and dark, and which of the two you asked for.

use gpui::{App, Global, Hsla, WindowAppearance, hsla, rgb};
use std::path::PathBuf;

/// You.
pub const PINK: u32 = 0xff7db4;
/// Your agent.
pub const YELLOW: u32 = 0xffd93d;
/// Both at once.
pub const ORANGE: u32 = 0xff6a2b;
/// Ink on any of the three.
pub const INK: u32 = 0x0f2a22;

pub const HEAD: &str = "Parkinsans";
pub const TEXT: &str = "Host Grotesk";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Look {
    #[default]
    Computer,
    Light,
    Dark,
}

#[derive(Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub page: Hsla,
    pub panel: Hsla,
    pub ink: Hsla,
    /// Text on a button filled with ink.
    pub on_ink: Hsla,
    pub mute: Hsla,
    pub card: Hsla,
    pub line: Hsla,
    pub thumb: Hsla,
    /// The dark card behind every chart, with its own quieter text.
    pub hero: Hsla,
    pub soft: Hsla,
    pub rule: Hsla,
    pub red: Hsla,
    pub off: Hsla,
    pub on: Hsla,
    pub rest: Hsla,
}

fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

pub fn white(alpha: f32) -> Hsla {
    hsla(0., 0., 1., alpha)
}

impl Theme {
    pub fn light() -> Theme {
        Theme {
            dark: false,
            page: c(0xf6f8f5),
            panel: c(0xffffff),
            ink: c(INK),
            on_ink: c(0xffffff),
            mute: c(0x53695f),
            card: c(0xf0f4f0),
            line: c(0xe2e9e4),
            thumb: c(0xffffff),
            hero: c(INK),
            soft: c(0xb5cbc0),
            rule: white(0.08),
            red: c(0xb3123a),
            off: c(0xc3d0c8),
            on: c(INK),
            rest: c(0xd5ded8),
        }
    }

    pub fn dark() -> Theme {
        Theme {
            dark: true,
            page: c(0x0a1a15),
            panel: c(0x10261f),
            ink: c(0xf3faf5),
            on_ink: c(0x0c1f19),
            mute: c(0xa5bdb1),
            card: c(0x17332b),
            line: c(0x1f3b32),
            thumb: c(0x2a4a40),
            hero: c(0x15312a),
            soft: c(0xb5cbc0),
            rule: white(0.08),
            red: c(0xff9db0),
            off: c(0x36564b),
            on: c(0x3fae7c),
            rest: c(0x2f4f45),
        }
    }
}

struct Chosen {
    look: Look,
    theme: Theme,
}

impl Global for Chosen {}

/// Reads the saved choice. Call once at start.
pub fn init(cx: &mut App) {
    let look = match file().and_then(|f| std::fs::read_to_string(f).ok()) {
        Some(s) if s.trim() == "light" => Look::Light,
        Some(s) if s.trim() == "dark" => Look::Dark,
        _ => Look::Computer,
    };
    apply(look, cx);
}

fn apply(look: Look, cx: &mut App) {
    let forced = match look {
        Look::Computer => None,
        Look::Light => Some(WindowAppearance::Light),
        Look::Dark => Some(WindowAppearance::Dark),
    };
    cx.set_window_appearance(forced);
    let appearance = forced.unwrap_or_else(|| cx.window_appearance());
    let theme = match appearance {
        WindowAppearance::Dark | WindowAppearance::VibrantDark => Theme::dark(),
        _ => Theme::light(),
    };
    cx.set_global(Chosen { look, theme });
    cx.refresh_windows();
}

/// The computer switched between light and dark.
pub fn follow(cx: &mut App) {
    if look(cx) == Look::Computer {
        apply(Look::Computer, cx);
    }
}

/// Changes the look and remembers it. Not being able to save only means asking again next time.
pub fn choose(look: Look, cx: &mut App) {
    apply(look, cx);
    let Some(file) = file() else { return };
    let word = match look {
        Look::Computer => "computer",
        Look::Light => "light",
        Look::Dark => "dark",
    };
    if let Some(folder) = file.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    let _ = std::fs::write(file, word);
}

pub fn look(cx: &App) -> Look {
    cx.global::<Chosen>().look
}

pub fn theme(cx: &App) -> Theme {
    cx.global::<Chosen>().theme
}

/// The app's own folder. Only its look, and on macOS and Windows its single-instance lock, are kept there.
pub fn folder() -> Option<PathBuf> {
    let set = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(windows) {
        return Some(set("APPDATA")?.join("Tandem"));
    }
    let home = std::env::home_dir()?;
    Some(if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Tandem")
    } else {
        set("XDG_CONFIG_HOME")
            .unwrap_or_else(|| home.join(".config"))
            .join("tandem")
    })
}

fn file() -> Option<PathBuf> {
    Some(folder()?.join("look"))
}
