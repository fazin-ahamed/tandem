// SPDX-License-Identifier: AGPL-3.0-only
//! Whether the window in front is a terminal, an editor or an agent's app. Off until you run `tandem windows on`.
//! Classify the app locally and drop its name. The recorder only asks for a boolean.
//! The opt-in coverage example can also show the category. Titles are never requested.

/// The last part of an app's name, such as `ghostty` in `com.mitchellh.ghostty`.
const TERMINALS: &[&str] = &[
    "alacritty",
    "blackbox",
    "console",
    "cosmicterm",
    "deepin-terminal",
    "foot",
    "footclient",
    "ghostty",
    "gnome-terminal",
    "gnome-terminal-server",
    "guake",
    "hyper",
    "kitty",
    "konsole",
    "lxterminal",
    "ptyxis",
    "qterminal",
    "rio",
    "rxvt",
    "st",
    "st-256color",
    "tabby",
    "terminator",
    "terminology",
    "tilix",
    "urxvt",
    "warp",
    "waveterm",
    "wezterm",
    "xfce4-terminal",
    "xterm",
    "yakuake",
];
const AGENTS: &[&str] = &["claude", "codex", "opencode", "t3code"];
const EDITORS: &[&str] = &[
    "antigravity",
    "code",
    "code-insiders",
    "code-oss",
    "codium",
    "cursor",
    "emacs",
    "gedit",
    "gnome-text-editor",
    "gvim",
    "helix",
    "kate",
    "kiro",
    "neovide",
    "nvim-qt",
    "positron",
    "pulsar",
    "sublime_text",
    "texteditor",
    "trae",
    "vscodium",
    "windsurf",
    "zed",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Editor,
    Terminal,
    Agent,
}

fn classify(app: &str) -> Option<Surface> {
    let app = app.to_ascii_lowercase();
    let name = app.rsplit('.').next().unwrap_or(&app);
    if TERMINALS.contains(&name) {
        Some(Surface::Terminal)
    } else if AGENTS.contains(&name) {
        Some(Surface::Agent)
    } else if EDITORS.contains(&name) || app.starts_with("jetbrains-") {
        Some(Surface::Editor)
    } else {
        None
    }
}

pub struct Front(platform::Source);

impl Front {
    pub fn open() -> Result<Self, String> {
        platform::Source::open().map(Front)
    }

    /// Exact application match. An interruption between two samples changes the token.
    pub fn t3_focus(&self) -> Result<Option<uuid::Uuid>, String> {
        #[cfg(all(unix, not(target_os = "macos")))]
        if let platform::Source::Wayland(windows) = &self.0 {
            return windows.t3_focus();
        }
        Err("T3 desktop monitoring needs Wayland foreground reports".into())
    }

    pub fn works(&mut self) -> Result<bool, String> {
        Ok(self.surface()?.is_some())
    }

    pub fn surface(&mut self) -> Result<Option<Surface>, String> {
        Ok(self.0.app()?.as_deref().and_then(classify))
    }
}

#[cfg(not(all(unix, not(target_os = "macos"))))]
mod platform {
    pub struct Source;

    impl Source {
        pub fn open() -> Result<Self, String> {
            Err("windows aren't read on this system yet".into())
        }

        pub fn app(&mut self) -> Result<Option<String>, String> {
            Self::open().map(|_| None)
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod platform {
    use x11rb::connection::Connection as _;
    use x11rb::protocol::xproto::{Atom, AtomEnum, ConnectionExt as _};

    pub enum Source {
        Wayland(wayland::Windows),
        X11 {
            connection: Box<x11rb::rust_connection::RustConnection>,
            root: u32,
            active: Atom,
        },
    }

    impl Source {
        pub fn open() -> Result<Self, String> {
            if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty()) {
                return wayland::Windows::open().map(Source::Wayland);
            }
            let unavailable = |e: &dyn std::fmt::Display| format!("X11 is unavailable: {e}");
            let (connection, screen) = x11rb::connect(None).map_err(|e| unavailable(&e))?;
            let root = connection.setup().roots[screen].root;
            let active = connection
                .intern_atom(false, b"_NET_ACTIVE_WINDOW")
                .map_err(|e| unavailable(&e))?
                .reply()
                .map_err(|e| unavailable(&e))?
                .atom;
            Ok(Source::X11 {
                connection: Box::new(connection),
                root,
                active,
            })
        }

        /// The app that owns the window in front, or None when there is no such window.
        pub fn app(&mut self) -> Result<Option<String>, String> {
            match self {
                Source::Wayland(windows) => windows.app(),
                Source::X11 {
                    connection,
                    root,
                    active,
                } => {
                    let property = |window: u32, name: Atom, kind: AtomEnum| {
                        connection
                            .get_property(false, window, name, kind, 0, 256)
                            .map_err(|e| e.to_string())?
                            .reply()
                            .map_err(|e| e.to_string())
                    };
                    let front = property(*root, *active, AtomEnum::WINDOW)?;
                    let Some(window) = front
                        .value32()
                        .and_then(|mut v| v.next())
                        .filter(|w| *w != 0)
                    else {
                        return Ok(None);
                    };
                    // The window can close between the two questions.
                    let Ok(class) = property(window, AtomEnum::WM_CLASS.into(), AtomEnum::STRING)
                    else {
                        return Ok(None);
                    };
                    // Two names ending in zeros: the program's, then its class.
                    Ok(class
                        .value
                        .split(|b| *b == 0)
                        .nth(1)
                        .map(|name| String::from_utf8_lossy(name).into_owned()))
                }
            }
        }
    }

    mod wayland {
        use std::collections::HashMap;
        use std::sync::{Arc, Mutex};
        use wayland_client::backend::ObjectId;
        use wayland_client::globals::{GlobalListContents, registry_queue_init};
        use wayland_client::protocol::wl_registry;
        use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, event_created_child};
        use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_handle_v1::{
            Event as Change, State, ZwlrForeignToplevelHandleV1,
        };
        use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_manager_v1::{
            EVT_TOPLEVEL_OPCODE, Event, ZwlrForeignToplevelManagerV1,
        };

        #[derive(Default)]
        struct Seen {
            /// Each window's app, and whether it is in front.
            windows: HashMap<ObjectId, (String, bool)>,
            focus: uuid::Uuid,
            closed: bool,
        }

        pub struct Windows {
            seen: Arc<Mutex<Seen>>,
            connection: Connection,
            manager: ZwlrForeignToplevelManagerV1,
        }

        /// Turning the check off ends the desktop's reports and the thread that hears them.
        impl Drop for Windows {
            fn drop(&mut self) {
                self.seen.lock().unwrap_or_else(|p| p.into_inner()).closed = true;
                self.manager.stop();
                let _ = self.connection.flush();
            }
        }

        struct Listener(Arc<Mutex<Seen>>);

        impl Listener {
            fn seen(&self) -> std::sync::MutexGuard<'_, Seen> {
                self.0.lock().unwrap_or_else(|p| p.into_inner())
            }
        }

        impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Listener {
            fn event(
                _: &mut Self,
                _: &wl_registry::WlRegistry,
                _: wl_registry::Event,
                _: &GlobalListContents,
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }

        impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for Listener {
            fn event(
                listener: &mut Self,
                _: &ZwlrForeignToplevelManagerV1,
                event: Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                if let Event::Finished = event {
                    listener.seen().closed = true;
                }
            }

            event_created_child!(Listener, ZwlrForeignToplevelManagerV1, [
                EVT_TOPLEVEL_OPCODE => (ZwlrForeignToplevelHandleV1, ()),
            ]);
        }

        impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for Listener {
            fn event(
                listener: &mut Self,
                window: &ZwlrForeignToplevelHandleV1,
                change: Change,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                let mut seen = listener.seen();
                match change {
                    Change::AppId { app_id } => {
                        let entry = seen.windows.entry(window.id()).or_default();
                        if entry.0 != app_id && entry.1 {
                            seen.focus = uuid::Uuid::new_v4();
                        }
                        seen.windows.entry(window.id()).or_default().0 = app_id;
                    }
                    // A list of native-endian numbers. The title arrives here too, and is never looked at.
                    Change::State { state } => {
                        let front = state
                            .chunks_exact(4)
                            .any(|n| n == (State::Activated as u32).to_ne_bytes());
                        let entry = seen.windows.entry(window.id()).or_default();
                        if entry.1 != front {
                            entry.1 = front;
                            seen.focus = uuid::Uuid::new_v4();
                        }
                    }
                    Change::Closed => {
                        if seen
                            .windows
                            .remove(&window.id())
                            .is_some_and(|(_, active)| active)
                        {
                            seen.focus = uuid::Uuid::new_v4();
                        }
                        window.destroy();
                    }
                    _ => {}
                }
            }
        }

        impl Windows {
            pub fn open() -> Result<Self, String> {
                let unavailable =
                    |e: &dyn std::fmt::Display| format!("Wayland is unavailable: {e}");
                let connection = Connection::connect_to_env().map_err(|e| unavailable(&e))?;
                let (globals, mut queue) =
                    registry_queue_init::<Listener>(&connection).map_err(|e| unavailable(&e))?;
                let manager: ZwlrForeignToplevelManagerV1 = globals
                    .bind(&queue.handle(), 1..=3, ())
                    .map_err(|_| "this desktop doesn't say which window is in front".to_owned())?;
                let seen = Arc::new(Mutex::new(Seen::default()));
                let mut listener = Listener(seen.clone());
                // Once for the windows, once more for what each one is.
                for _ in 0..2 {
                    queue
                        .roundtrip(&mut listener)
                        .map_err(|e| unavailable(&e))?;
                }
                std::thread::spawn(move || {
                    while !listener.seen().closed && queue.blocking_dispatch(&mut listener).is_ok()
                    {
                    }
                    listener.seen().closed = true;
                });
                Ok(Windows {
                    seen,
                    connection,
                    manager,
                })
            }

            pub fn t3_focus(&self) -> Result<Option<uuid::Uuid>, String> {
                let seen = self.seen.lock().unwrap_or_else(|p| p.into_inner());
                if seen.closed {
                    return Err("Wayland disconnected".into());
                }
                let mut active = seen.windows.values().filter(|(_, active)| *active);
                Ok((active
                    .next()
                    .is_some_and(|(id, _)| id == "com.t3tools.T3Code")
                    && active.next().is_none())
                .then_some(seen.focus))
            }

            pub fn app(&self) -> Result<Option<String>, String> {
                let seen = self.seen.lock().unwrap_or_else(|p| p.into_inner());
                if seen.closed {
                    return Err("the Wayland connection closed".into());
                }
                Ok(seen
                    .windows
                    .values()
                    .find(|(_, front)| *front)
                    .map(|(app, _)| app.clone()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Surface, classify};

    #[test]
    fn classes_are_not_project_or_input_evidence() {
        assert_eq!(classify("org.example.T3Code"), Some(Surface::Agent));
        assert_eq!(classify("org.example.Ghostty"), Some(Surface::Terminal));
        assert_eq!(classify("jetbrains-idea"), Some(Surface::Editor));
        assert_eq!(classify("code.private"), None);
    }

    #[test]
    fn only_places_you_work_in_are_work() {
        for app in [
            "com.mitchellh.ghostty",
            "Alacritty",
            "code",
            "Cursor",
            "dev.zed.Zed",
            "jetbrains-rustrover",
            "org.gnome.Console",
        ] {
            assert!(classify(app).is_some(), "{app}");
        }
        for app in [
            "firefox",
            "discord",
            "org.mozilla.Thunderbird",
            "steam",
            "",
            "codeblocks-game",
        ] {
            assert!(classify(app).is_none(), "{app}");
        }
    }
}
