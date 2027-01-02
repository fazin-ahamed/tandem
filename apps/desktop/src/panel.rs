// SPDX-License-Identifier: AGPL-3.0-only
//! The small panel behind the tray icon: today at a glance, pause, and the question about held work.

use crate::app::{asleep, held_question, pals, pause_menu, update_offer};
use crate::core::Core;
use crate::draw::{self, Stream, Thick};
use crate::hills;
use crate::kit::{self, Tone};
use crate::recorder::{HOUR, Kind, agent_name};
use crate::theme::{FONT, Theme, theme};
use crate::{days, time};
use gpui::{
    Context, Div, Entity, FocusHandle, KeyDownEvent, Render, Role, Window, canvas, div, prelude::*,
    px, size,
};
use std::cell::Cell;
use std::rc::Rc;

pub const WIDTH: f32 = 372.;

/// Room at the end of the stream for the two of them. Hills have a marker instead.
fn after(t: Theme) -> f32 {
    if t.furry { 0. } else { 78. }
}

/// About how tall the panel will be. Once drawn it fits the window to itself.
pub fn height(core: &Core) -> f32 {
    if core.holds() { 552. } else { 452. }
}

pub struct Panel {
    core: Entity<Core>,
    pausing: bool,
    focus: FocusHandle,
    seen: bool,
    /// The height last asked of the desktop, so a desktop that says no is asked once.
    fitted: Rc<Cell<f32>>,
}

impl Panel {
    pub fn new(core: Entity<Core>, window: &mut Window, cx: &mut Context<Self>) -> Panel {
        cx.observe(&core, |_, _, cx| cx.notify()).detach();
        core.update(cx, |core, cx| core.watch(cx));
        let watched = core.downgrade();
        cx.on_release(move |_, cx| {
            let _ = watched.update(cx, |core, _| core.unwatch());
        })
        .detach();
        // Goes away when you click elsewhere, unless it is asking something. Some desktops never give a panel the
        // focus, so it has to have had it once.
        cx.observe_window_activation(window, |panel, window, cx| {
            if window.is_window_active() {
                panel.seen = true;
            } else if panel.seen && !panel.core.read(cx).asks() {
                window.remove_window();
            }
        })
        .detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Panel {
            core,
            pausing: false,
            focus,
            seen: false,
            fitted: Rc::default(),
        }
    }

    fn today(&self, t: Theme, cx: &Context<Self>) -> Div {
        let core = self.core.read(cx);
        let hero = div()
            .px(px(22.))
            .pt(px(18.))
            .pb(px(18.))
            .border_b_1()
            .border_color(t.line);
        let Some(now) = core.now.as_ref() else {
            let said = core
                .silent
                .clone()
                .unwrap_or_else(|| "Asking the recorder".to_owned());
            return hero.child(div().text_color(t.mute).child(said));
        };
        let day = today(now.at);
        let (shown, _) = days::hours(&day, now.pieces.iter().map(|p| p.at.clone()));
        let long = (shown.end - shown.start).max(1) as f32;
        let part = ((now.at - shown.start) as f32 / long).clamp(0., 1.);
        let at = now.at;
        let stream = Stream {
            work: vec![now.pieces.clone()],
            faint: Vec::new(),
            shown: shown.clone(),
            thick: Thick::SHEET,
            after: after(t),
            ink: t.ink,
        };
        let ends = (time::hour(shown.start), time::hour(shown.end));
        hero.child(kit::figure(
            "panel-total",
            time::length(now.clock.counted()),
            52.,
        ))
        .child(div().mt(px(2.)).text_color(t.mute).child("counted today"))
        .child(
            div()
                .relative()
                .mt(px(8.))
                .h(px(Thick::SHEET.height()))
                .child(
                    canvas(
                        |_, _, _| (),
                        move |b, _, window, _| hills::stream(window, b, &stream, Some(at), t, 1.),
                    )
                    .absolute()
                    .size_full(),
                )
                .when(!t.furry, |d| {
                    d.child(div().absolute().inset_0().right(px(after(t))).child(pals(
                        part,
                        Thick::SHEET,
                        46.,
                        asleep(&now.pieces, now.at),
                        false,
                    )))
                }),
        )
        .child(
            div()
                .mt(px(2.))
                .mr(px(after(t)))
                .flex()
                .justify_between()
                .text_size(px(13.))
                .text_color(t.mute)
                .child(ends.0)
                .child(ends.1),
        )
        .child(
            div()
                .mt(px(14.))
                .child(crate::app::kinds(now.clock, 18., 30., t)),
        )
    }

    fn state(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        if let Some(asked) = held_question(&self.core, t, true, cx) {
            return div().child(asked.border_0().rounded_none());
        }
        let core = self.core.read(cx);
        let now = core.now.as_ref();
        let paused = now.and_then(|n| n.paused);
        let current = now.and_then(|n| n.current.as_ref());
        let (who, title, under) = match (paused, current) {
            (Some(until), _) => (
                None,
                "Paused".to_owned(),
                until.map_or("Until you resume".to_owned(), |at| {
                    format!("Until {}", time::clock(at))
                }),
            ),
            (_, Some(c)) => (
                Some(match c.agent {
                    Some(_) => Kind::Tandem,
                    None => Kind::You,
                }),
                match &c.agent {
                    Some(a) => format!("You and {}", agent_name(a)),
                    None => "Just you".to_owned(),
                },
                c.project
                    .as_ref()
                    .map_or(String::new(), |p| format!("on {p}")),
            ),
            _ => (None, "Nobody".to_owned(), "Ready when you are".to_owned()),
        };
        let nobody = draw::Who {
            you: false,
            agent: false,
        };
        let act = if paused.is_some() {
            kit::button("resume", "Resume", Tone::Main, t)
                .on_click(cx.listener(|p, _, _, cx| p.core.update(cx, |c, cx| c.resume(cx))))
        } else {
            kit::button("pause", "Pause", Tone::Plain, t).on_click(cx.listener(|p, _, _, cx| {
                p.pausing = !p.pausing;
                cx.notify();
            }))
        };
        let menu = self.pausing.then(|| {
            let (core, panel) = (self.core.clone(), cx.weak_entity());
            pause_menu("panel-pause", t, move |minutes, _, cx| {
                core.update(cx, |core, cx| core.pause(minutes, cx));
                let _ = panel.update(cx, |panel, cx| {
                    panel.pausing = false;
                    cx.notify();
                });
            })
        });
        div()
            .relative()
            .px(px(18.))
            .py(px(16.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(draw::mark(
                        20.,
                        who.map_or(nobody, draw::Who::from),
                        0.,
                        t.mute,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().font_weight(kit::semibold()).child(title))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(13.5))
                                    .text_color(t.mute)
                                    .child(under),
                            ),
                    )
                    .child(act),
            )
            .children(menu.map(|m| {
                gpui::deferred(
                    div()
                        .absolute()
                        .right(px(18.))
                        .bottom(px(60.))
                        .w(px(170.))
                        .child(m),
                )
            }))
    }
}

fn today(now: i64) -> std::ops::Range<i64> {
    let start = time::midnight(now);
    start..start + 24 * HOUR
}

impl Render for Panel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        let notice = self.core.read(cx).notice.clone();
        let holds = self.core.read(cx).holds();
        let fitted = self.fitted.clone();
        let fit = canvas(
            move |b, window, _| {
                let tall = f32::from(b.size.height).ceil() + 2.;
                let now = f32::from(window.viewport_size().height);
                if (tall - now).abs() > 1. && fitted.replace(tall) != tall {
                    window.resize(size(px(WIDTH), px(tall)));
                }
            },
            |_, _, _, _| (),
        );
        let card = div()
            .id("panel")
            .role(Role::Dialog)
            .aria_label("Tandem")
            .track_focus(&self.focus)
            .occlude()
            .on_key_down(cx.listener(|panel, press: &KeyDownEvent, window, cx| {
                if press.keystroke.key != "escape" {
                    return;
                }
                if std::mem::take(&mut panel.pausing) {
                    cx.notify();
                } else {
                    window.remove_window();
                }
            }))
            .flex()
            .flex_col()
            .w_full()
            .rounded(px(20.))
            .overflow_hidden()
            .bg(t.panel)
            .border_1()
            .border_color(t.line)
            .relative()
            .child(fit.absolute().size_full())
            .child(self.today(t, cx))
            .child(self.state(t, cx))
            .children(update_offer(&self.core, t, cx).map(|offer| {
                offer
                    .px(px(18.))
                    .py(px(16.))
                    .border_t_1()
                    .border_color(t.line)
            }))
            .children(notice.map(|said| {
                div()
                    .px(px(18.))
                    .pb(px(12.))
                    .text_size(px(13.5))
                    .text_color(t.red)
                    .child(said)
            }))
            .child(
                div()
                    .flex()
                    .px(px(if holds { 22. } else { 18. }))
                    .pb(px(18.))
                    .child(
                        kit::button("open", "Open Tandem", Tone::Plain, t)
                            .flex_1()
                            .on_click(|_, window, cx| {
                                window.remove_window();
                                crate::open(cx);
                            }),
                    ),
            );
        div()
            .size_full()
            .key_context("Tandem")
            .on_action(|_: &crate::app::NextControl, window, cx| window.focus_next(cx))
            .on_action(|_: &crate::app::PreviousControl, window, cx| window.focus_prev(cx))
            .font_family(FONT)
            .text_size(px(15.))
            .line_height(px(21.))
            .text_color(t.ink)
            .child(card)
    }
}
