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

pub const FONT: &str = "Gabarito";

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
    /// The two characters as a red panda and a square with arms and legs, and time as hills.
    pub furry: bool,
    pub page: Hsla,
    pub panel: Hsla,
    pub ink: Hsla,
    /// Text on a button filled with ink.
    pub on_ink: Hsla,
    pub mute: Hsla,
    pub card: Hsla,
    pub line: Hsla,
    pub thumb: Hsla,
    pub red: Hsla,
    pub off: Hsla,
    pub on: Hsla,
    pub rest: Hsla,
    pub good: Hsla,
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
            furry: false,
            page: c(0xfff9ec),
            panel: c(0xffffff),
            ink: c(INK),
            on_ink: c(0xffffff),
            mute: c(0x566459),
            card: c(0xf6ecd6),
            line: c(0xeadfc6),
            thumb: c(0xffffff),
            red: c(0xb3123a),
            off: c(0xd9ceb4),
            on: c(INK),
            rest: c(0xe3d7ba),
            good: c(0x1c8a57),
        }
    }

    pub fn dark() -> Theme {
        Theme {
            dark: true,
            furry: false,
            page: c(0x0c1f19),
            panel: c(0x132b23),
            ink: c(0xf3faf5),
            on_ink: c(0x0c1f19),
            mute: c(0xa5bdb1),
            card: c(0x17332b),
            line: c(0x1f3b32),
            thumb: c(0x2a4a40),
            red: c(0xff9db0),
            off: c(0x36564b),
            on: c(0x3fae7c),
            rest: c(0x2f4f45),
            good: c(0x5fd39a),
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
    let saved = file().and_then(|f| std::fs::read_to_string(f).ok());
    let (look, furry) = read(saved.as_deref().unwrap_or_default());
    apply(look, furry, cx);
}

/// What the file says: the look, and "furry" after it in furry mode.
fn read(saved: &str) -> (Look, bool) {
    let mut words = saved.split_whitespace();
    let look = match words.next() {
        Some("light") => Look::Light,
        Some("dark") => Look::Dark,
        _ => Look::Computer,
    };
    (look, words.next() == Some("furry"))
}

fn apply(look: Look, furry: bool, cx: &mut App) {
    let forced = match look {
        Look::Computer => None,
        Look::Light => Some(WindowAppearance::Light),
        Look::Dark => Some(WindowAppearance::Dark),
    };
    cx.set_window_appearance(forced);
    let appearance = forced.unwrap_or_else(|| cx.window_appearance());
    let mut theme = match appearance {
        WindowAppearance::Dark | WindowAppearance::VibrantDark => Theme::dark(),
        _ => Theme::light(),
    };
    theme.furry = furry;
    cx.set_global(Chosen { look, theme });
    cx.refresh_windows();
}

/// The computer switched between light and dark.
pub fn follow(cx: &mut App) {
    if look(cx) == Look::Computer {
        apply(Look::Computer, theme(cx).furry, cx);
    }
}

/// Changes the look or furry mode, and remembers both. Not being able to save only means asking again next time.
pub fn choose(look: Look, furry: bool, cx: &mut App) {
    apply(look, furry, cx);
    let Some(file) = file() else { return };
    let word = match look {
        Look::Computer => "computer",
        Look::Light => "light",
        Look::Dark => "dark",
    };
    if let Some(folder) = file.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    let _ = std::fs::write(file, format!("{word}{}", if furry { " furry" } else { "" }));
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

#[cfg(test)]
mod tests {
    use super::{Look, read};

    #[test]
    fn the_saved_look_may_be_furry() {
        assert_eq!(read(""), (Look::Computer, false));
        assert_eq!(read("dark\n"), (Look::Dark, false));
        assert_eq!(read("light furry"), (Look::Light, true));
        assert_eq!(read("computer furry"), (Look::Computer, true));
    }
}
