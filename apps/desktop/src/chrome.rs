// SPDX-License-Identifier: AGPL-3.0-only
//! The window's own edges. macOS keeps its three buttons over the sidebar. Everywhere else Tandem draws the buttons
//! itself, over the page, so no title bar in another style sits on top. A desktop that insists on its own bar, or
//! that has none at all, gets nothing from here.

use crate::theme::{Theme, white};
use gpui::{
    ClickEvent, CursorStyle, Decorations, Div, MouseButton, ResizeEdge, Role, Stateful, Window,
    WindowControlArea, div, prelude::*, px, rgb,
};

const TALL: f32 = 40.;

fn ours(window: &Window) -> bool {
    cfg!(windows)
        || cfg!(target_os = "linux")
            && matches!(window.window_decorations(), Decorations::Client { .. })
}

/// How tall the strip with the buttons is, when there is one.
pub fn height(window: &Window) -> f32 {
    if ours(window) { TALL } else { 0. }
}

pub fn above_logo(_: &Window) -> f32 {
    if cfg!(target_os = "macos") { 52. } else { 26. }
}

/// A place to take hold of the window. Only does something where the system draws no title bar.
pub fn drag(window: &Window) -> Div {
    let area = div().w_full().flex_none();
    if !cfg!(target_os = "macos") && !ours(window) {
        return area;
    }
    let area = area.window_control_area(WindowControlArea::Drag);
    // Windows moves the window by itself, and zooms it on two presses.
    if cfg!(windows) {
        return area;
    }
    area.on_mouse_down(MouseButton::Left, |press, window, _| {
        if press.click_count == 2 {
            window.zoom_window();
        } else {
            window.start_window_move();
        }
    })
}

fn control(
    icon: &'static str,
    label: &'static str,
    area: WindowControlArea,
    act: fn(&mut Window),
    t: Theme,
) -> Stateful<Div> {
    let closes = area == WindowControlArea::Close;
    div()
        .id(icon)
        .role(Role::Button)
        .aria_label(label)
        .group(icon)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(42.))
        .h(px(30.))
        .rounded(px(9.))
        .occlude()
        .window_control_area(area)
        .hover(move |s| s.bg(if closes { rgb(CLOSE).into() } else { t.card }))
        .active(|s| s.opacity(0.7))
        .child(
            gpui::svg()
                .path(format!("icons/{icon}.svg"))
                .size(px(15.))
                .text_color(t.ink)
                .when(closes, |s| s.group_hover(icon, |s| s.text_color(white(1.)))),
        )
        // Windows acts on a press of these by itself, so here only what isn't the mouse does.
        .on_click(move |click, window, _| {
            if !cfg!(windows) || !matches!(click, ClickEvent::Mouse(_)) {
                act(window);
            }
        })
}

const CLOSE: u32 = 0xd2355b;

/// The strip over the page: room to drag the window by, then its buttons.
pub fn bar(window: &Window, t: Theme) -> Option<impl IntoElement> {
    use WindowControlArea::{Close, Max, Min};
    let (zoom, zooms) = match window.is_maximized() {
        true => ("restore", "Restore"),
        false => ("maximize", "Maximize"),
    };
    ours(window).then(|| {
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(TALL))
            .pr(px(6.))
            .gap(px(2.))
            .child(drag(window).flex_1().h_full())
            .child(control(
                "minimize",
                "Minimize",
                Min,
                |w| w.minimize_window(),
                t,
            ))
            .child(control(zoom, zooms, Max, |w| w.zoom_window(), t))
            .child(control(
                "close",
                "Close window",
                Close,
                |w| w.remove_window(),
                t,
            ))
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
    if cfg!(windows) || !ours(window) {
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
