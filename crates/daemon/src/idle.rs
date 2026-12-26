// SPDX-License-Identifier: AGPL-3.0-only
//! How long since your last keyboard or mouse input. Only that number is read: no keys, positions, windows or
//! processes. The daemon reads it every second and remembers, in memory only, which of the last fifteen minutes'
//! seconds had input (see [`crate::composing`]).

use crate::composing::{Lately, REMEMBERED_SECS, Report, Seconds, Stay};
use crate::front::Front;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

/// How long to wait before looking for an idle source again after finding none.
const RETRY: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    pub idle_ms: i64,
    /// A short idle time really means recent input. When false, only a long idle time can be believed: an app
    /// holding the screen awake, or a monitor that has not yet seen you type, can make you look active.
    pub proves_input: bool,
    /// The seconds before this one, once the daemon has watched some. None when input can't be proven.
    pub lately: Option<Lately>,
}

impl Reading {
    /// Whether this reading proves input at most `within_ms` ago. The window is inclusive, and a
    /// negative idle time (a clock or source glitch) never counts as recent input.
    pub fn recent(&self, within_ms: i64) -> bool {
        self.proves_input && (0..=within_ms).contains(&self.idle_ms)
    }
}

#[derive(Default)]
pub struct Monitor {
    state: Mutex<State>,
    seconds: Mutex<Option<Seconds>>,
}

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(|p| p.into_inner())
}

#[derive(Default)]
struct State {
    source: Option<platform::Source>,
    failed: Option<(Instant, String)>,
}

impl Monitor {
    /// Looks once a second, for as long as anyone else holds the monitor. While `windows` says so, input counts only
    /// with a terminal, an editor or an agent's app in front, and `report` hears what it adds up to.
    pub fn watch(
        self: &Arc<Self>,
        mut windows: impl FnMut() -> bool + Send + 'static,
        mut report: impl FnMut(Report) + Send + 'static,
        mut private: impl FnMut(Option<bool>) + Send + 'static,
    ) {
        let monitor = Arc::downgrade(self);
        std::thread::spawn(move || {
            let mut last = SystemTime::now();
            let (mut front, mut stay) = (None::<Front>, Stay::default());
            let mut ask_at = Instant::now();
            loop {
                std::thread::sleep(Duration::from_secs(1));
                let Some(monitor) = monitor.upgrade() else {
                    return;
                };
                // GNOME is asked through a program, which is too much to start every second.
                if held(&monitor.state)
                    .source
                    .as_ref()
                    .is_some_and(|s| s.name() == "GNOME")
                {
                    continue;
                }
                let now = SystemTime::now();
                // Time asleep, or a clock set forward, is time without input.
                let delta = now.duration_since(last).ok();
                let broken = delta.is_none_or(|d| !(750..1750).contains(&d.as_millis()));
                let passed = delta.map_or(1, |d| d.as_secs().max(1));
                last = now;
                if Instant::now() >= ask_at {
                    ask_at = Instant::now() + RETRY;
                    if !windows() {
                        front = None;
                    } else if front.is_none() {
                        front = Front::open().ok();
                    }
                }
                let input = monitor
                    .now()
                    .ok()
                    .filter(|(reading, _)| reading.proves_input)
                    .map(|(reading, _)| reading.recent(999));
                let work = front.as_mut().map(Front::works);
                if let Some(Err(_)) = work {
                    front = None;
                }
                if (broken || input.is_none() || !matches!(work, Some(Ok(_))))
                    && let Some(found) = stay.interrupt()
                {
                    report(found);
                }
                if broken {
                    monitor.note(None, 1);
                }
                monitor.note(
                    input.map(|input| input && !matches!(work, Some(Ok(false)))),
                    passed,
                );
                // Independent of window_check. Private samples never filter normal prompt timing.
                private(input);
                if let (Some(input), Some(Ok(work))) = (input, work) {
                    let second = now
                        .duration_since(SystemTime::UNIX_EPOCH)
                        .map_or(0, |d| d.as_secs() as i64);
                    // A key held down isn't somebody there.
                    let down = held(&monitor.seconds).as_ref().is_some_and(Seconds::held);
                    for found in stay.step(second - 1, work.then_some(input && !down)) {
                        report(found);
                    }
                }
            }
        });
    }

    /// Remembers whether the last second had input, or that nothing can say. `passed` is how long ago the one before
    /// it was noted.
    fn note(&self, input: Option<bool>, passed: u64) {
        let mut seconds = held(&self.seconds);
        match input {
            Some(input) => {
                let seconds = seconds.get_or_insert_default();
                for _ in 1..passed.min(REMEMBERED_SECS as u64) {
                    seconds.push(false);
                }
                seconds.push(input);
            }
            None => *seconds = None,
        }
    }

    /// The reading now, with the name of where it came from, or why there is none.
    pub fn read(&self) -> Result<(Reading, &'static str), String> {
        let (mut reading, source) = self.now()?;
        reading.lately = held(&self.seconds).as_ref().and_then(Seconds::lately);
        Ok((reading, source))
    }

    fn now(&self) -> Result<(Reading, &'static str), String> {
        let mut state = held(&self.state);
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
pub fn ask_daemon_reading(port: u16, key: &str, pane: Option<&str>) -> Option<Reading> {
    let address = ([127, 0, 0, 1], port).into();
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_millis(100)).ok()?;
    stream
        .set_read_timeout(Some(Duration::from_millis(400)))
        .ok()?;
    stream
        .set_write_timeout(Some(Duration::from_millis(100)))
        .ok()?;
    let method = if pane.is_some() { "POST" } else { "GET" };
    let extra = pane.map_or_else(String::new, |id| {
        format!("{}: {id}\r\n", crate::tmux::HEADER)
    });
    let request = format!(
        "{method} /admin/idle HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {key}\r\n\
         {extra}Connection: close\r\n\r\n"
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
        lately: serde_json::from_value(value["lately"].clone()).ok(),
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
                lately: None,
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
                lately: None,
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
                lately: None,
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
                    lately: None,
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 30 s presence window, 5 s interruption window, 2 s scroll window: the same reading can be
    /// recent for one and stale for another, so the caller chooses its window.
    const PRESENT_MS: i64 = 30_000;
    const INTERRUPT_MS: i64 = 5_000;
    const SCROLL_MS: i64 = 2_000;

    fn reading(idle_ms: i64, proves_input: bool) -> Reading {
        Reading {
            idle_ms,
            proves_input,
            lately: None,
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

    #[test]
    fn the_last_seconds_are_remembered_only_while_input_is_proven() {
        let monitor = Monitor::default();
        let lately = || held(&monitor.seconds).as_ref().and_then(Seconds::lately);
        for _ in 0..30 {
            monitor.note(Some(true), 1);
        }
        assert_eq!(lately(), None, "too soon to say");
        for _ in 0..30 {
            monitor.note(Some(true), 1);
        }
        assert_eq!(
            lately(),
            Some(Lately {
                typing: 60,
                present: 60,
                held: false,
                engaged: 0,
            })
        );
        // The computer slept, and you are back.
        monitor.note(Some(true), 3_600);
        assert_eq!(
            lately(),
            Some(Lately {
                typing: 0,
                present: 1,
                held: false,
                engaged: 0,
            })
        );
        monitor.note(None, 1);
        assert_eq!(lately(), None);
    }
}
