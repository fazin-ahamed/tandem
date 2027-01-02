// SPDX-License-Identifier: AGPL-3.0-only
//! Home and Leaderboard, and what the pages share.

use crate::app::{
    Page, Shell, View, asleep, blank, held_question, hour_labels, kinds, number, pals,
};
use crate::days;
use crate::draw::{self, Stream, Thick, Wake};
use crate::hills;
use crate::kit::{self, Tone, choice};
use crate::recorder::{Agent, Clock, Day, HOUR, History, Period, Session, agent_logo, agent_name};
use crate::theme::{INK, PINK, Theme};
use crate::time::{self, length};
use gpui::{
    Animation, AnimationExt, AnyElement, Bounds, Context, Div, Pixels, Role, SharedString,
    SpringAnimation, SpringConfig, Window, canvas, div, prelude::*, px, relative, rgb,
};
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

/// Room at the end of the day's stream for the two of them. Hills have a marker instead.
fn after(t: Theme) -> f32 {
    if t.furry { 0. } else { 124. }
}

/// A drawing that flows in once, when its id is new. `paint` is given how far along it is.
pub fn flowing(
    id: String,
    paint: impl Fn(&mut Window, Bounds<Pixels>, f32) + 'static,
) -> impl IntoElement {
    let paint = Arc::new(paint);
    div().absolute().inset_0().with_animation(
        SharedString::from(id),
        Animation::new(Duration::from_millis(700)),
        move |d, grown| {
            let paint = paint.clone();
            d.child(
                canvas(|_, _, _| (), move |b, _, window, _| paint(window, b, grown)).size_full(),
            )
        },
    )
}

/// The water a line of time is drawn on, its streams coming in from the left.
fn water(
    place: &'static str,
    sessions: &[Session],
    shown: &Range<i64>,
    thick: Thick,
    now: Option<i64>,
    t: Theme,
) -> impl IntoElement {
    let stream = Stream {
        work: sessions.iter().map(|s| s.pieces.clone()).collect(),
        faint: Vec::new(),
        shown: shown.clone(),
        thick,
        after: after(t),
        ink: t.ink,
    };
    flowing(
        format!("{place}-water-{}-{}", t.furry, shown.start),
        move |window, b, grown| hills::stream(window, b, &stream, now, t, grown),
    )
}

/// A page's title, with its controls at the far end.
pub fn header(title: String) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .min_h(px(42.))
        .mb(px(22.))
        .child(kit::heading(title, 32.).flex_1().min_w_0().truncate())
}

pub fn empty(text: impl Into<SharedString>, t: Theme) -> Div {
    div().py(px(14.)).text_color(t.mute).child(text.into())
}

impl Shell {
    pub fn steps(&self, t: Theme, cx: &mut Context<Self>) -> [AnyElement; 2] {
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

    pub fn waiting(&self, title: &str, t: Theme, cx: &Context<Self>) -> AnyElement {
        let page = div().child(header(title.to_owned()));
        let Some(said) = self.core.read(cx).silent.clone() else {
            return page
                .child(empty("Reading your hours", t))
                .into_any_element();
        };
        let core = self.core.clone();
        let again = kit::button("again", "Try again", Tone::Main, t)
            .on_click(move |_, _, cx| core.update(cx, |core, cx| core.watch_again(cx)))
            .into_any_element();
        let title = "The recorder isn't answering";
        page.child(blank(false, title, said, Some(again), t))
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
            View::Week => self.week_chart(days, today, t, cx),
            View::Month => self.month(&h.days, t, cx),
        };
        let hero = div()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .justify_between()
                    .gap_x(px(40.))
                    .gap_y(px(20.))
                    .mb(px(if self.view == View::Day { 6. } else { 26. }))
                    .child(
                        div()
                            .child(kit::figure("figure-total", length(clock.counted()), 96.))
                            .child(div().mt(px(6.)).text_color(t.mute).child(compared)),
                    )
                    .child(kinds(clock, 26., 38., t)),
            )
            .child(chart);

        let shown: Vec<Session> = sessions.iter().take(6).cloned().collect();
        let more = self.view != View::Day || sessions.len() > shown.len();
        let title = match self.view {
            View::Day => "Sessions",
            _ => "Latest sessions",
        };
        let week = match self.view {
            View::Day => self.day / 7,
            View::Week => self.week,
            View::Month => 0,
        };
        let all = more.then(|| {
            kit::button("all-sessions", "See all", Tone::Plain, t)
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.go(Page::Sessions, cx);
                    shell.week = week;
                }))
                .into_any_element()
        });
        let list = kit::open(title, all).map(|d| match shown.is_empty() {
            true => d.child(empty("Nothing here.", t)),
            false => d.children({
                let most = longest(&shown);
                self.rows("home", shown, most, 120., t, cx)
            }),
        });
        let side = projects(&sessions, t);
        let ponds = agents(&sessions, narrow, t);
        let held = held_question(&self.core, t, narrow, cx);
        let asks = held.is_some() && (self.core.read(cx).asks() || self.day == 0);

        let two = div().flex().gap(px(56.)).map(|d| match narrow {
            true => d.flex_col().gap(px(40.)).child(list).child(side),
            false => d
                .items_start()
                .child(
                    div()
                        .flex_basis(relative(0.6))
                        .flex_grow_1()
                        .min_w_0()
                        .child(list),
                )
                .child(
                    div()
                        .flex_basis(relative(0.4))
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
                    .gap(px(36.))
                    .children(
                        held.filter(|_| asks)
                            .map(|q| kit::enter("held", 0, div().child(q))),
                    )
                    .child(kit::enter("home-hero", 0, hero))
                    .children(ponds.map(|p| kit::enter("home-agents", 1, p)))
                    .when(!sessions.is_empty(), |d| {
                        d.child(kit::enter("home-lists", 2, div().child(two)))
                    })
                    .when(sessions.is_empty(), |d| {
                        let said = match self.day {
                            0 => "It shows up here as you work.",
                            _ => "A day off.",
                        };
                        d.child(
                            div()
                                .pt(px(20.))
                                .text_center()
                                .child(kit::heading("Nothing recorded", 25.))
                                .child(div().mt(px(4.)).text_color(t.mute).child(said)),
                        )
                    }),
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
                .text_color(t.mute)
                .child("Nothing recorded. Hope it was a good one.")
                .into_any_element();
        }
        let work = sessions.iter().map(|s| s.at.clone());
        // Leave a little of the day ahead of now.
        let ahead = now.map(|n| n..n + HOUR);
        let (shown, step) = days::hours(&day.at, work.chain(ahead));
        let long = (shown.end - shown.start) as f32;
        let part = move |at: i64| ((at - shown.start) as f32 / long).clamp(0., 1.);
        let bounds = self.chart.clone();
        let measured = canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {})
            .absolute()
            .size_full();
        let bars = self.bars("day", sessions, &shown, t, cx);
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
                .bg(t.ink.opacity(0.4))
                .child(
                    div()
                        .absolute()
                        .top(px(-4.))
                        .left(px(-40.))
                        .w(px(80.))
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .px(px(7.))
                                .rounded(px(6.))
                                .bg(t.ink)
                                .text_color(t.on_ink)
                                .text_size(px(12.5))
                                .line_height(px(19.))
                                .font_weight(kit::semibold())
                                .whitespace_nowrap()
                                .child(time::clock(ms)),
                        ),
                )
        });
        // Now, or where a day that's over left off.
        let last = sessions.iter().map(|s| s.at.end).max();
        let head = now.or(last).unwrap_or(shown.start);
        let pieces: Vec<_> = sessions.iter().flat_map(|s| s.pieces.clone()).collect();
        let away = now.is_none_or(|n| asleep(&pieces, n));
        div()
            .child(
                div()
                    .id("day-chart")
                    .relative()
                    .h(px(Thick::BIG.height()))
                    // What lights up under the pointer lies below the dots, so it never covers one.
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .right(px(after(t)))
                            .child(measured)
                            .children(bars),
                    )
                    .child(water("day", sessions, &shown, Thick::BIG, now, t))
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .right(px(after(t)))
                            .when(!t.furry, |d| {
                                d.child(pals(part(head), Thick::BIG, 72., away, false))
                            })
                            .children(pointer),
                    )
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
            .child(hour_labels(shown, step, t.mute).mt(px(4.)).mr(px(after(t))))
            .into_any_element()
    }

    /// Sessions along one line of time. Each can be pressed, and says what it is under the pointer.
    pub fn bars(
        &self,
        place: &'static str,
        sessions: &[Session],
        shown: &Range<i64>,
        t: Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let long = (shown.end - shown.start).max(1) as f32;
        let open = self.open.as_ref().filter(|_| self.shown).map(Session::key);
        let seen = |s: &&Session| s.at.end > shown.start && s.at.start < shown.end;
        sessions
            .iter()
            .filter(seen)
            .map(|s| {
                let from = s.at.start.max(shown.start);
                let to = s.at.end.min(shown.end);
                let (left, wide) = (
                    (from - shown.start) as f32 / long,
                    (to - from) as f32 / long,
                );
                let id = SharedString::from(format!("{place}-{}-{}", s.at.start, s.project));
                let on = open.as_ref() == Some(&s.key());
                let chosen = s.clone();
                div()
                    .id(id)
                    .role(Role::Button)
                    .aria_label(said(s))
                    .tab_index(0)
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(relative(left))
                    .w(relative(wide))
                    .min_w(px(6.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    // In the diary the other sessions fade instead, so the open one keeps its colours.
                    .when(on && place != "diary", |d| d.bg(t.ink.opacity(0.1)))
                    .hover(|d| d.bg(t.ink.opacity(0.06)))
                    .focus_visible(kit::ring(t.ink))
                    .when(!self.shown, |d| d.tooltip(kit::tip(tip_lines(s))))
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.show_session(chosen.clone(), window, cx)
                    }))
                    .into_any_element()
            })
            .collect()
    }

    /// Seven days as one stream: counted time rises above the line, and the agent's own hangs under it.
    fn week_chart(
        &self,
        days: &[Day],
        today: usize,
        t: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const TALL: f32 = 270.;
        const OVER: f32 = 38.;
        const UNDER: f32 = 18.;
        let most = |of: fn(&Clock) -> i64| days.iter().map(|d| of(&d.clock)).max().unwrap_or(0);
        let up = most(|c| c.counted()).max(3 * HOUR);
        let down = most(|c| c.alone).max(HOUR / 2);
        let scale = (TALL - OVER - UNDER) / (up + down) as f32;
        let line = OVER + up as f32 * scale;
        let first = today + 1 - self.week * 7 - days.len();
        let columns = days.iter().enumerate().map(|(i, d)| {
            let back = today - (first + i);
            div()
                .id(("column", i))
                .role(Role::Button)
                .aria_label(day_said(d))
                .tab_index(0)
                .relative()
                .flex_1()
                .h(px(TALL + 34.))
                .rounded(px(16.))
                .cursor_pointer()
                .hover(|d| d.bg(t.ink.opacity(0.06)))
                .focus_visible(kit::ring(t.ink))
                .when(!self.shown, |b| b.tooltip(kit::tip(day_tip(d))))
                .on_click(cx.listener(move |shell, _, _, cx| shell.show_day(back, cx)))
        });
        let labels = days.iter().map(|d| {
            let counted = d.clock.counted();
            div()
                .relative()
                .flex_1()
                .child(
                    div()
                        .absolute()
                        .top(px(line - counted as f32 * scale - 30.))
                        .left_0()
                        .right_0()
                        .text_center()
                        .font_weight(kit::semibold())
                        .when(counted < 60_000, |d| d.text_color(t.mute))
                        .child(length(counted)),
                )
                .child(
                    div()
                        .absolute()
                        .bottom(px(5.))
                        .left_0()
                        .right_0()
                        .text_center()
                        .text_size(px(14.))
                        .text_color(t.mute)
                        .child(time::short(d.at.start)),
                )
        });
        let stream = Wake {
            days: days.iter().map(|d| d.clock).collect(),
            line,
            scale,
            ink: t.ink,
        };
        let key = days.first().map_or(0, |d| d.at.start);
        let water = flowing(
            format!("week-wake-{}-{key}", t.furry),
            move |window, b, grown| hills::wake(window, b, &stream, t, grown),
        );
        div()
            .relative()
            // The column under the pointer lights up below the dots, and the words stay above them.
            .child(div().flex().children(columns))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(TALL))
                    .child(water),
            )
            .child(div().absolute().inset_0().flex().children(labels))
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
                        .hover(|d| d.bg(t.ink.opacity(0.06)))
                        .when(at == last, |d| d.bg(t.ink.opacity(0.05)))
                        .focus_visible(kit::ring(t.ink))
                        .when(!self.shown, |b| b.tooltip(kit::tip(day_tip(d))))
                        .child(
                            div()
                                .absolute()
                                .top(px(4.))
                                .left(px(9.))
                                .text_size(px(13.))
                                .line_height(px(16.))
                                .text_color(t.mute)
                                .child(match time::day_of_month(d.at.start) {
                                    1 => time::day_month(d.at.start),
                                    n => n.to_string(),
                                }),
                        )
                        .child(draw::day_mark(d.clock, most, t.off).w_full().h(px(46.)))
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
                    .text_color(t.mute)
                    .child(n)
            })))
            .children(rows)
            .into_any_element()
    }

    /// `most` is the time a bar as wide as its column stands for, and `wide` is that column.
    fn rows(
        &self,
        place: &'static str,
        sessions: Vec<Session>,
        most: i64,
        wide: f32,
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
                        draw::split(s.clock, most)
                            .w(px(wide))
                            .h(px(14.))
                            .flex_none(),
                    )
                    .child(
                        div()
                            .w(px(86.))
                            .flex_none()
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

    pub fn leaderboard(&mut self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let core = self.core.read(cx);
        let paired = core.now.as_ref().is_none_or(|n| n.paired);
        if !paired {
            let sign = kit::button("sign-in", "Sign in", Tone::Main, t)
                .on_click(cx.listener(|shell, _, _, cx| {
                    shell.section = crate::app::Section::Computer;
                    shell.go(Page::Settings, cx);
                }))
                .into_any_element();
            let title = "Sign in to see the board";
            return div()
                .child(header("Leaderboard".to_owned()))
                .child(blank(true, title, "", Some(sign), t))
                .into_any_element();
        }
        let card = {
            let card = div();
            match core.board(self.period) {
                None => card.children((0..6).map(|i| waiting_row(i, t))),
                Some(Err(said)) => {
                    let title = "The board didn't come through";
                    card.child(blank(false, title, said.clone(), None, t))
                }
                Some(Ok(board)) if board.rows.is_empty() => {
                    let under = "Nobody has counted time yet.";
                    card.child(blank(true, "A fresh board", under, None, t))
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
            }
        };
        let left_out = matches!(core.board(self.period), Some(Ok(b)) if !b.joined);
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

/// Where a row of the board will be.
fn waiting_row(i: usize, t: Theme) -> Div {
    let pill = |wide: f32, tall: f32| div().w(px(wide)).h(px(tall)).rounded_full().bg(t.card);
    div()
        .flex()
        .items_center()
        .gap(px(14.))
        .py(px(11.))
        .child(pill(30., 12.))
        .child(pill(30., 30.))
        .child(
            div()
                .w(px(150.))
                .child(pill(64. + (i * 37 % 60) as f32, 12.)),
        )
        .child(
            div()
                .flex_1()
                .child(pill(10., 10.).w(relative(0.9 - i as f32 * 0.13))),
        )
}

/// The longest of these sessions, with the time the agent worked alone.
fn longest(sessions: &[Session]) -> i64 {
    let long = |s: &Session| s.clock.counted() + s.clock.alone;
    sessions.iter().map(long).max().unwrap_or(0)
}

fn projects(sessions: &[Session], t: Theme) -> Div {
    let all = days::projects(sessions);
    let most = all.first().map_or(1, |p| p.1).max(1);
    let part = kit::open("Projects", None);
    if all.is_empty() {
        return part.child(empty("No counted time yet.", t));
    }
    part.children(all.into_iter().take(8).map(|(name, counted)| {
        let part = counted as f32 / most as f32;
        let id = SharedString::from(format!("project-{name}"));
        labelled(name, length(counted), t).child(kit::meter(id, part, rgb(PINK).into()))
    }))
}

/// Each agent as a pond: the longer it ran the fuller it is, orange as far up as you were there too.
fn agents(sessions: &[Session], narrow: bool, t: Theme) -> Option<Div> {
    let mut all = days::agents(sessions);
    all.truncate(8);
    let most = all.first()?.ran;
    let rows = all.len().div_ceil(if narrow { 3 } else { 4 });
    let rows = all.chunks(all.len().div_ceil(rows)).map(|row| {
        let tiles = row.iter().map(|a| pond(a, most, t));
        div().flex().gap(px(14.)).children(tiles)
    });
    let rows = div().flex().flex_col().gap(px(14.)).children(rows);
    Some(kit::open("Agents", None).child(rows))
}

fn pond(a: &Agent, most: i64, t: Theme) -> Div {
    const TALL: f32 = 124.;
    const TILE: f32 = 44.;
    let full = 0.24 + 0.46 * a.ran as f32 / most.max(1) as f32;
    let shared = a.with_you as f32 / a.ran.max(1) as f32;
    let name = agent_name(&a.source);
    let logo = agent_logo(&a.source, "");
    let (long, under) = match a.with_you {
        0 => (a.ran, "by itself, not counted".to_owned()),
        _ => (a.with_you, format!("with you, of {}", length(a.ran))),
    };
    // Named after the agent alone: the water moves on from where it stood when the time changes, and doesn't start over.
    let id = SharedString::from(format!("pond-{}", a.source));
    let rise = SpringAnimation::new(SpringConfig::new(70., 15., 1.));
    kit::card(t)
        .flex_1()
        .min_w_0()
        .child(
            div()
                .px(px(20.))
                .pt(px(18.))
                .child(
                    div()
                        .truncate()
                        .font_weight(kit::semibold())
                        .child(name.clone()),
                )
                .child(number(length(long), 30.).my(px(5.)))
                .child(
                    div()
                        .truncate()
                        .text_size(px(14.))
                        .text_color(t.mute)
                        .child(under),
                ),
        )
        .child(div().relative().h(px(TALL)).with_spring(
            id,
            rise.to(full).from(0.),
            move |d, full: f32| {
                let water = canvas(
                    |_, _, _| (),
                    move |b, _, window, _| hills::pond(window, b, full, shared, 24., t),
                );
                d.child(water.absolute().size_full()).child(
                    kit::logo(logo, &name, TILE)
                        .shadow_md()
                        .absolute()
                        .right(px(26.))
                        .bottom(px(TALL * full - TILE * 0.36)),
                )
            },
        ))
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

pub fn week_title(days: &[Day], back: usize) -> String {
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
pub fn said(s: &Session) -> String {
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
