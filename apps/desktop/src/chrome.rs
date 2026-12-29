// SPDX-License-Identifier: AGPL-3.0-only
//! The window's own edges. Most desktops draw a title bar and need nothing from here. macOS keeps its three buttons
//! over the sidebar, and a Linux desktop that leaves decorations to apps gets a plain bar and edges to drag.

use crate::kit;
use crate::theme::Theme;
use gpui::{
    CursorStyle, Decorations, Div, MouseButton, ResizeEdge, Window, WindowControlArea, div,
    prelude::*, px,
};

fn ours(window: &Window) -> bool {
    cfg!(target_os = "linux") && matches!(window.window_decorations(), Decorations::Client { .. })
}

/// How tall that bar is, when there is one.
pub fn height(window: &Window) -> f32 {
    if ours(window) { 38. } else { 0. }
}

pub fn above_logo(window: &Window) -> f32 {
    if cfg!(target_os = "macos") {
        52.
    } else if ours(window) {
        8.
    } else {
        26.
    }
}

/// A place to take hold of the window. Only does something where the system draws no title bar.
pub fn drag(window: &Window) -> Div {
    let area = div().w_full().flex_none();
    if !cfg!(target_os = "macos") && !ours(window) {
        return area;
    }
    area.window_control_area(WindowControlArea::Drag)
        .on_mouse_down(MouseButton::Left, |press, window, _| {
            if press.click_count == 2 {
                window.zoom_window();
            } else {
                window.start_window_move();
            }
        })
}

pub fn bar(window: &Window, t: Theme) -> Option<impl IntoElement> {
    ours(window).then(|| {
        let does = |name, label, act: fn(&mut Window)| {
            kit::icon_button(name, name, label, true, t)
                .size(px(30.))
                .on_click(move |_, window, _| act(window))
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(height(window)))
            .pr(px(6.))
            .gap(px(2.))
            .child(drag(window).flex_1().h_full())
            .child(does("minimize", "Minimize", |w| w.minimize_window()))
            .child(does("maximize", "Maximize", |w| w.zoom_window()))
            .child(does("close", "Close window", |w| w.remove_window()))
    })
}

/// The root of the main window.
pub fn frame(window: &Window, t: Theme) -> Div {
    let floating = match window.window_decorations() {
        Decorations::Client { tiling } => ours(window) && !tiling.is_tiled(),
        Decorations::Server => false,
    };
    div()
        .relative()
        .flex()
        .flex_col()
        .size_full()
        .when(floating, |d| d.border_1().border_color(t.line))
}

/// Edges to resize the window by, where the system offers none. Goes on top of everything else.
pub fn edges(window: &Window) -> Vec<Div> {
    if !ours(window) {
        return Vec::new();
    }
    let edge = |at: ResizeEdge, cursor: CursorStyle| {
        div()
            .absolute()
            .cursor(cursor)
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                window.start_window_resize(at);
            })
    };
    let (across, along) = (CursorStyle::ResizeLeftRight, CursorStyle::ResizeUpDown);
    let wide = px(5.);
    vec![
        edge(ResizeEdge::Left, across).left_0().h_full().w(wide),
        edge(ResizeEdge::Right, across).right_0().h_full().w(wide),
        edge(ResizeEdge::Bottom, along).bottom_0().w_full().h(wide),
        edge(ResizeEdge::Top, along).top_0().w_full().h(wide),
        edge(ResizeEdge::BottomRight, CursorStyle::ResizeUpLeftDownRight)
            .bottom_0()
            .right_0()
            .size(px(12.)),
    ]
}
