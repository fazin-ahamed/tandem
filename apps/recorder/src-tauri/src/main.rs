// SPDX-License-Identifier: AGPL-3.0-only
//! Tandem's tray widget. It shows what `tandem widget` reports, and pauses and resumes through the `tandem` command,
//! so the recorder stays the only program that touches its journal.
//!
//! When the recorder holds work done while paused, the panel opens by itself and asks whether to add it. Started
//! with `--hidden`, as at login, it waits in the tray.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
mod instance;
#[cfg(target_os = "linux")]
mod popover;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::window::Color;
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, Rect, Theme, WebviewWindow, WindowEvent,
};

const EVERY: Duration = Duration::from_secs(5);
/// The pages' own ground, so no window flashes white before it draws.
const GROUND: Color = Color(0x13, 0x13, 0x13, 0xff);
/// Held work this long or more is worth asking about.
const ASK_FROM_MS: i64 = 2 * 60_000;
/// After "keep paused", ask again only once this much more has been held.
const ASK_AGAIN_MS: i64 = 10 * 60_000;

const TRAY: &[u8] = include_bytes!("../icons/tray.png");
const TRAY_PAUSED: &[u8] = include_bytes!("../icons/tray-paused.png");
const TRAY_ASK: &[u8] = include_bytes!("../icons/tray-ask.png");

#[derive(Default)]
struct Shared {
    last: Mutex<Value>,
    /// The held work's start, and how much was held, when the person chose to keep paused.
    quiet: Mutex<Option<(i64, i64)>>,
    asking: Mutex<bool>,
    icon: Mutex<Option<&'static [u8]>>,
}

/// The `tandem` command: named by TANDEM_BIN, beside this program, where the installer puts it, or on the PATH.
fn tandem() -> PathBuf {
    if let Some(path) = std::env::var_os("TANDEM_BIN") {
        return path.into();
    }
    let name = if cfg!(windows) {
        "tandem.exe"
    } else {
        "tandem"
    };
    let beside = std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join(name)));
    let installed = std::env::home_dir().map(|home| home.join(".local").join("bin").join(name));
    beside
        .into_iter()
        .chain(installed)
        .find(|path| path.is_file())
        .unwrap_or_else(|| name.into())
}

fn command(args: &[&str]) -> Command {
    let mut command = Command::new(tandem());
    command.args(args).stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // No console window flashes up for each call.
        command.creation_flags(0x0800_0000);
    }
    command
}

fn run(args: &[&str]) -> Result<String, String> {
    let out = command(args)
        .output()
        .map_err(|e| format!("Couldn't run the tandem command: {e}"))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    let said = String::from_utf8_lossy(&out.stderr);
    let said = said.trim();
    if said.is_empty() {
        let report = String::from_utf8_lossy(&out.stdout);
        return Err(if report.trim().is_empty() {
            format!("Recorder command failed ({})", out.status)
        } else {
            report.trim().to_owned()
        });
    }
    Err(said.strip_prefix("tandem: ").unwrap_or(said).to_owned())
}

/// Whether the held work is worth asking about now.
fn worth_asking(state: &Value, quiet: Option<(i64, i64)>) -> bool {
    let (Some(from), Some(counted)) = (
        state["held"]["from_ms"].as_i64(),
        state["held"]["counted_ms"].as_i64(),
    ) else {
        return false;
    };
    counted >= ASK_FROM_MS
        && !quiet.is_some_and(|(kept, at)| kept == from && counted < at + ASK_AGAIN_MS)
}

/// Reads the recorder, updates the tray, opens the panel when there is something to ask, and tells the panel.
fn refresh(app: &AppHandle) -> Value {
    let shared = app.state::<Shared>();
    let mut state = run(&["widget"])
        .and_then(|text| serde_json::from_str::<Value>(&text).map_err(|e| e.to_string()))
        .unwrap_or_else(|error| json!({ "v": 1, "error": error }));
    let ask = worth_asking(&state, *shared.quiet.lock().unwrap());
    state["ask"] = ask.into();

    let paused = !state["paused"].is_null();
    let icon = match (ask, paused) {
        (true, _) => TRAY_ASK,
        (_, true) => TRAY_PAUSED,
        _ => TRAY,
    };
    if let Some(tray) = app.tray_by_id("main") {
        let tip = match state["day"]["counted_ms"].as_i64() {
            _ if state["error"].is_string() => "Tandem: the recorder isn't answering".to_owned(),
            _ if paused => "Tandem: paused".to_owned(),
            Some(ms) => format!("Tandem: {} today", hours(ms)),
            None => "Tandem".to_owned(),
        };
        let _ = tray.set_tooltip(Some(tip));
        let mut shown = shared.icon.lock().unwrap();
        if *shown != Some(icon)
            && let Ok(image) = Image::from_bytes(icon)
        {
            let _ = tray.set_icon(Some(image));
            *shown = Some(icon);
        }
    }

    let newly = {
        let mut asking = shared.asking.lock().unwrap();
        let newly = ask && !*asking;
        *asking = ask;
        newly
    };
    for label in ["panel", "desktop"] {
        if let Some(w) = app.get_webview_window(label) {
            let _ = w.emit_to(label, "state", &state);
        }
    }
    *shared.last.lock().unwrap() = state.clone();
    if newly
        && app
            .get_webview_window("desktop")
            .is_none_or(|w| !w.is_focused().unwrap_or(false))
    {
        show(app, None);
    }
    state
}

fn hours(ms: i64) -> String {
    let minutes = ms / 60_000;
    match minutes {
        ..60 => format!("{minutes} min"),
        _ => format!("{}h {:02}m", minutes / 60, minutes % 60),
    }
}

fn panel(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window("panel")
}

/// Shows the panel, next to the tray icon when the desktop says where that is.
fn show(app: &AppHandle, near: Option<Rect>) {
    let Some(window) = panel(app) else { return };
    if let Some(rect) = near {
        place(&window, rect);
    }
    let _ = window.show();
    let _ = window.unminimize();
    let _ = window.set_focus();
}

fn toggle(app: &AppHandle, near: Option<Rect>) {
    match panel(app) {
        Some(window) if window.is_visible().unwrap_or(false) => {
            let _ = window.hide();
        }
        _ => show(app, near),
    }
}

/// Puts the panel against the tray icon: above it when the icon is low on the screen, below it otherwise.
fn place(window: &WebviewWindow, rect: Rect) {
    let scale = window.scale_factor().unwrap_or(1.0);
    let at = rect.position.to_physical::<f64>(scale);
    let size = rect.size.to_physical::<f64>(scale);
    let Ok(own) = window.outer_size() else { return };
    let (w, h) = (f64::from(own.width), f64::from(own.height));
    let Ok(Some(screen)) = window.current_monitor() else {
        return;
    };
    let (sx, sy) = (
        f64::from(screen.position().x),
        f64::from(screen.position().y),
    );
    let (sw, sh) = (
        f64::from(screen.size().width),
        f64::from(screen.size().height),
    );
    let gap = 8.0 * scale;
    let x = (at.x + size.width / 2.0 - w / 2.0).clamp(sx + gap, (sx + sw - w - gap).max(sx + gap));
    let y = if at.y > sy + sh / 2.0 {
        at.y - h - gap
    } else {
        at.y + size.height + gap
    };
    let y = y.clamp(sy + gap, (sy + sh - h - gap).max(sy + gap));
    let _ = window.set_position(PhysicalPosition::new(x, y));
}

/// Opens a web page in the person's browser. Only http and https addresses are opened.
fn open_url(url: &str) -> Result<(), String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("That isn't a web address.".to_owned());
    }
    let mut command = if cfg!(target_os = "macos") {
        Command::new("open")
    } else if cfg!(windows) {
        let mut c = Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler");
        c
    } else {
        Command::new("xdg-open")
    };
    command
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
        .map_err(|e| format!("Couldn't open the browser: {e}"))
}

#[tauri::command]
fn state(app: AppHandle) -> Value {
    refresh(&app)
}

#[tauri::command]
fn pause(app: AppHandle, minutes: Option<u32>) -> Result<Value, String> {
    match minutes {
        Some(m) => run(&["pause", "--for", &format!("{m}m")])?,
        None => run(&["pause"])?,
    };
    Ok(refresh(&app))
}

#[tauri::command]
fn resume(app: AppHandle, choice: Option<String>) -> Result<Value, String> {
    match choice.as_deref() {
        Some("add") => run(&["resume", "--add"])?,
        Some("drop") => run(&["resume", "--drop"])?,
        _ => run(&["resume"])?,
    };
    *app.state::<Shared>().quiet.lock().unwrap() = None;
    Ok(refresh(&app))
}

#[tauri::command]
fn keep_paused(app: AppHandle) -> Value {
    let shared = app.state::<Shared>();
    let held = {
        let last = shared.last.lock().unwrap();
        (
            last["held"]["from_ms"].as_i64(),
            last["held"]["counted_ms"].as_i64(),
        )
    };
    if let (Some(from), Some(counted)) = held {
        *shared.quiet.lock().unwrap() = Some((from, counted));
    }
    refresh(&app)
}

#[tauri::command]
async fn open_dashboard(app: AppHandle, path: Option<String>) -> Result<(), String> {
    let base = app.state::<Shared>().last.lock().unwrap()["dashboard"]
        .as_str()
        .unwrap_or("https://tandem.fazin.surf")
        .trim_end_matches('/')
        .to_owned();
    let path = path.unwrap_or_default();
    // Only paths on the dashboard itself.
    let path = if (path.is_empty() || path == "/") && base == "https://tandem.fazin.surf" {
        "/dashboard".to_owned()
    } else if path.starts_with('/')
        && path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "/-_".contains(c))
    {
        path
    } else {
        String::new()
    };
    let url = format!("{base}{path}");
    let target = tauri::Url::parse(&url).map_err(|e| e.to_string())?;
    if target.scheme() != "https" {
        return open_url(&url);
    }
    let window = match app.get_webview_window("dashboard") {
        Some(w) => {
            w.navigate(target).map_err(|e| e.to_string())?;
            w
        }
        None => {
            tauri::WebviewWindowBuilder::new(&app, "dashboard", tauri::WebviewUrl::External(target))
                .title("Tandem · Dashboard")
                .inner_size(1180., 800.)
                .min_inner_size(400., 440.)
                // A dark system top bar: the dashboard is a web page and draws none of its own.
                .theme(Some(Theme::Dark))
                .background_color(GROUND)
                .on_navigation(|url| url.scheme() == "https" || url.as_str() == "about:blank")
                .build()
                .map_err(|e| e.to_string())?
        }
    };
    let _ = window.unminimize();
    window.show().map_err(|e| e.to_string())?;
    window.set_focus().map_err(|e| e.to_string())?;
    if let Some(window) = panel(&app) {
        let _ = window.hide();
    }
    Ok(())
}

/// Starts pairing in the browser. `tandem login` opens the page and finishes by itself.
#[tauri::command]
fn pair() -> Result<(), String> {
    command(&["login"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
        .map_err(|e| format!("Couldn't run the tandem command: {e}"))
}

#[tauri::command]
fn hide(app: AppHandle) {
    if let Some(window) = panel(&app) {
        let _ = window.hide();
    }
}

#[tauri::command]
fn quit(app: AppHandle) {
    app.exit(0);
}

// Build the desktop webview only when requested. Closing it releases the webview.
#[tauri::command]
async fn desktop(app: AppHandle) -> Result<(), String> {
    let window = match app.get_webview_window("desktop") {
        Some(window) => window,
        None => {
            let builder =
                tauri::WebviewWindowBuilder::new(&app, "desktop", tauri::WebviewUrl::default())
                    .title("Tandem")
                    .inner_size(980., 700.)
                    .min_inner_size(540., 440.)
                    .theme(Some(Theme::Dark))
                    .background_color(GROUND)
                    .center();
            // The page draws the top bar. macOS keeps its own window buttons over it.
            #[cfg(target_os = "macos")]
            let builder = builder
                .title_bar_style(tauri::TitleBarStyle::Overlay)
                .hidden_title(true);
            #[cfg(not(target_os = "macos"))]
            let builder = builder.decorations(false);
            builder.build().map_err(|e| e.to_string())?
        }
    };
    let _ = window.unminimize();
    window.show().map_err(|e| e.to_string())?;
    window.set_focus().map_err(|e| e.to_string())?;
    hide(app);
    Ok(())
}

fn launch(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if desktop(app.clone()).await.is_err() {
            show(&app, None);
        }
    });
}

#[tauri::command]
fn widget(app: AppHandle) {
    show(&app, None);
}

#[tauri::command]
async fn doctor() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(|| run(&["doctor"]))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn sync_now(app: AppHandle) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        run(&["sync"])?;
        Ok(refresh(&app))
    })
    .await
    .map_err(|e| e.to_string())?
}

// Opening Tandem again shows the panel of the one already running.
fn reopen(app: &AppHandle, args: &[String]) {
    if args.iter().any(|a| a == "--widget") {
        show(app, None);
    } else if !args.iter().any(|a| a == "--hidden") {
        launch(app);
    }
}

fn main() {
    let builder = tauri::Builder::default();
    #[cfg(not(target_os = "linux"))]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, args, _| {
        reopen(app, &args);
    }));
    builder
        .manage(Shared::default())
        .invoke_handler({
            let local: fn(tauri::ipc::Invoke<tauri::Wry>) -> bool = tauri::generate_handler![
                state,
                desktop,
                widget,
                doctor,
                sync_now,
                pause,
                resume,
                keep_paused,
                open_dashboard,
                pair,
                hide,
                quit
            ];
            move |invoke| {
                matches!(invoke.message.webview_ref().label(), "panel" | "desktop") && local(invoke)
            }
        })
        .setup(|app| {
            #[cfg(target_os = "linux")]
            instance::start(app.handle())?;
            // A tray app: no Dock icon.
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            // The tray menu follows the app, not a light system theme.
            app.handle().set_theme(Some(Theme::Dark));
            let desktop_item =
                MenuItem::with_id(app, "desktop", "Open Tandem", true, None::<&str>)?;
            let show_item = MenuItem::with_id(app, "show", "Show widget", true, None::<&str>)?;
            let dashboard =
                MenuItem::with_id(app, "dashboard", "Open dashboard", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "Quit Tandem", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&desktop_item, &show_item, &dashboard, &quit_item])?;
            TrayIconBuilder::with_id("main")
                .icon(Image::from_bytes(TRAY)?)
                .tooltip("Tandem")
                .menu(&menu)
                // Left click opens the panel where the desktop reports clicks. Linux desktops open the menu instead.
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "desktop" => launch(app),
                    "show" => show(app, None),
                    "dashboard" => {
                        tauri::async_runtime::spawn(open_dashboard(app.clone(), None));
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        rect,
                        ..
                    } = event
                    {
                        toggle(tray.app_handle(), Some(rect));
                    }
                })
                .build(app)?;

            if let Some(window) = panel(app.handle()) {
                #[cfg(target_os = "linux")]
                let dismiss = popover::attach(&window).is_some();
                #[cfg(not(target_os = "linux"))]
                let dismiss = true;
                let handle = app.handle().clone();
                window.on_window_event(move |event| match event {
                    // Closing hides; the tray keeps running.
                    WindowEvent::CloseRequested { api, .. } => {
                        api.prevent_close();
                        hide(handle.clone());
                    }
                    // A popover goes away when you click elsewhere, unless it is asking something. Linux desktops
                    // report focus unreliably for a window with no decorations, so there it stays until dismissed.
                    WindowEvent::Focused(false) if dismiss => {
                        if !*handle.state::<Shared>().asking.lock().unwrap() {
                            hide(handle.clone());
                        }
                    }
                    _ => {}
                });
            }

            if std::env::args().any(|a| a == "--widget") {
                show(app.handle(), None);
            } else if !std::env::args().any(|a| a == "--hidden") {
                launch(app.handle());
            }

            let handle = app.handle().clone();
            std::thread::spawn(move || {
                // Keep the five-second cadence while visible or deciding
                // held work. Avoid replaying an entire hidden day every tick.
                let mut skipped = 0;
                loop {
                    let visible = ["panel", "desktop"].iter().any(|label| {
                        handle
                            .get_webview_window(label)
                            .is_some_and(|w| w.is_visible().unwrap_or(true))
                    });
                    if visible || skipped == 0 {
                        let state = refresh(&handle);
                        skipped =
                            if visible || !state["paused"].is_null() || !state["error"].is_null() {
                                0
                            } else {
                                5
                            };
                    } else {
                        skipped -= 1;
                    }
                    std::thread::sleep(EVERY);
                }
            });
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Tandem's tray could not start");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_about_enough_held_work_and_again_only_after_more() {
        let held = |counted: i64| json!({ "held": { "from_ms": 1000, "counted_ms": counted } });
        assert!(!worth_asking(&json!({ "held": null }), None));
        assert!(!worth_asking(&held(60_000), None));
        assert!(worth_asking(&held(ASK_FROM_MS), None));
        let kept = Some((1000, 3 * 60_000));
        assert!(!worth_asking(&held(5 * 60_000), kept));
        assert!(worth_asking(&held(13 * 60_000), kept));
        // Work held in a later pause is new work.
        assert!(worth_asking(
            &json!({ "held": { "from_ms": 9000, "counted_ms": ASK_FROM_MS } }),
            kept
        ));
    }
}
