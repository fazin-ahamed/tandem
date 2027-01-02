// SPDX-License-Identifier: AGPL-3.0-only
//! Tandem's desktop app: the main window, the small panel behind the tray icon, and the icon itself.
//!
//! `--hidden` starts only the tray icon, as at sign-in. `--widget` opens the panel. With neither, the window opens.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod chrome;
mod core;
mod days;
mod diary;
mod draw;
mod hills;
mod instance;
mod kit;
mod pages;
mod panel;
mod recorder;
mod settings;
mod theme;
mod time;
mod tray;
mod welcome;

use crate::app::Shell;
use crate::core::{Core, Event};
use crate::panel::Panel;
use crate::tray::{Icon, Said, Shown, Tray};
use futures_channel::mpsc::unbounded;
use futures_util::StreamExt;
use gpui::{
    ActivationPolicy, App, AssetSource, Bounds, Entity, Global, KeyBinding, QuitMode, SharedString,
    TitlebarOptions, WindowBackgroundAppearance, WindowBounds, WindowDecorations, WindowHandle,
    WindowKind, WindowOptions, prelude::*, px, size,
};
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    Window,
    Widget,
    Hidden,
}

impl Start {
    fn from(args: impl Iterator<Item = impl AsRef<str>>) -> Start {
        let args: Vec<_> = args.collect();
        let has = |switch| args.iter().any(|a| a.as_ref() == switch);
        if has("--widget") {
            Start::Widget
        } else if has("--hidden") {
            Start::Hidden
        } else {
            Start::Window
        }
    }

    fn switch(self) -> Option<&'static str> {
        match self {
            Start::Window => None,
            Start::Widget => Some("--widget"),
            Start::Hidden => Some("--hidden"),
        }
    }
}

macro_rules! bundled {
    ($($path:literal),* $(,)?) => {
        fn bundled(path: &str) -> Option<&'static [u8]> {
            match path {
                $($path => Some(include_bytes!(concat!("../assets/", $path))),)*
                _ => None,
            }
        }
        #[cfg(test)]
        const BUNDLED: &[&str] = &[$($path),*];
    };
}

bundled!(
    "wordmark.svg",
    "pals/you.png",
    "pals/you-asleep.png",
    "pals/agent.png",
    "pals/furry/you.png",
    "pals/furry/you-asleep.png",
    "pals/furry/agent.png",
    "icons/close.svg",
    "icons/computer.svg",
    "icons/down.svg",
    "icons/home.svg",
    "icons/leaderboard.svg",
    "icons/maximize.svg",
    "icons/minimize.svg",
    "icons/next.svg",
    "icons/pause.svg",
    "icons/play.svg",
    "icons/previous.svg",
    "icons/restore.svg",
    "icons/sessions.svg",
    "icons/settings.svg",
    "agents/amp.svg",
    "agents/antigravity.svg",
    "agents/claude-code.svg",
    "agents/codex.svg",
    "agents/cursor.svg",
    "agents/deepseek.svg",
    "agents/devin.svg",
    "agents/gemini.svg",
    "agents/github-copilot.svg",
    "agents/grok.svg",
    "agents/kimi.svg",
    "agents/omp.svg",
    "agents/opencode.svg",
    "agents/pi.svg",
    "agents/qoder.svg",
    "agents/snowflake.svg",
);

const FONTS: [&[u8]; 4] = [
    include_bytes!("../assets/fonts/Gabarito-400.ttf"),
    include_bytes!("../assets/fonts/Gabarito-500.ttf"),
    include_bytes!("../assets/fonts/Gabarito-600.ttf"),
    include_bytes!("../assets/fonts/Gabarito-700.ttf"),
];

const SETTLE: std::time::Duration = std::time::Duration::from_millis(1500);

struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(bundled(path).map(Cow::Borrowed))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

/// What outlives every window.
struct Tandem {
    core: Entity<Core>,
    shell: Option<WindowHandle<Shell>>,
    panel: Option<WindowHandle<Panel>>,
    opening: bool,
}

impl Global for Tandem {}

/// Shows the main window, opening it if it isn't.
pub fn open(cx: &mut App) {
    let state = cx.global::<Tandem>();
    if state.opening {
        return;
    }
    let (shell, core) = (state.shell, state.core.clone());
    if let Some(shell) = shell
        && shell
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    {
        return;
    }
    cx.global_mut::<Tandem>().opening = true;
    // A Mac shows Tandem in the Dock only while its window is open.
    cx.set_activation_policy(ActivationPolicy::Regular);
    let least = size(px(820.), px(560.));
    let mut shape = size(px(1240.), px(840.));
    let mut bounds = Bounds::centered(None, shape, cx);
    if let Some(display) = cx.primary_display() {
        // Smaller laptops have less room than that, and a title bar above the screen can't be reached.
        let room = display.visible_bounds();
        shape.width = shape.width.min(room.size.width - px(32.)).max(least.width);
        shape.height = shape
            .height
            .min(room.size.height - px(64.))
            .max(least.height);
        bounds = Bounds::centered_at(room.center(), shape);
    }
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(least),
        titlebar: Some(TitlebarOptions {
            title: Some("Tandem".into()),
            appears_transparent: true,
            traffic_light_position: Some(gpui::point(px(18.), px(18.))),
        }),
        app_id: Some("surf.fazin.tandem.tray".to_owned()),
        window_decorations: Some(WindowDecorations::Client),
        ..Default::default()
    };
    let opened = cx.open_window(options, |window, cx| {
        cx.new(|cx| Shell::new(core, window, cx))
    });
    cx.spawn(async move |cx| {
        let opened = opened.await;
        cx.update(|cx| {
            cx.activate(true);
            let state = cx.global_mut::<Tandem>();
            state.opening = false;
            match opened {
                Ok(shell) => state.shell = Some(shell),
                Err(error) => eprintln!("tandem: couldn't open the window: {error:#}"),
            }
        });
    })
    .detach();
}

/// Shows the panel near the tray. `low` puts it at the bottom of the screen, where the tray was pressed.
fn show_panel(low: bool, cx: &mut App) {
    let state = cx.global::<Tandem>();
    let (panel, core) = (state.panel, state.core.clone());
    if let Some(panel) = panel
        && panel
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    {
        return;
    }
    let shape = size(px(panel::WIDTH), px(panel::height(core.read(cx))));
    let mut bounds = Bounds::centered(None, shape, cx);
    if let Some(display) = cx.primary_display() {
        let screen = display.bounds();
        bounds.origin.x = screen.right() - shape.width - px(12.);
        bounds.origin.y = match low {
            true => screen.bottom() - shape.height - px(56.),
            false => screen.top() + px(40.),
        };
    }
    let options = move |kind| WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: None,
        kind,
        is_resizable: false,
        is_minimizable: false,
        app_id: Some("surf.fazin.tandem.tray".to_owned()),
        window_background: WindowBackgroundAppearance::Transparent,
        window_decorations: Some(WindowDecorations::Client),
        ..Default::default()
    };
    cx.spawn(async move |cx| {
        for kind in kinds(low) {
            let core = core.clone();
            let opening = cx.update(|cx| {
                cx.open_window(options(kind), |window, cx| {
                    cx.new(|cx| Panel::new(core, window, cx))
                })
            });
            match opening.await {
                Ok(panel) => {
                    cx.update(|cx| cx.global_mut::<Tandem>().panel = Some(panel));
                    return;
                }
                Err(error) => eprintln!("tandem: this desktop has no such panel: {error:#}"),
            }
        }
        cx.update(open);
    })
    .detach();
}

/// A panel the desktop pins to a corner, where Wayland can do that, or else a small window of its own.
fn kinds(low: bool) -> Vec<WindowKind> {
    #[cfg(target_os = "linux")]
    {
        use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
        let edge = if low { Anchor::BOTTOM } else { Anchor::TOP };
        let gap = px(10.);
        let pinned = WindowKind::LayerShell(LayerShellOptions {
            namespace: "tandem".to_owned(),
            layer: Layer::Top,
            anchor: edge | Anchor::RIGHT,
            margin: Some((gap, gap, gap, gap)),
            keyboard_interactivity: KeyboardInteractivity::OnDemand,
            ..Default::default()
        });
        vec![pinned, WindowKind::PopUp, WindowKind::Normal]
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = low;
        vec![WindowKind::PopUp]
    }
}

/// Tells the app that an update put in place to wait for this one to be gone.
const AGAIN: &str = "--again";

/// Makes way for the app that is installed now.
fn reopen(program: Option<&std::path::Path>, cx: &mut App) {
    let Some(program) = program else {
        return cx.quit();
    };
    let mut next = std::process::Command::new(program);
    next.arg(AGAIN);
    // Taking this one's place keeps it in the same session. Elsewhere the new one waits for this one's end of the
    // pipe to close.
    #[cfg(target_os = "linux")]
    let failed = Some(std::os::unix::process::CommandExt::exec(&mut next));
    #[cfg(not(target_os = "linux"))]
    let failed = match next.stdin(std::process::Stdio::piped()).spawn() {
        Ok(mut child) => {
            std::mem::forget(child.stdin.take());
            cx.quit();
            None
        }
        Err(error) => Some(error),
    };
    if let Some(error) = failed {
        let core = cx.global::<Tandem>().core.clone();
        let said = format!("Tandem is updated. Quit it and open it again ({error}).");
        core.update(cx, |core, cx| core.say(said, cx));
    }
}

/// Waits for the one before to be gone, when it asked for this one.
fn wait_for_the_last() {
    if std::env::args().any(|a| a == AGAIN) {
        if cfg!(not(target_os = "linux")) {
            let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}

fn begin(start: Start, cx: &mut App) {
    match start {
        Start::Window => open(cx),
        Start::Widget => show_panel(false, cx),
        Start::Hidden => {}
    }
}

fn heard(said: Said, cx: &mut App) {
    let core = cx.global::<Tandem>().core.clone();
    match said {
        Said::Pressed(_, y) => {
            let shown = cx.global_mut::<Tandem>().panel.take();
            let closed = shown.is_some_and(|p| p.update(cx, |_, w, _| w.remove_window()).is_ok());
            if !closed {
                let middle = cx.primary_display().map(|d| d.bounds().center().y);
                show_panel(middle.is_some_and(|m| px(y as f32) > m), cx);
            }
        }
        Said::Open => open(cx),
        Said::Panel => show_panel(false, cx),
        Said::Pause(minutes) => core.update(cx, |core, cx| core.pause(minutes, cx)),
        Said::Resume => {
            core.update(cx, |core, cx| core.resume(cx));
            if core.read(cx).holds() {
                show_panel(false, cx);
            }
        }
        Said::Quit => cx.quit(),
    }
}

/// What the tray icon shows for what the recorder last said.
fn shown(core: &Core) -> Shown {
    let Some(now) = core.now.as_ref().filter(|_| core.silent.is_none()) else {
        let tip = match core.silent {
            Some(_) => "Tandem: the recorder isn't answering",
            None => "Tandem",
        };
        return Shown {
            icon: Icon::Silent,
            tip: tip.to_owned(),
            paused: false,
        };
    };
    let paused = now.paused.is_some();
    let icon = match (&now.current, paused) {
        (_, true) => Icon::Off,
        (Some(c), _) if c.agent.is_some() => Icon::Both,
        (Some(_), _) => Icon::You,
        _ => Icon::Both,
    };
    let tip = match paused {
        true => "Tandem: paused".to_owned(),
        false => format!("Tandem: {} today", time::length(now.clock.counted())),
    };
    Shown { icon, tip, paused }
}

fn main() {
    // Asked now, because an update puts another file in this one's place.
    let program = std::env::current_exe().ok();
    wait_for_the_last();
    let start = Start::from(std::env::args().skip(1));
    let (asked, mut asks) = unbounded();
    let Some(only) = instance::claim(start, asked) else {
        return;
    };
    let app = gpui_platform::application().with_assets(Assets);
    app.on_reopen(open);
    app.run(move |cx| {
        // The tray keeps running when the windows are closed.
        cx.set_quit_mode(QuitMode::Explicit);
        cx.set_activation_policy(ActivationPolicy::Accessory);
        cx.on_window_closed(|cx, _| {
            let state = cx.global::<Tandem>();
            let shell = state.shell.map(|s| s.window_id());
            if !state.opening && !cx.windows().iter().any(|w| Some(w.window_id()) == shell) {
                cx.set_activation_policy(ActivationPolicy::Accessory);
            }
        })
        .detach();
        if let Err(error) = cx
            .text_system()
            .add_fonts(FONTS.map(Cow::Borrowed).to_vec())
        {
            eprintln!("tandem: couldn't load the fonts: {error:#}");
        }
        theme::init(cx);
        let (close, quit) = match cfg!(target_os = "macos") {
            true => ("cmd-w", "cmd-q"),
            false => ("ctrl-w", "ctrl-q"),
        };
        cx.bind_keys([
            KeyBinding::new("tab", app::NextControl, Some("Tandem")),
            KeyBinding::new("shift-tab", app::PreviousControl, Some("Tandem")),
            KeyBinding::new(close, app::CloseWindow, Some("Tandem")),
            KeyBinding::new(quit, app::Quit, None),
        ]);
        cx.on_action(|_: &app::Quit, cx| cx.quit());

        let core = cx.new(Core::new);
        cx.set_global(Tandem {
            core: core.clone(),
            shell: None,
            panel: None,
            opening: false,
        });
        cx.subscribe(&core, move |_, event, cx| match event {
            Event::Updated => reopen(program.as_deref(), cx),
            // The main window asks too, so give one that is just opening a moment to come to the front.
            Event::Asked => cx
                .spawn(async move |cx| {
                    cx.background_executor().timer(SETTLE).await;
                    cx.update(|cx| {
                        let shell = cx.global::<Tandem>().shell;
                        let looking = shell.is_some_and(|s| {
                            s.update(cx, |_, window, _| window.is_window_active())
                                .unwrap_or(false)
                        });
                        if !looking {
                            show_panel(false, cx);
                        }
                    });
                })
                .detach(),
        })
        .detach();

        let (said, mut says) = unbounded();
        cx.spawn(async move |cx| {
            // Lives as long as the app, and with it the claim to be the only one.
            let _only = only;
            while let Some(start) = asks.next().await {
                cx.update(|cx| begin(start, cx));
            }
            std::future::pending::<()>().await;
        })
        .detach();
        cx.spawn(async move |cx| {
            while let Some(said) = says.next().await {
                cx.update(|cx| heard(said, cx));
            }
        })
        .detach();

        let (changed, mut changes) = unbounded();
        let mut last = shown(core.read(cx));
        let first = last.clone();
        cx.observe(&core, move |core, cx| {
            let now = shown(core.read(cx));
            if now != last {
                last = now.clone();
                let _ = changed.unbounded_send(now);
            }
        })
        .detach();
        cx.spawn(async move |_| {
            let Some(tray) = Tray::start(first, said).await else {
                return;
            };
            while let Some(shown) = changes.next().await {
                tray.show(shown).await;
            }
        })
        .detach();
        begin(start, cx);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_two_switches_mean_anything() {
        let of = |args: &[&str]| Start::from(args.iter());
        assert_eq!(of(&[]), Start::Window);
        assert_eq!(of(&["--hidden"]), Start::Hidden);
        assert_eq!(of(&["--hidden", "--widget"]), Start::Widget);
        assert_eq!(of(&["/etc/passwd"]), Start::Window);
    }

    #[test]
    fn every_logo_a_tool_asks_for_is_bundled() {
        for source in [
            "claude",
            "codex",
            "cursor",
            "gemini",
            "opencode",
            "amp",
            "copilot",
            "grok",
            "kimi",
            "qoder",
            "devin",
            "antigravity",
            "dsh",
            "coco",
            "omp",
            "pi",
        ] {
            let logo = recorder::agent_logo(source, source).unwrap();
            assert!(BUNDLED.contains(&logo) && bundled(logo).is_some(), "{logo}");
        }
    }
}
