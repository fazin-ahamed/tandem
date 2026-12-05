// SPDX-License-Identifier: AGPL-3.0-only
//! How long since your last keyboard or mouse input. Only that number is read: no keys, positions, windows or
//! processes. The daemon keeps it in memory and stores no history of it.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long to wait before looking for an idle source again after finding none.
const RETRY: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    pub idle_ms: i64,
    /// A short idle time really means recent input. When false, only a long idle time can be believed: an app
    /// holding the screen awake, or a monitor that has not yet seen you type, can make you look active.
    pub proves_input: bool,
}

impl Reading {
    /// Whether this reading proves input at most `within_ms` ago. The window is inclusive, and a
    /// negative idle time (a clock or source glitch) never counts as recent input.
    pub fn recent(&self, within_ms: i64) -> bool {
        self.proves_input && (0..=within_ms).contains(&self.idle_ms)
    }
}

#[derive(Default)]
pub struct Monitor(Mutex<State>);

#[derive(Default)]
struct State {
    source: Option<platform::Source>,
    failed: Option<(Instant, String)>,
}

impl Monitor {
    /// The reading now, with the name of where it came from, or why there is none.
    pub fn read(&self) -> Result<(Reading, &'static str), String> {
        let mut state = self.0.lock().unwrap_or_else(|p| p.into_inner());
        if state.source.is_none() {
            if let Some((at, why)) = &state.failed {
                if at.elapsed() < RETRY {
                    return Err(why.clone());
                }
            }
            match platform::Source::open() {
                Ok(source) => state.source = Some(source),
                Err(why) => {
                    state.failed = Some((Instant::now(), why.clone()));
                    return Err(why);
                }
            }
        }
        let source = state.source.as_mut().expect("just opened");
        match source.read() {
            Ok(reading) => Ok((reading, source.name())),
            Err(why) => {
                state.source = None;
                state.failed = Some((Instant::now(), why.clone()));
                Err(why)
            }
        }
    }
}

/// The daemon's full reading, including whether it proves input. A short-lived process can't measure this itself.
pub fn ask_daemon_reading(port: u16, key: &str) -> Option<Reading> {
    let address = ([127, 0, 0, 1], port).into();
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_millis(100)).ok()?;
    stream
        .set_read_timeout(Some(Duration::from_millis(400)))
        .ok()?;
    stream
        .set_write_timeout(Some(Duration::from_millis(100)))
        .ok()?;
    let request = format!(
        "GET /admin/idle HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {key}\r\n\
         Connection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).ok()?;
    let mut answer = String::new();
    stream.take(4096).read_to_string(&mut answer).ok()?;
    if !answer.starts_with("HTTP/1.1 200") {
        return None;
    }
    let body = answer.split_once("\r\n\r\n")?.1;
    let value = serde_json::from_str::<serde_json::Value>(body).ok()?;
    Some(Reading {
        idle_ms: value["idle_ms"].as_i64()?,
        proves_input: value["proves_input"].as_bool() == Some(true),
    })
}

#[cfg(windows)]
mod platform {
    use super::Reading;

    #[repr(C)]
    struct LastInput {
        size: u32,
        tick: u32,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetLastInputInfo(info: *mut LastInput) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetTickCount() -> u32;
    }

    pub struct Source;

    impl Source {
        pub fn open() -> Result<Self, String> {
            Ok(Source)
        }

        pub fn name(&self) -> &'static str {
            "Windows"
        }

        pub fn read(&mut self) -> Result<Reading, String> {
            let mut info = LastInput { size: 8, tick: 0 };
            // SAFETY: `info` is a LASTINPUTINFO with its size set, valid for the whole call.
            if unsafe { GetLastInputInfo(&mut info) } == 0 {
                return Err("Windows input time is unavailable".into());
            }
            // SAFETY: takes nothing and only reads the tick counter, which wraps like `info.tick`.
            let idle = unsafe { GetTickCount() }.wrapping_sub(info.tick);
            Ok(Reading {
                idle_ms: i64::from(idle),
                proves_input: true,
            })
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::Reading;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceSecondsSinceLastEventType(state: i32, event_type: u32) -> f64;
    }

    pub struct Source;

    impl Source {
        pub fn open() -> Result<Self, String> {
            Ok(Source)
        }

        pub fn name(&self) -> &'static str {
            "macOS"
        }

        pub fn read(&mut self) -> Result<Reading, String> {
            // The combined session state, for any input event. Needs no permission.
            // SAFETY: takes two plain numbers and returns one.
            let seconds = unsafe { CGEventSourceSecondsSinceLastEventType(0, u32::MAX) };
            if !seconds.is_finite() || seconds < 0.0 {
                return Err("macOS input time is unavailable".into());
            }
            Ok(Reading {
                idle_ms: (seconds * 1000.0) as i64,
                proves_input: true,
            })
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod platform {
    use super::Reading;
    use x11rb::connection::Connection as _;
    use x11rb::protocol::screensaver::ConnectionExt as _;

    pub enum Source {
        Wayland(wayland::Idle),
        /// GNOME's Wayland session lacks the idle protocol, so it is asked over D-Bus.
        Gnome,
        X11 {
            connection: Box<x11rb::rust_connection::RustConnection>,
            root: u32,
        },
    }

    fn set(name: &str) -> bool {
        std::env::var_os(name).is_some_and(|v| !v.is_empty())
    }

    impl Source {
        pub fn open() -> Result<Self, String> {
            // Under Wayland, X11 only sees input to X11 windows, so it is never used as a fallback there.
            if set("WAYLAND_DISPLAY") {
                return match wayland::Idle::open() {
                    Ok(idle) => Ok(Source::Wayland(idle)),
                    Err(why) => gnome().map(|_| Source::Gnome).map_err(|_| why),
                };
            }
            if !set("DISPLAY") {
                return Err("there is no desktop session here".into());
            }
            let (connection, screen) =
                x11rb::connect(None).map_err(|e| format!("X11 is unavailable: {e}"))?;
            let root = connection.setup().roots[screen].root;
            let mut source = Source::X11 {
                connection: Box::new(connection),
                root,
            };
            source.read()?;
            Ok(source)
        }

        pub fn name(&self) -> &'static str {
            match self {
                Source::Wayland(idle) if idle.input_only => "Wayland",
                Source::Wayland(_) => "Wayland, older protocol",
                Source::Gnome => "GNOME",
                Source::X11 { .. } => "X11",
            }
        }

        pub fn read(&mut self) -> Result<Reading, String> {
            let measured = |idle_ms| Reading {
                idle_ms,
                proves_input: true,
            };
            match self {
                Source::Wayland(idle) => idle.read(),
                Source::Gnome => gnome().map(measured),
                Source::X11 { connection, root } => connection
                    .screensaver_query_info(*root)
                    .map_err(|e| e.to_string())
                    .and_then(|c| c.reply().map_err(|e| e.to_string()))
                    .map(|info| measured(i64::from(info.ms_since_user_input)))
                    .map_err(|e| format!("the X11 screen saver extension is unavailable: {e}")),
            }
        }
    }

    fn gnome() -> Result<i64, String> {
        let unavailable = || "GNOME's idle time is unavailable".to_owned();
        let done = std::process::Command::new("gdbus")
            .args(["call", "--session", "--timeout", "1"])
            .args(["--dest", "org.gnome.Mutter.IdleMonitor"])
            .args(["--object-path", "/org/gnome/Mutter/IdleMonitor/Core"])
            .args(["--method", "org.gnome.Mutter.IdleMonitor.GetIdletime"])
            .output()
            .map_err(|_| unavailable())?;
        let text = String::from_utf8_lossy(&done.stdout);
        // The answer looks like `(uint64 1234,)`.
        text.trim()
            .strip_prefix("(uint64 ")
            .and_then(|t| t.strip_suffix(",)"))
            .and_then(|t| t.parse().ok())
            .filter(|_| done.status.success())
            .ok_or_else(unavailable)
    }

    mod wayland {
        use super::Reading;
        use std::sync::{Arc, Mutex};
        use std::time::SystemTime;
        use wayland_client::globals::{GlobalListContents, registry_queue_init};
        use wayland_client::protocol::{wl_registry, wl_seat};
        use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, delegate_noop};
        use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notification_v1::{
            Event, ExtIdleNotificationV1,
        };
        use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notifier_v1::ExtIdleNotifierV1;

        /// The compositor tells us when input has stopped for this long, and when it starts again.
        const AFTER_MS: u32 = 1_000;

        #[derive(Default)]
        struct Seen {
            /// Wall-clock time, which keeps counting while the computer sleeps. Time asleep is time without input.
            idle_since: Option<SystemTime>,
            /// Input has come back at least once, so the transitions are being reported.
            resumed: bool,
            closed: bool,
        }

        pub struct Idle {
            seen: Arc<Mutex<Seen>>,
            pub input_only: bool,
        }

        struct Listener(Arc<Mutex<Seen>>);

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

        delegate_noop!(Listener: ignore wl_seat::WlSeat);
        delegate_noop!(Listener: ExtIdleNotifierV1);

        impl Dispatch<ExtIdleNotificationV1, ()> for Listener {
            fn event(
                listener: &mut Self,
                _: &ExtIdleNotificationV1,
                event: Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                let mut seen = listener.0.lock().unwrap_or_else(|p| p.into_inner());
                match event {
                    Event::Idled => seen.idle_since = Some(SystemTime::now()),
                    Event::Resumed => {
                        seen.idle_since = None;
                        seen.resumed = true;
                    }
                    _ => {}
                }
            }
        }

        impl Idle {
            pub fn open() -> Result<Self, String> {
                let unavailable =
                    |e: &dyn std::fmt::Display| format!("Wayland is unavailable: {e}");
                let connection = Connection::connect_to_env().map_err(|e| unavailable(&e))?;
                let (globals, mut queue) =
                    registry_queue_init::<Listener>(&connection).map_err(|e| unavailable(&e))?;
                let handle = queue.handle();
                let seat: wl_seat::WlSeat = globals
                    .bind(&handle, 1..=1, ())
                    .map_err(|e| unavailable(&e))?;
                let notifier: ExtIdleNotifierV1 = globals
                    .bind(&handle, 1..=2, ())
                    .map_err(|_| "this Wayland compositor doesn't report idle time".to_owned())?;
                // Version 2 watches input itself. Version 1 goes quiet while an app keeps the screen awake.
                let input_only = notifier.version() >= 2;
                if input_only {
                    notifier.get_input_idle_notification(AFTER_MS, &seat, &handle, ());
                } else {
                    notifier.get_idle_notification(AFTER_MS, &seat, &handle, ());
                }
                let seen = Arc::new(Mutex::new(Seen::default()));
                let mut listener = Listener(seen.clone());
                queue
                    .roundtrip(&mut listener)
                    .map_err(|e| unavailable(&e))?;
                std::thread::spawn(move || {
                    while queue.blocking_dispatch(&mut listener).is_ok() {}
                    listener.0.lock().unwrap_or_else(|p| p.into_inner()).closed = true;
                });
                Ok(Idle { seen, input_only })
            }

            pub fn read(&self) -> Result<Reading, String> {
                let seen = self.seen.lock().unwrap_or_else(|p| p.into_inner());
                if seen.closed {
                    return Err("the Wayland connection closed".into());
                }
                // Never more than the true idle time: it counts from when this monitor noticed.
                let (idle_ms, clock_ok) = match seen.idle_since.map(|since| since.elapsed()) {
                    None => (0, true),
                    Some(Ok(passed)) => (passed.as_millis() as i64 + i64::from(AFTER_MS), true),
                    // The clock was set back, so the length is unknown.
                    Some(Err(_)) => (i64::from(AFTER_MS), false),
                };
                Ok(Reading {
                    idle_ms,
                    proves_input: self.input_only && seen.resumed && clock_ok,
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Reading;

    /// 30 s presence window, 5 s interruption window, 2 s scroll window: the same reading can be
    /// recent for one and stale for another, so the caller chooses its window.
    const PRESENT_MS: i64 = 30_000;
    const INTERRUPT_MS: i64 = 5_000;
    const SCROLL_MS: i64 = 2_000;

    fn reading(idle_ms: i64, proves_input: bool) -> Reading {
        Reading {
            idle_ms,
            proves_input,
        }
    }

    #[test]
    fn input_just_now_is_recent_for_every_window() {
        let now = reading(0, true);
        assert!(now.recent(PRESENT_MS));
        assert!(now.recent(INTERRUPT_MS));
        assert!(now.recent(SCROLL_MS));
    }

    #[test]
    fn window_boundaries_are_inclusive() {
        // Exactly at the edge still proves presence; one millisecond past it does not.
        assert!(reading(PRESENT_MS, true).recent(PRESENT_MS));
        assert!(!reading(PRESENT_MS + 1, true).recent(PRESENT_MS));
        assert!(reading(INTERRUPT_MS, true).recent(INTERRUPT_MS));
        assert!(!reading(INTERRUPT_MS + 1, true).recent(INTERRUPT_MS));
        assert!(reading(SCROLL_MS, true).recent(SCROLL_MS));
        assert!(!reading(SCROLL_MS + 1, true).recent(SCROLL_MS));
    }

    #[test]
    fn a_reading_between_windows_proves_presence_but_not_an_interruption() {
        // 10 s ago: inside the 30 s presence window, outside the 5 s interruption window.
        let ten_seconds = reading(10_000, true);
        assert!(ten_seconds.recent(PRESENT_MS));
        assert!(!ten_seconds.recent(INTERRUPT_MS));
        assert!(!ten_seconds.recent(SCROLL_MS));
    }

    #[test]
    fn unproven_and_bogus_readings_are_never_recent() {
        // A source that cannot prove input (Wayland v1, a monitor that has not seen input yet)
        // never shows recent input, however small the idle time looks.
        assert!(!reading(0, false).recent(PRESENT_MS));
        assert!(!reading(0, false).recent(INTERRUPT_MS));
        // Idle times past the 60 s prompt threshold are recent for no window.
        assert!(!reading(60_001, true).recent(PRESENT_MS));
        // A negative idle time is a glitch, not input in the future.
        assert!(!reading(-1, true).recent(PRESENT_MS));
        assert!(!reading(-1, true).recent(INTERRUPT_MS));
    }
}
