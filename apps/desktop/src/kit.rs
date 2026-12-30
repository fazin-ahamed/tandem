// SPDX-License-Identifier: AGPL-3.0-only
//! Buttons, switches and the other small parts.

use crate::theme::{FONT, INK, Theme, YELLOW, theme, white};
use gpui::{
    Animation, AnimationExt, AnyElement, AnyView, App, BoxShadow, Context, Div, ElementId,
    FontWeight, Hsla, Role, SharedString, SpringAnimation, SpringConfig, Stateful, StyleRefinement,
    Toggled, Window, div, point, prelude::*, px, relative, rgb, svg,
};
use std::rc::Rc;
use std::time::Duration;

pub const SPRING: SpringConfig = SpringConfig::new(420., 38., 1.);

/// Quick at first, then settling.
pub fn out(t: f32) -> f32 {
    1. - (1. - t).powi(4)
}

pub fn semibold() -> FontWeight {
    FontWeight::SEMIBOLD
}

pub fn heading(text: impl Into<SharedString>, size: f32) -> Div {
    div()
        .font_weight(FontWeight::BOLD)
        .text_size(px(size))
        .line_height(px((size * 1.15).round()))
        .child(text.into())
}

/// Rises into place once, when its id is new.
pub fn enter(id: impl Into<ElementId>, order: u32, child: Div) -> impl IntoElement {
    let delay = f32::from(order as u16) * 45.;
    let whole = 420. + delay;
    child.relative().with_animation(
        id,
        Animation::new(Duration::from_millis(whole as u64)),
        move |d, t| {
            let t = out(((t * whole - delay) / 420.).clamp(0., 1.));
            d.top(px((1. - t) * 12.)).opacity(t)
        },
    )
}

/// A length of time in big type. Digits that change roll in.
pub fn figure(id: &'static str, text: String, size: f32) -> impl IntoElement {
    let count = text.chars().count();
    let characters = text.chars().enumerate().map(|(i, c)| {
        let key = SharedString::from(format!("{id}-{}-{c}", count - i));
        let cell = div()
            .relative()
            .when(i > 0, |d| d.ml(px(size * -0.04)))
            .when(c == ' ', |d| d.w(px(size * 0.26)))
            .child(SharedString::from(c.to_string()));
        cell.with_animation(
            key,
            Animation::new(Duration::from_millis(380)).with_easing(out),
            move |d, t| d.top(px((1. - t) * size * 0.35)).opacity(t),
        )
    });
    div()
        .id(id)
        .role(Role::Label)
        .aria_label(text.clone())
        .flex()
        .font_weight(FontWeight::BOLD)
        .text_size(px(size))
        .line_height(px((size * 1.08).round()))
        .children(characters)
}

pub fn icon(name: &'static str, size: f32, color: Hsla) -> impl IntoElement {
    svg()
        .path(SharedString::from(format!("icons/{name}.svg")))
        .size(px(size))
        .flex_none()
        .text_color(color)
}

/// An agent's logo on its yellow square, or its first letter if it has no logo.
pub fn logo(path: Option<&'static str>, name: &str, side: f32) -> Div {
    let tile = div()
        .size(px(side))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(side * 0.28))
        .bg(rgb(YELLOW))
        .text_color(rgb(INK));
    match path {
        Some(path) => tile.child(svg().path(path).size(px(side * 0.54)).text_color(rgb(INK))),
        None => tile.child(heading(
            name.chars().take(1).collect::<String>(),
            side * 0.44,
        )),
    }
}

pub fn ring(color: Hsla) -> impl Fn(StyleRefinement) -> StyleRefinement {
    move |s| {
        s.shadow(vec![BoxShadow {
            color,
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(2.),
            inset: false,
        }])
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Tone {
    Main,
    Plain,
    Bad,
}

pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    tone: Tone,
    t: Theme,
) -> Stateful<Div> {
    let label = label.into();
    let soft = if t.dark { t.line } else { t.card };
    let (back, text, over) = match tone {
        Tone::Main => (t.ink, t.on_ink, t.ink.opacity(0.86)),
        Tone::Plain => (soft, t.ink, t.rest),
        Tone::Bad => (soft, t.red, t.rest),
    };
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .tab_index(0)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(38.))
        .px(px(14.))
        .rounded(px(10.))
        .bg(back)
        .text_color(text)
        .text_size(px(14.5))
        .font_weight(semibold())
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(move |s| s.bg(over))
        .active(|s| s.opacity(0.75))
        .focus_visible(ring(t.ink))
        .child(label)
}

/// A square button with only an icon. `label` is read out, never shown.
pub fn icon_button(
    id: impl Into<ElementId>,
    name: &'static str,
    label: &'static str,
    enabled: bool,
    t: Theme,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(36.))
        .rounded(px(10.))
        .child(icon(name, 17., t.ink))
        .map(|d| match enabled {
            true => d
                .tab_index(0)
                .cursor_pointer()
                .hover(move |s| s.bg(t.card))
                .active(|s| s.opacity(0.7))
                .focus_visible(ring(t.ink)),
            false => d.opacity(0.3),
        })
}

pub struct Choice<T> {
    pub value: T,
    pub label: &'static str,
    /// Set by hand, so the thumb knows where to go before anything is measured.
    pub width: f32,
}

pub fn choice<T>(value: T, label: &'static str, width: f32) -> Choice<T> {
    Choice {
        value,
        label,
        width,
    }
}

/// A few choices side by side, with a thumb that slides to the one you pick.
pub fn segmented<T: Copy + PartialEq + 'static>(
    id: &'static str,
    choices: Vec<Choice<T>>,
    current: T,
    t: Theme,
    pick: impl Fn(T, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let pick = Rc::new(pick);
    let at = choices.iter().position(|c| c.value == current).unwrap_or(0);
    let left: f32 = choices[..at].iter().map(|c| c.width).sum();
    let width = choices[at].width;
    let thumb = div()
        .absolute()
        .top_0()
        .w(px(width))
        .h(px(34.))
        .rounded(px(8.))
        .bg(t.thumb)
        .shadow_xs()
        .with_spring(
            SharedString::from(format!("{id}-left")),
            SpringAnimation::new(SPRING).to(left),
            |d, x| d.left(px(x)),
        );
    div()
        .id(id)
        .role(Role::RadioGroup)
        .flex()
        .flex_none()
        .p(px(3.))
        .rounded(px(11.))
        .bg(t.card)
        .child(
            div()
                .relative()
                .flex()
                .child(thumb)
                .children(choices.into_iter().enumerate().map(|(i, c)| {
                    let (on, pick) = (i == at, pick.clone());
                    div()
                        .id((id, i))
                        .role(Role::RadioButton)
                        .aria_label(c.label)
                        .aria_toggled(if on { Toggled::True } else { Toggled::False })
                        .tab_index(0)
                        .relative()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(c.width))
                        .h(px(34.))
                        .rounded(px(8.))
                        .text_size(px(14.))
                        .font_weight(semibold())
                        .text_color(if on { t.ink } else { t.mute })
                        .cursor_pointer()
                        .when(!on, |d| d.hover(move |s| s.text_color(t.ink)))
                        .focus_visible(ring(t.ink))
                        .child(c.label)
                        .on_click(move |_, window, cx| pick(c.value, window, cx))
                })),
        )
}

pub fn switch(id: &'static str, label: &'static str, on: bool, t: Theme) -> Stateful<Div> {
    let knob = div()
        .absolute()
        .top(px(3.))
        .size(px(19.))
        .rounded_full()
        .bg(white(1.))
        .shadow_xs()
        .with_spring(
            SharedString::from(format!("{id}-knob")),
            SpringAnimation::new(SPRING).to(if on { 20. } else { 3. }),
            |d, x: f32| d.left(px(x)),
        );
    div()
        .id(id)
        .role(Role::Switch)
        .aria_label(label)
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .tab_index(0)
        .relative()
        .flex_none()
        .w(px(42.))
        .h(px(25.))
        .rounded_full()
        .bg(if on { t.on } else { t.off })
        .cursor_pointer()
        .focus_visible(ring(t.ink))
        .child(knob)
}

pub fn card(t: Theme) -> Div {
    div().flex().flex_col().bg(t.panel).rounded(px(24.))
}

/// A part of the page with a heading and no box around it.
pub fn open(title: &'static str, end: Option<AnyElement>) -> Div {
    div().child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .min_h(px(40.))
            .mb(px(10.))
            .child(heading(title, 25.))
            .children(end),
    )
}

/// A pill as long as `part` of the width.
pub fn meter(id: SharedString, part: f32, color: Hsla) -> impl IntoElement {
    div().relative().w_full().h(px(10.)).with_spring(
        id,
        SpringAnimation::new(SpringConfig::new(170., 24., 1.))
            .to(part.clamp(0., 1.))
            .from(0.),
        move |d, part| {
            let done = div().h_full().min_w(px(10.)).rounded_full().bg(color);
            d.child(done.w(relative(part.max(0.))))
        },
    )
}

struct Tip(Vec<SharedString>);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        let (back, ink) = match t.dark {
            true => (white(1.), t.on_ink),
            false => (t.ink, white(1.)),
        };
        div()
            .mt(px(14.))
            .px(px(12.))
            .py(px(8.))
            .rounded(px(10.))
            .bg(back)
            .text_color(ink)
            .font_family(FONT)
            .text_size(px(13.5))
            .line_height(px(19.))
            .shadow_lg()
            .children(self.0.iter().enumerate().map(|(i, line)| {
                div()
                    .when(i == 0, |d| d.font_weight(semibold()))
                    .child(line.clone())
            }))
    }
}

pub fn tip(lines: Vec<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |_, cx| cx.new(|_| Tip(lines.clone())).into()
}

/// One line of settings: a title, a quieter line under it, and what you can do about it.
pub fn line(
    first: bool,
    lead: Option<AnyElement>,
    title: impl Into<SharedString>,
    under: impl Into<SharedString>,
    end: Option<AnyElement>,
    t: Theme,
) -> Div {
    let under = under.into();
    div()
        .flex()
        .items_center()
        .gap(px(14.))
        .py(px(15.))
        .map(|d| match first {
            true => d.pt_0(),
            false => d.border_t_1().border_color(t.line),
        })
        .children(lead)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().font_weight(semibold()).child(title.into()))
                .when(!under.is_empty(), |d| {
                    d.child(
                        div()
                            .max_w(px(460.))
                            .text_size(px(13.5))
                            .line_height(px(19.))
                            .text_color(t.mute)
                            .child(under),
                    )
                }),
        )
        .children(end)
}
