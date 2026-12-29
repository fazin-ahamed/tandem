// SPDX-License-Identifier: AGPL-3.0-only
//! Home, Sessions and Leaderboard.

use crate::app::{Page, Shell, View, held_question, hour_labels, kinds, number};
use crate::days;
use crate::draw::{self, Thick};
use crate::kit::{self, Tone, choice};
use crate::recorder::{Clock, Day, HOUR, History, Kind, Period, Session, agent_name};
use crate::theme::{INK, ORANGE, PINK, Theme, YELLOW, white};
use crate::time::{self, length};
use gpui::{
    Animation, AnimationExt, AnyElement, Context, Div, Role, SharedString, SpringAnimation,
    SpringConfig, Window, canvas, div, prelude::*, px, relative, rgb,
};
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

const GROW: SpringConfig = SpringConfig::new(170., 24., 1.);

/// A page's title, with its controls at the far end.
pub fn header(title: String) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .min_h(px(42.))
        .mb(px(22.))
        .child(kit::heading(title, 28.).flex_1().min_w_0().truncate())
}

fn empty(text: impl Into<SharedString>, t: Theme) -> Div {
    div().py(px(14.)).text_color(t.mute).child(text.into())
}

impl Shell {
    fn steps(&self, t: Theme, cx: &mut Context<Self>) -> [AnyElement; 2] {
        let at = match (self.page, self.view) {
            (Page::Home, View::Day) => self.day,
            _ => self.week,
        };
        let step = |id, icon, label, back: bool, enabled: bool, cx: &mut Context<Self>| {
            kit::icon_button(id, icon, label, enabled, t)
                .when(enabled, |b| {
                    b.on_click(cx.listener(move |shell, _, _, cx| shell.step(back, cx)))
                })
                .into_any_element()
        };
        let most = self.farthest(cx);
        [
            step("earlier", "previous", "Earlier", true, at < most, cx),
            step("later", "next", "Later", false, at > 0, cx),
        ]
    }

    fn waiting(&self, title: &str, t: Theme, cx: &Context<Self>) -> AnyElement {
        let said = match &self.core.read(cx).silent {
            Some(said) => format!("The recorder isn't answering. {said}"),
            None => "Reading your hours".to_owned(),
        };
        div()
            .child(header(title.to_owned()))
            .child(kit::card(t).px(px(24.)).py(px(10.)).child(empty(said, t)))
            .into_any_element()
    }

    pub fn home(&mut self, t: Theme, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(h) = self.core.read(cx).history.clone() else {
            return self.waiting("Today", t, cx);
        };
        let Some(today) = h.days.len().checked_sub(1) else {
            return self.waiting("Today", t, cx);
        };
        let (days, title): (&[Day], String) = match self.view {
            View::Day => {
                let i = today - self.day.min(today);
                let at = h.days[i].at.start;
                let title = match self.day {
                    0 => "Today".to_owned(),
                    1 => "Yesterday".to_owned(),
                    _ => time::date(at),
                };
                (&h.days[i..=i], title)
            }
            View::Week => {
                let week = days::week(&h.days, self.week);
                (week, week_title(week, self.week))
            }
            View::Month => (&h.days, format!("Last {} days", h.days.len())),
        };
        let sessions = days::sessions(&h, days);
        let clock = days::total(days);
        let narrow = window.viewport_size().width < px(1060.);
        let compared = self.compared(&h, clock);

        let mut controls = header(title);
        if self.view != View::Month {
            controls = controls.children(self.steps(t, cx));
        }
        let shell = cx.weak_entity();
        let views = vec![
            choice(View::Day, "Day", 52.),
            choice(View::Week, "Week", 62.),
            choice(View::Month, "Month", 66.),
        ];
        controls = controls.child(div().ml(px(8.)).child(kit::segmented(
            "view",
            views,
            self.view,
            t,
            move |view, _, cx| {
                let _ = shell.update(cx, |shell, cx| {
                    shell.view = view;
                    shell.shown = false;
                    shell.pointer = None;
                    cx.notify();
                });
            },
        )));

        let chart = match self.view {
            View::Day => self.day_chart(&days[0], &sessions, t, cx),
            View::Week => self.columns(days, today, t, cx),
            View::Month => self.month(&h.days, t, cx),
        };
        let hero = div()
            .px(px(30.))
            .pt(px(28.))
            .pb(px(22.))
            .rounded(px(16.))
            .bg(t.hero)
            .text_color(white(1.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .justify_between()
                    .gap_x(px(40.))
                    .gap_y(px(20.))
                    .mb(px(26.))
                    .child(
                        div()
                            .child(kit::figure("figure-total", length(clock.counted()), 74.))
                            .child(div().mt(px(6.)).text_color(t.soft).child(compared)),
                    )
                    .child(kinds(clock, 22., 38., t)),
            )
            .child(chart);

        let shown: Vec<Session> = sessions.iter().take(6).cloned().collect();
        let more = self.view != View::Day || sessions.len() > shown.len();
        let list = kit::card(t)
            .px(px(24.))
            .py(px(18.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .min_h(px(38.))
                    .mb(px(4.))
                    .child(kit::heading(
                        if self.view == View::Day {
                            "Sessions"
                        } else {
                            "Latest sessions"
                        },
                        17.,
                    ))
                    .when(more, |d| {
                        let week = match self.view {
                            View::Day => self.day / 7,
                            View::Week => self.week,
                            View::Month => 0,
                        };
                        d.child(
                            kit::button("all-sessions", "See all", Tone::Plain, t).on_click(
                                cx.listener(move |shell, _, _, cx| {
                                    shell.go(Page::Sessions, cx);
                                    shell.week = week;
                                }),
                            ),
                        )
                    }),
            )
            .map(|d| match shown.is_empty() {
                true => d.child(empty("Nothing here.", t)),
                false => d.children(self.rows("home", shown, t, cx)),
            });
        let side = div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(projects(&sessions, t))
            .child(agents(&sessions, t));
        let held = held_question(&self.core, t, narrow, cx);
        let asks = held.is_some() && (self.core.read(cx).asks() || self.day == 0);

        let two = div().flex().gap(px(18.)).map(|d| match narrow {
            true => d.flex_col().child(list).child(side),
            false => d
                .items_start()
                .child(
                    div()
                        .flex_basis(relative(0.59))
                        .flex_grow_1()
                        .min_w_0()
                        .child(list),
                )
                .child(
                    div()
                        .flex_basis(relative(0.41))
                        .flex_shrink_1()
                        .min_w_0()
                        .child(side),
                ),
        });
        div()
            .child(controls)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(18.))
                    .children(
                        held.filter(|_| asks)
                            .map(|q| kit::enter("held", 0, div().child(q))),
                    )
                    .child(kit::enter("home-hero", 0, hero))
                    .child(kit::enter("home-lists", 1, div().child(two))),
            )
            .into_any_element()
    }

    /// "counted, 40m more than last Friday"
    fn compared(&self, h: &History, clock: Clock) -> String {
        let before = match self.view {
            View::Day if self.day == 0 => return "counted so far".to_owned(),
            View::Day => (h.days.len() - 1).checked_sub(self.day + 7).map(|i| {
                let d = &h.days[i];
                (d.clock, format!("the {} before", time::weekday(d.at.start)))
            }),
            View::Week => match days::week(&h.days, self.week + 1) {
                all @ [_, _, _, _, _, _, _] => {
                    Some((days::total(all), "the 7 days before".to_owned()))
                }
                _ => None,
            },
            View::Month => None,
        };
        let Some((before, named)) = before.filter(|(c, _)| c.counted() > 0) else {
            return "counted".to_owned();
        };
        match clock.counted() - before.counted() {
            d if d.abs() < 60_000 => format!("counted, the same as {named}"),
            d if d > 0 => format!("counted, {} more than {named}", length(d)),
            d => format!("counted, {} less than {named}", length(-d)),
        }
    }

    fn day_chart(
        &self,
        day: &Day,
        sessions: &[Session],
        t: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let now = self.core.read(cx).now.as_ref().map(|n| n.at);
        let now = now.filter(|n| self.day == 0 && day.at.contains(n));
        if sessions.is_empty() && now.is_none() {
            return div()
                .py(px(34.))
                .text_color(t.soft)
                .child("Nothing recorded. Hope it was a good one.")
                .into_any_element();
        }
        let work = sessions.iter().map(|s| s.at.clone());
        // Leave a little of the day ahead of now.
        let ahead = now.map(|n| n..n + HOUR);
        let (shown, step) = days::hours(&day.at, work.chain(ahead));
        let long = (shown.end - shown.start) as f32;
        let part = move |at: i64| ((at - shown.start) as f32 / long).clamp(0., 1.);
        let height = Thick::BIG.height() + 36.;
        let shown = shown.clone();

        let lines = (0..=(shown.end - shown.start) / step).map(|i| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .w(px(1.))
                .left(relative(part(shown.start + i * step)))
                .bg(t.rule)
        });
        let bounds = self.chart.clone();
        let measured = canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {})
            .absolute()
            .size_full();
        let bars = self.bars("day", sessions, &shown, Thick::BIG, 18., cx);
        let pointer = self.pointer.map(|at| {
            let ms = shown.start + (at * long) as i64;
            // Five minutes is as fine as a pointer can point.
            let ms = (ms + 150_000).div_euclid(300_000) * 300_000;
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(relative(at))
                .w(px(1.))
                .bg(white(0.45))
                .child(
                    div()
                        .absolute()
                        .top(px(-20.))
                        .left(px(-40.))
                        .w(px(80.))
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .px(px(7.))
                                .rounded(px(6.))
                                .bg(white(1.))
                                .text_color(rgb(INK))
                                .text_size(px(12.5))
                                .line_height(px(19.))
                                .font_weight(kit::semibold())
                                .whitespace_nowrap()
                                .child(time::clock(ms)),
                        ),
                )
        });
        let marker = now.map(|n| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(relative(part(n)))
                .ml(px(-1.))
                .w(px(2.))
                .bg(white(1.))
                .child(
                    div()
                        .absolute()
                        .left(px(-4.))
                        .top(px(-3.))
                        .size(px(10.))
                        .rounded_full()
                        .bg(white(1.)),
                )
        });
        div()
            .child(
                div()
                    .id("day-chart")
                    .relative()
                    .h(px(height))
                    .child(measured)
                    .children(lines)
                    .children(bars)
                    .children(marker)
                    .children(pointer)
                    .on_mouse_move(cx.listener(|shell, moved: &gpui::MouseMoveEvent, _, cx| {
                        let b = shell.chart.get();
                        if b.contains(&moved.position) {
                            let at = (moved.position.x - b.origin.x) / b.size.width;
                            shell.pointer = Some(at.clamp(0., 1.));
                            cx.notify();
                        }
                    }))
                    .on_hover(cx.listener(|shell, inside: &bool, _, cx| {
                        if !inside {
                            shell.pointer = None;
                            cx.notify();
                        }
                    })),
            )
            .child(hour_labels(shown, step, t.soft).mt(px(8.)))
            .into_any_element()
    }

    /// Sessions along one line of time. Each can be pressed, and says what it is under the pointer.
    fn bars(
        &self,
        place: &'static str,
        sessions: &[Session],
        shown: &Range<i64>,
        thick: Thick,
        above: f32,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let long = (shown.end - shown.start).max(1) as f32;
        let open = self.open.as_ref().filter(|_| self.shown).map(Session::key);
        let seen = |s: &&Session| s.at.end > shown.start && s.at.start < shown.end;
        sessions
            .iter()
            .filter(seen)
            .enumerate()
            .map(|(i, s)| {
                let from = s.at.start.max(shown.start);
                let to = s.at.end.min(shown.end);
                let (left, wide) = (
                    (from - shown.start) as f32 / long,
                    (to - from) as f32 / long,
                );
                let id = SharedString::from(format!("{place}-{}-{}", s.at.start, s.project));
                let pieces: Arc<[_]> = s.pieces.as_slice().into();
                let span = from..to;
                let on = open.as_ref() == Some(&s.key());
                let (chosen, height) = (s.clone(), thick.height());
                div()
                    .id(id.clone())
                    .role(Role::Button)
                    .aria_label(said(s))
                    .tab_index(0)
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(relative(left))
                    .w(relative(wide))
                    .min_w(px(6.))
                    .rounded(px(if above > 0. { 12. } else { 6. }))
                    .cursor_pointer()
                    .when(on, |d| d.bg(white(0.12)))
                    .hover(|d| d.bg(white(0.08)))
                    .focus_visible(kit::ring(white(1.)))
                    .when(!self.shown, |d| d.tooltip(kit::tip(tip_lines(s))))
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.show_session(chosen.clone(), window, cx)
                    }))
                    .child(
                        div()
                            .absolute()
                            .top(px(above))
                            .left_0()
                            .right_0()
                            .h(px(height))
                            .with_animation(
                                id,
                                Animation::new(Duration::from_millis(
                                    520 + 45 * (i as u64).min(10),
                                ))
                                .with_easing(kit::out),
                                move |d, grown| {
                                    let (pieces, span) = (pieces.clone(), span.clone());
                                    d.child(
                                        canvas(
                                            |_, _, _| (),
                                            move |b, _, window, _| {
                                                draw::stretch(
                                                    window, b, thick, &pieces, &span, grown,
                                                )
                                            },
                                        )
                                        .size_full(),
                                    )
                                },
                            ),
                    )
                    .into_any_element()
            })
            .collect()
    }

    /// Seven days as columns: you up from the line, your agent beside you and down below it when alone.
    fn columns(&self, days: &[Day], today: usize, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        const TALL: f32 = 250.;
        const HALF: f32 = 32.;
        const OVERLAP: f32 = 15.;
        let up = days
            .iter()
            .map(|d| d.clock.counted())
            .max()
            .unwrap_or(0)
            .max(3 * HOUR);
        let down = days
            .iter()
            .map(|d| d.clock.alone)
            .max()
            .unwrap_or(0)
            .max(HOUR / 2);
        let scale = (TALL - 26.) / (up + down) as f32;
        let zero = down as f32 * scale;
        let first = today + 1 - self.week * 7 - days.len();
        let columns = days.iter().enumerate().map(|(i, d)| {
            let c = d.clock;
            let (you, both, alone) = (
                c.counted() as f32 * scale,
                c.tandem as f32 * scale,
                c.alone as f32 * scale,
            );
            let back = today - (first + i);
            let grow = |name: &str, height: f32| {
                (
                    SharedString::from(format!("{name}-{i}")),
                    SpringAnimation::new(GROW).to(height).from(0.),
                )
            };
            let (agent_id, agent) = grow("column-agent", both + alone);
            let (you_id, up) = grow("column-you", you);
            let (both_id, shared) = grow("column-both", both);
            // Where tandem fills your whole column, its corner is as round as yours.
            let corner = (HALF / 2. - (you - both)).clamp(0., OVERLAP);
            let pair = div()
                .relative()
                .w(px(HALF * 2. - OVERLAP))
                .h(px(TALL))
                .child(
                    div()
                        .absolute()
                        .right_0()
                        .w(px(HALF))
                        .bottom(px(zero - alone))
                        .rounded(px(3.))
                        .bg(rgb(YELLOW))
                        .with_spring(agent_id, agent, |d, h: f32| d.h(px(h.max(0.)))),
                )
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .w(px(HALF))
                        .bottom(px(zero))
                        .rounded_t(px((HALF / 2.).min(you)))
                        .bg(rgb(PINK))
                        .with_spring(you_id, up, |d, h: f32| d.h(px(h.max(0.)))),
                )
                .child(
                    div()
                        .absolute()
                        .right_0()
                        .left(px(HALF - OVERLAP))
                        .w(px(OVERLAP))
                        .bottom(px(zero))
                        .rounded_tr(px(corner))
                        .bg(rgb(ORANGE))
                        .with_spring(both_id, shared, |d, h: f32| d.h(px(h.max(0.)))),
                );
            div()
                .id(("column", i))
                .role(Role::Button)
                .aria_label(day_said(d))
                .tab_index(0)
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.))
                .rounded(px(14.))
                .cursor_pointer()
                .hover(|d| d.bg(white(0.07)))
                .focus_visible(kit::ring(white(1.)))
                .when(!self.shown, |b| b.tooltip(kit::tip(day_tip(d))))
                .on_click(cx.listener(move |shell, _, _, cx| shell.show_day(back, cx)))
                .child(
                    div()
                        .relative()
                        .w_full()
                        .h(px(TALL))
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .bottom(px(zero))
                                .h(px(1.))
                                .bg(white(0.25)),
                        )
                        .child(pair)
                        .child(
                            div()
                                .absolute()
                                .bottom(px(zero + you + 4.))
                                .left_0()
                                .right_0()
                                .text_center()
                                .text_size(px(14.))
                                .font_weight(kit::semibold())
                                .when(you < 1., |d| d.text_color(t.soft))
                                .child(length(c.counted())),
                        ),
                )
                .child(
                    div()
                        .pb(px(6.))
                        .text_size(px(14.))
                        .text_color(t.soft)
                        .child(time::short(d.at.start)),
                )
        });
        div()
            .flex()
            .gap(px(10.))
            .children(columns)
            .into_any_element()
    }

    /// The whole month, a small logo for each day.
    fn month(&self, all: &[Day], t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let most = |c: Clock| c.counted().max(c.tandem + c.alone);
        let most = all.iter().map(|d| most(d.clock)).max().unwrap_or(0);
        let lead = all.first().map_or(0, |d| time::weekday_index(d.at.start));
        let names = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
        let cells: Vec<Option<(usize, &Day)>> = std::iter::repeat_n(None, lead)
            .chain(all.iter().enumerate().map(Some))
            .collect();
        let last = all.len().saturating_sub(1);
        let week = |i: usize, week: &[Option<(usize, &Day)>], cx: &mut Context<Self>| {
            let mut row = div().flex().gap(px(8.));
            for n in 0..7 {
                let cell = div().flex_1();
                row = row.child(match week.get(n).copied().flatten() {
                    None => cell.into_any_element(),
                    Some((at, d)) => cell
                        .id(("month-day", at))
                        .role(Role::Button)
                        .aria_label(day_said(d))
                        .tab_index(0)
                        .relative()
                        .pt(px(16.))
                        .pb(px(6.))
                        .px(px(4.))
                        .rounded(px(10.))
                        .cursor_pointer()
                        .hover(|d| d.bg(white(0.07)))
                        .when(at == last, |d| d.bg(white(0.06)))
                        .focus_visible(kit::ring(white(1.)))
                        .when(!self.shown, |b| b.tooltip(kit::tip(day_tip(d))))
                        .child(
                            div()
                                .absolute()
                                .top(px(4.))
                                .left(px(9.))
                                .text_size(px(13.))
                                .line_height(px(16.))
                                .text_color(t.soft)
                                .child(match time::day_of_month(d.at.start) {
                                    1 => time::day_month(d.at.start),
                                    n => n.to_string(),
                                }),
                        )
                        .child(draw::day_mark(d.clock, most).w_full().h(px(46.)))
                        .on_click(cx.listener(move |shell, _, _, cx| shell.show_day(last - at, cx)))
                        .into_any_element(),
                });
            }
            kit::enter(("month-week", i), i as u32, row)
        };
        let rows: Vec<_> = cells
            .chunks(7)
            .enumerate()
            .map(|(i, w)| week(i, w, cx))
            .collect();
        div()
            .max_w(px(920.))
            .mx_auto()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(div().flex().gap(px(8.)).children(names.map(|n| {
                div()
                    .flex_1()
                    .text_center()
                    .text_size(px(14.))
                    .text_color(t.soft)
                    .child(n)
            })))
            .children(rows)
            .into_any_element()
    }

    fn rows(
        &self,
        place: &'static str,
        sessions: Vec<Session>,
        t: Theme,
        cx: &mut Context<Self>,
    ) -> Vec<impl IntoElement + use<>> {
        let open = self.open.as_ref().filter(|_| self.shown).map(Session::key);
        sessions
            .into_iter()
            .map(|s| {
                let on = open.as_ref() == Some(&s.key());
                let id = SharedString::from(format!("{place}-row-{}-{}", s.at.start, s.project));
                let counted = s.clock.counted();
                let (long, under) = match counted {
                    0 => (s.clock.alone, "not counted"),
                    _ => (counted, s.kind().said()),
                };
                let mut when = time::between(s.at.start, s.at.end);
                if !s.agents.is_empty() {
                    when = format!("{when}, {}", s.agent_names());
                }
                div()
                    .id(id)
                    .role(Role::Button)
                    .aria_label(said(&s))
                    .tab_index(0)
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .px(px(12.))
                    .py(px(10.))
                    .mx(px(-12.))
                    .rounded(px(10.))
                    .cursor_pointer()
                    .when(on, |d| d.bg(t.card))
                    .hover(move |d| d.bg(t.card))
                    .focus_visible(kit::ring(t.ink))
                    .child(draw::mark(19., s.kind().into(), 0., t.mute))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(kit::semibold())
                                    .child(s.project.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(13.5))
                                    .line_height(px(19.))
                                    .text_color(t.mute)
                                    .child(when),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_end()
                            .child(number(length(long), 17.))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .line_height(px(18.))
                                    .text_color(t.mute)
                                    .child(under),
                            ),
                    )
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.show_session(s.clone(), window, cx)
                    }))
            })
            .collect()
    }

    pub fn sessions(&mut self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let Some(h) = self.core.read(cx).history.clone() else {
            return self.waiting("Sessions", t, cx);
        };
        let days = days::week(&h.days, self.week);
        let Some(first) = days.first() else {
            return self.waiting("Sessions", t, cx);
        };
        let start = first.at.start;
        let all = days::sessions(&h, days);
        let from = days::shared_hours(days, &all);
        let newest = h.days.len() - self.week * 7;

        let lines: Vec<_> = days
            .iter()
            .enumerate()
            .map(|(i, d)| {
                let back = h.days.len() - 1 - (newest - days.len() + i);
                let shown = d.at.start + from * HOUR..d.at.end;
                let of_day = days::sessions(&h, std::slice::from_ref(d));
                let bars = self.bars("week", &of_day, &shown, Thick::SLIM, 0., cx);
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .py(px(9.))
                    .when(i > 0, |d| d.border_t_1().border_color(t.rule))
                    .child(
                        div()
                            .id(("week-day", i))
                            .role(Role::Button)
                            .aria_label(day_said(d))
                            .tab_index(0)
                            .w(px(62.))
                            .flex_none()
                            .rounded(px(6.))
                            .text_color(t.soft)
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .cursor_pointer()
                            .hover(|d| d.text_color(white(1.)))
                            .focus_visible(kit::ring(white(1.)))
                            .child(time::short(d.at.start))
                            .on_click(cx.listener(move |shell, _, _, cx| shell.show_day(back, cx))),
                    )
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .h(px(Thick::SLIM.height()))
                            .children(bars),
                    )
                    .child(
                        div()
                            .w(px(74.))
                            .flex()
                            .justify_end()
                            .child(number(length(d.clock.counted()), 16.)),
                    )
            })
            .collect();
        let hero = div()
            .px(px(30.))
            .pt(px(18.))
            .pb(px(18.))
            .rounded(px(16.))
            .bg(t.hero)
            .text_color(white(1.))
            .children(lines)
            .child(div().mt(px(4.)).ml(px(78.)).mr(px(90.)).child(hour_labels(
                start + from * HOUR..start + 24 * HOUR,
                if from == 0 { 6 * HOUR } else { 4 * HOUR },
                t.soft,
            )));

        let kept: Vec<Session> = all
            .into_iter()
            .filter(|s| self.filter.is_none_or(|k| s.kind() == k))
            .collect();
        let clock: Clock = kept.iter().map(|s| s.clock).sum();
        let sum = match self.filter {
            Some(Kind::Alone) => clock.alone,
            _ => clock.counted(),
        };
        let shell = cx.weak_entity();
        let filters = kit::segmented(
            "filter",
            vec![
                choice(None, "All", 46.),
                choice(Some(Kind::Tandem), "In tandem", 92.),
                choice(Some(Kind::You), "Just you", 82.),
                choice(Some(Kind::Alone), "Agent alone", 104.),
            ],
            self.filter,
            t,
            move |filter, _, cx| {
                let _ = shell.update(cx, |shell, cx| {
                    shell.filter = filter;
                    shell.shown = false;
                    cx.notify();
                });
            },
        );
        let mut list = kit::card(t).px(px(24.)).py(px(18.)).child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .mb(px(10.))
                .child(filters)
                .child(kit::figure("filter-total", length(sum), 20.)),
        );
        if kept.is_empty() {
            list = list.child(empty("No sessions like that here.", t));
        }
        for d in days.iter().rev() {
            let of_day: Vec<Session> = kept
                .iter()
                .filter(|s| d.at.contains(&s.at.start))
                .cloned()
                .collect();
            if of_day.is_empty() {
                continue;
            }
            list = list
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .pt(px(16.))
                        .pb(px(4.))
                        .child(
                            div()
                                .font_weight(kit::semibold())
                                .child(time::date(d.at.start)),
                        )
                        .child(
                            div()
                                .text_color(t.mute)
                                .child(format!("{} counted", length(d.clock.counted()))),
                        ),
                )
                .children(self.rows("list", of_day, t, cx));
        }
        div()
            .child(
                header("Sessions".to_owned())
                    .child(
                        div()
                            .mr(px(8.))
                            .text_color(t.mute)
                            .child(week_title(days, self.week)),
                    )
                    .children(self.steps(t, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(18.))
                    .child(kit::enter("sessions-hero", 0, hero))
                    .child(kit::enter("sessions-list", 1, div().child(list))),
            )
            .into_any_element()
    }

    pub fn leaderboard(&mut self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let core = self.core.read(cx);
        let paired = core.now.as_ref().is_none_or(|n| n.paired);
        let mut card = kit::card(t).px(px(24.)).py(px(14.));
        if !paired {
            card =
                card.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(empty("Sign this computer in to see the leaderboard.", t))
                        .child(kit::button("sign-in", "Sign in", Tone::Main, t).on_click(
                            cx.listener(|shell, _, _, cx| {
                                shell.section = crate::app::Section::Computer;
                                shell.go(Page::Settings, cx);
                            }),
                        )),
                );
        } else {
            card = match core.board(self.period) {
                None => card.child(empty("Fetching the board", t)),
                Some(Err(said)) => card.child(empty(said.clone(), t)),
                Some(Ok(board)) if board.rows.is_empty() => {
                    card.child(empty("Nobody has counted time yet. A fresh board.", t))
                }
                Some(Ok(board)) => {
                    let top = board
                        .rows
                        .iter()
                        .map(|r| r.counted)
                        .max()
                        .unwrap_or(1)
                        .max(1);
                    let place = self.period as usize;
                    let rows = board.rows.iter().enumerate().map(|(i, r)| {
                        let first = r.name.chars().next().unwrap_or('?');
                        div()
                            .flex()
                            .items_center()
                            .gap(px(14.))
                            .px(px(12.))
                            .py(px(11.))
                            .mx(px(-12.))
                            .rounded(px(10.))
                            .when(r.me, |d| d.bg(t.card))
                            .child(
                                number(r.rank.to_string(), 16.)
                                    .w(px(30.))
                                    .text_color(t.mute),
                            )
                            .child(
                                div()
                                    .size(px(30.))
                                    .flex_none()
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(t.card)
                                    .when(r.me, |d| d.bg(rgb(PINK)).text_color(rgb(INK)))
                                    .child(number(first.to_uppercase().to_string(), 13.)),
                            )
                            .child(
                                div()
                                    .w(px(150.))
                                    .flex_none()
                                    .truncate()
                                    .font_weight(kit::semibold())
                                    .child(r.name.clone()),
                            )
                            .child(div().flex_1().child(kit::meter(
                                SharedString::from(format!("board-{place}-{i}")),
                                r.counted as f32 / top as f32,
                                if r.me { rgb(PINK).into() } else { t.rest },
                                gpui::transparent_black(),
                                10.,
                                5.,
                            )))
                            .child(
                                div()
                                    .w(px(84.))
                                    .flex_none()
                                    .flex()
                                    .justify_end()
                                    .child(number(length(r.counted), 16.)),
                            )
                    });
                    card.children(rows)
                }
            };
        }
        let left_out = matches!(core.board(self.period), Some(Ok(b)) if !b.joined) && paired;
        let shell = cx.weak_entity();
        let periods = kit::segmented(
            "period",
            vec![
                choice(Period::Week, "This week", 92.),
                choice(Period::Month, "30 days", 80.),
            ],
            self.period,
            t,
            move |period, _, cx| {
                let _ = shell.update(cx, |shell, cx| shell.board(period, cx));
            },
        );
        div()
            .child(header("Leaderboard".to_owned()).child(periods))
            .child(kit::enter("board", 0, div().child(card)))
            .child(
                div()
                    .mt(px(14.))
                    .ml(px(2.))
                    .text_size(px(14.))
                    .text_color(t.mute)
                    .child(match left_out {
                        true => "Counted up to yesterday. You're not on it, and joining is a choice you make in your account on the website.",
                        false => "Counted up to yesterday.",
                    }),
            )
            .into_any_element()
    }
}

fn projects(sessions: &[Session], t: Theme) -> Div {
    let all = days::projects(sessions);
    let most = all.first().map_or(1, |p| p.1).max(1);
    let card = kit::card(t)
        .px(px(24.))
        .py(px(20.))
        .child(kit::heading("Projects", 17.).mb(px(6.)));
    if all.is_empty() {
        return card.child(empty("No counted time yet.", t));
    }
    card.children(all.into_iter().take(8).map(|(name, counted)| {
        let part = counted as f32 / most as f32;
        let id = SharedString::from(format!("project-{name}"));
        labelled(name, length(counted), t).child(kit::meter(
            id,
            part,
            rgb(PINK).into(),
            t.card,
            8.,
            4.,
        ))
    }))
}

fn agents(sessions: &[Session], t: Theme) -> Div {
    let all = days::agents(sessions);
    let card = kit::card(t)
        .px(px(24.))
        .py(px(20.))
        .child(kit::heading("Agents", 17.).mb(px(6.)));
    if all.is_empty() {
        return card.child(empty("No agent runs.", t));
    }
    card.children(all.into_iter().take(8).map(|a| {
        let said = format!("{} of {} with you", length(a.with_you), length(a.ran));
        let id = SharedString::from(format!("agent-{}", a.source));
        let part = a.with_you as f32 / a.ran as f32;
        labelled(agent_name(&a.source), said, t).child(kit::meter(
            id,
            part,
            rgb(ORANGE).into(),
            t.card,
            8.,
            3.,
        ))
    }))
}

fn labelled(name: String, value: String, t: Theme) -> Div {
    div().py(px(8.)).text_size(px(14.5)).child(
        div()
            .flex()
            .justify_between()
            .gap(px(14.))
            .mb(px(5.))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(kit::semibold())
                    .child(name),
            )
            .child(div().flex_none().text_color(t.mute).child(value)),
    )
}

fn week_title(days: &[Day], back: usize) -> String {
    match (back, days) {
        (0, _) => "Last 7 days".to_owned(),
        (_, [only]) => time::day_month(only.at.start),
        (_, [first, .., last]) => format!(
            "{} to {}",
            time::day_month(first.at.start),
            time::day_month(last.at.start)
        ),
        _ => String::new(),
    }
}

/// What a session is, for anyone who can't see it.
fn said(s: &Session) -> String {
    let when = time::between(s.at.start, s.at.end);
    let c = s.clock;
    match c.counted() {
        0 => format!(
            "{}, {when}. Agent alone {}, not counted",
            s.project,
            length(c.alone)
        ),
        counted => format!(
            "{}, {when}. {} counted, {} of it in tandem. Agent alone {}",
            s.project,
            length(counted),
            length(c.tandem),
            length(c.alone)
        ),
    }
}

fn tip_lines(s: &Session) -> Vec<SharedString> {
    let c = s.clock;
    let mut last = match c.counted() {
        0 => format!("{} agent alone", length(c.alone)),
        counted => format!("{} counted", length(counted)),
    };
    if c.tandem > 0 {
        last = format!("{last}, {} in tandem", length(c.tandem));
    }
    vec![
        s.project.clone().into(),
        time::between(s.at.start, s.at.end).into(),
        last.into(),
    ]
}

fn day_said(d: &Day) -> String {
    let c = d.clock;
    format!(
        "{}: {} counted, {} in tandem, {} agent alone",
        time::date(d.at.start),
        length(c.counted()),
        length(c.tandem),
        length(c.alone)
    )
}

fn day_tip(d: &Day) -> Vec<SharedString> {
    let c = d.clock;
    let mut lines = vec![
        time::date(d.at.start).into(),
        format!("{} counted", length(c.counted())).into(),
    ];
    if c.tandem + c.alone > 0 {
        lines.push(format!("agent ran {}", length(c.tandem + c.alone)).into());
    }
    lines
}
