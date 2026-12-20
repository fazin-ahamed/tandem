// SPDX-License-Identifier: AGPL-3.0-only
use gtk::{glib::object::ObjectType, prelude::*};
use libloading::Library;

// Optional GTK3 layer shell. Keep the normal tray on X11 and non-layer-shell desktops.
pub fn attach(panel: &tauri::WebviewWindow) -> Option<()> {
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none() {
        return None;
    }
    let window = panel.gtk_window().ok()?;
    let ptr = window.as_ptr().cast::<gtk::ffi::GtkWindow>();
    type Win = *mut gtk::ffi::GtkWindow;
    // GTK calls stay on the main thread. Resolve every symbol before changing the surface.
    unsafe {
        let lib = Library::new("libgtk-layer-shell.so.0").ok()?;
        let supported = lib
            .get::<unsafe extern "C" fn() -> i32>(b"gtk_layer_is_supported")
            .ok()?;
        if supported() == 0 || window.is_visible() {
            return None;
        }
        let init = lib
            .get::<unsafe extern "C" fn(Win)>(b"gtk_layer_init_for_window")
            .ok()?;
        let layer = lib
            .get::<unsafe extern "C" fn(Win, i32)>(b"gtk_layer_set_layer")
            .ok()?;
        let keyboard = lib
            .get::<unsafe extern "C" fn(Win, i32)>(b"gtk_layer_set_keyboard_mode")
            .ok()?;
        let anchor = lib
            .get::<unsafe extern "C" fn(Win, i32, i32)>(b"gtk_layer_set_anchor")
            .ok()?;
        let margin = lib
            .get::<unsafe extern "C" fn(Win, i32, i32)>(b"gtk_layer_set_margin")
            .ok()?;
        if window.is_realized() {
            return None;
        }
        init(ptr);
        // Layer shell sizes from the GTK requisition. A fixed default can leave the first frame unmapped.
        window.set_size_request(348, 520);
        window.set_default_size(-1, -1);
        window.set_resizable(true);
        layer(ptr, 3); // Overlay, respecting the bar's exclusive zone.
        keyboard(ptr, 2); // On demand.
        for edge in [1, 2] {
            // Right and top.
            anchor(ptr, edge, 1);
            margin(ptr, edge, 10);
        }
        // GTK owns callbacks into this library for the lifetime of the process.
        std::mem::forget(lib);
    }
    Some(())
}
