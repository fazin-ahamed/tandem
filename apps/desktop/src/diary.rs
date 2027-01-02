// SPDX-License-Identifier: AGPL-3.0-only
//! Sessions, kept like a diary: a stream for each day on the same hours, and the session you press opens under its day.

use crate::app::{Shell, asleep, hour_labels, number, pals};
use crate::days;
use crate::draw::{self, Stream, Thick};
use crate::hills;
use crate::kit::{self, Tone, choice};
use crate::pages::{empty, flowing, header, said, week_title};
use crate::recorder::{Day, Kind, Session, agent_logo, agent_name};
use crate::theme::{ORANGE, PINK, Theme, YELLOW};
use crate::time::{self, length};
use gpui::{
    AnyElement, Context, Div, Role, SharedString, Window, deferred, div, prelude::*, px, relative,
    rgb,
};
use std::ops::Range;

/// The column that names each day.
const WHEN: f32 = 144.;
/// How big the two of them are, and the room they take side by side.
const PAL: f32 = 43.;
const PAIR: f32 = PAL * 1.75;

impl Shell {
    pub fn sessions(&mut self, t: Theme, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(h) = self.core.read(cx).history.clone() else {
            return self.waiting("Sessions", t, cx);
        };
        let days = days::week(&h.days, self.week);
        let (Some(first), Some(last)) = (days.first(), days.last()) else {
            return self.waiting("Sessions", t, cx);
        };
        let now = self.core.read(cx).now.as_ref().map(|n| n.at);
        let now = now.filter(|n| last.at.contains(n));
        let all = days::sessions(&h, days);
        let (hours, step) = days::shared_hours(days, &all, now);

        let mut names: Vec<String> = all.iter().map(|s| s.project.clone()).collect();
        names.sort_by_key(|n| n.to_lowercase());
        names.dedup();
        // A project that isn't in the days shown can't be the one picked.
        let only = self.project.clone().filter(|p| names.contains(p));
        let filter = self.filter;
        let lit = |s: &Session| {
            filter.is_none_or(|k| s.kind() == k) && only.as_ref().is_none_or(|p| *p == s.project)
        };
        let said = match all.len() {
            0 => "Nothing recorded in these days.".to_owned(),
            many => format!(
                "{} counted in {many} {}",
                length(days::total(days).counted()),
                if many == 1 { "session" } else { "sessions" }
            ),
        };
        let none = !all.is_empty() && !all.iter().any(lit);

        let narrow = window.viewport_size().width < px(1060.);
        let rows: Vec<_> = days
            .iter()
            .rev()
            .map(|d| {
                let mut of_day = days::sessions(&h, std::slice::from_ref(d));
                // First to last, so the names run the same way as the water above them.
                of_day.reverse();
                let now = now.filter(|n| d.at.contains(n));
                let shown = d.at.start + hours.start..d.at.start + hours.end;
                self.diary_day(d, of_day, &lit, shown, now, narrow, t, cx)
            })
            .collect();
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
        let start = first.at.start;
        let ruler = div().ml(px(WHEN)).mt(px(22.)).mb(px(2.)).child(hour_labels(
            start + hours.start..start + hours.end,
            step,
            t.mute,
        ));
        div()
            .child(
                header("Sessions".to_owned())
                    .mb(px(2.))
                    .child(
                        div()
                            .mr(px(8.))
                            .text_color(t.mute)
                            .child(week_title(days, self.week)),
                    )
                    .children(self.steps(t, cx)),
            )
            .child(div().text_color(t.mute).child(said))
            .child(
                div()
                    .mt(px(18.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(filters)
                    .when(names.len() > 1, |d| {
                        d.child(self.which_project(names, only, t, cx))
                    }),
            )
            .when(none, |d| {
                d.child(empty("No sessions like that here.", t).pb_0())
            })
            .child(ruler)
            .children(rows)
            .into_any_element()
    }

    /// One project or all of them.
    fn which_project(
        &self,
        names: Vec<String>,
        only: Option<String>,
        t: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        const ALL: &str = "All projects";
        let label = SharedString::from(only.clone().unwrap_or_else(|| ALL.to_owned()));
        let button = kit::button("project", "", Tone::Plain, t)
            .aria_label(format!("Project: {label}"))
            .aria_expanded(self.choosing)
            .h(px(40.))
            .w(px(184.))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .child(div().ml(px(10.)).child(kit::icon("down", 14., t.ink)))
            .on_click(cx.listener(|shell, _, _, cx| {
                shell.choosing = true;
                cx.notify();
            }));
        let options = std::iter::once(None).chain(names.into_iter().map(Some));
        let options = options.enumerate().map(|(i, name)| {
            let on = name == only;
            let label = SharedString::from(name.clone().unwrap_or_else(|| ALL.to_owned()));
            div()
                .id(("project-option", i))
                .role(Role::MenuItem)
                .aria_label(label.clone())
                .tab_index(0)
                .px(px(10.))
                .py(px(6.))
                .rounded(px(8.))
                .text_size(px(14.5))
                .cursor_pointer()
                .when(on, |d| d.bg(t.card).font_weight(kit::semibold()))
                .hover(move |s| s.bg(t.card))
                .focus_visible(kit::ring(t.ink))
                .child(div().truncate().child(label))
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.project = name.clone();
                    shell.choosing = false;
                    shell.shown = false;
                    cx.notify();
                }))
        });
        let menu = div()
            .id("projects")
            .role(Role::Menu)
            .occlude()
            .max_h(px(320.))
            .overflow_y_scroll()
            .p(px(5.))
            .bg(t.panel)
            .border_1()
            .border_color(t.line)
            .rounded(px(13.))
            .shadow_lg()
            .children(options)
            .on_mouse_down_out(cx.listener(|shell, _, _, cx| {
                shell.choosing = false;
                cx.notify();
            }));
        // It lies over the button, so a press outside it is never also a press on the button.
        let menu = div()
            .absolute()
            .top_0()
            .right_0()
            .w(px(230.))
            .child(kit::enter("project-menu", 0, div().child(menu)));
        div()
            .relative()
            .flex_none()
            .child(button)
            .when(self.choosing, |d| d.child(deferred(menu)))
    }

    /// One day: its stream, a name under it for each session, and the one that's open. A past day with nothing on it is
    /// a thin line of calm water.
    #[allow(clippy::too_many_arguments)]
    fn diary_day(
        &self,
        day: &Day,
        all: Vec<Session>,
        lit: &impl Fn(&Session) -> bool,
        shown: Range<i64>,
        now: Option<i64>,
        narrow: bool,
        t: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let calm = all.is_empty() && now.is_none();
        let thick = if calm { Thick::CALM } else { Thick::DAY };
        let seen: Vec<Session> = all.iter().filter(|s| lit(s)).cloned().collect();
        let open = self.open.as_ref().filter(|_| self.shown).map(Session::key);
        let opened = seen.iter().find(|s| Some(s.key()) == open);
        let bright = |s: &&Session| opened.is_none_or(|o| o.key() == s.key()) && lit(s);
        let (work, faint) = all.iter().partition::<Vec<_>, _>(bright);
        let pieces = |of: Vec<&Session>| of.into_iter().map(|s| s.pieces.clone()).collect();
        let stream = Stream {
            work: pieces(work),
            faint: pieces(faint),
            shown: shown.clone(),
            thick,
            after: 0.,
            ink: t.ink,
        };
        let water = flowing(
            format!("diary-{}", day.at.start),
            move |window, b, grown| hills::stream(window, b, &stream, now, t, grown),
        );
        // Hills have a marker instead of the two of them.
        let two = now.filter(|_| !t.furry).map(|now| {
            let part = (now - shown.start) as f32 / (shown.end - shown.start).max(1) as f32;
            let yours: Vec<_> = all.iter().flat_map(|s| s.pieces.clone()).collect();
            // The space before them gives way, so late in the day they stay on the page.
            div()
                .absolute()
                .inset_0()
                .flex()
                .child(div().w(relative(part.clamp(0., 1.))))
                .child(div().relative().flex_none().w(px(PAIR)).child(pals(
                    0.,
                    thick,
                    PAL,
                    asleep(&yours, now),
                    false,
                )))
        });
        let name = match now {
            Some(_) => "Today".to_owned(),
            None => time::weekday(day.at.start),
        };
        let date = div()
            .text_size(px(14.))
            .text_color(t.mute)
            .child(time::day_month(day.at.start));
        let when = div().w(px(WHEN)).flex_none().pr(px(12.));
        let when = match calm {
            true => when
                .flex()
                .flex_col()
                .child(div().text_color(t.mute).child(name)),
            false => when
                .pt(px(6.))
                .child(kit::heading(name, 20.))
                .when(!all.is_empty(), |d| {
                    d.child(
                        div()
                            .flex()
                            .gap(px(4.))
                            .mt(px(2.))
                            .text_size(px(14.))
                            .text_color(t.mute)
                            .child(number(length(day.clock.counted()), 14.).text_color(t.ink))
                            .child("counted"),
                    )
                })
                .child(date),
        };
        let bars = self.bars("diary", &seen, &shown, t, cx);
        let visits: Vec<_> = seen
            .iter()
            .map(|s| self.visit(s, open.as_ref() == Some(&s.key()), t, cx))
            .collect();
        let card = opened.map(|s| {
            let id = SharedString::from(format!("open-{}-{}", s.at.start, s.project));
            kit::enter(id, 0, div().pt(px(8.)).child(opened_card(s, narrow, t, cx)))
        });
        div()
            .flex()
            .py(px(if calm { 5. } else { 14. }))
            .when(calm, |d| d.items_center())
            .child(when)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .relative()
                            .h(px(thick.height()))
                            .children(bars)
                            .child(water)
                            .children(two),
                    )
                    .when(!visits.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(4.))
                                .mt(px(4.))
                                .mx(px(-10.))
                                .children(visits),
                        )
                    })
                    .children(card),
            )
    }

    fn visit(&self, s: &Session, on: bool, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let chosen = s.clone();
        let long = match s.clock.counted() {
            0 => s.clock.alone,
            counted => counted,
        };
        div()
            .id(SharedString::from(format!(
                "visit-{}-{}",
                s.at.start, s.project
            )))
            .role(Role::Button)
            .aria_label(said(s))
            .aria_expanded(on)
            .tab_index(0)
            .flex()
            .items_center()
            .gap(px(9.))
            .h(px(38.))
            .max_w_full()
            .px(px(10.))
            .rounded(px(10.))
            .cursor_pointer()
            .when(on, |d| d.bg(t.card))
            .hover(move |d| d.bg(t.card))
            .focus_visible(kit::ring(t.ink))
            .child(draw::mark(15., s.kind().into(), 0., t.mute))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(kit::semibold())
                    .child(s.project.clone()),
            )
            .child(div().flex_none().text_color(t.mute).child(length(long)))
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.show_session(chosen.clone(), window, cx)
            }))
            .into_any_element()
    }
}

/// An open session: how long it was, and who was there.
fn opened_card(s: &Session, narrow: bool, t: Theme, cx: &mut Context<Shell>) -> Div {
    let c = s.clock;
    let (big, under) = match (c.counted(), s.kind()) {
        (0, _) => (c.alone, "agent alone, not counted"),
        (all, Kind::You) if c.alone == 0 => (all, "counted, just you"),
        (all, _) if c.you + c.alone == 0 => (all, "counted, all in tandem"),
        (all, _) => (all, "counted"),
    };
    let kinds = [
        ("Just you", c.you, PINK, 6.),
        ("In tandem", c.tandem, ORANGE, 3.),
        ("Agent alone", c.alone, YELLOW, 2.),
    ];
    let kinds: Vec<_> = kinds.into_iter().filter(|k| k.1 > 0).collect();
    let key = (kinds.len() > 1).then(|| {
        let each = kinds.into_iter().map(|(name, long, color, round)| {
            div()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .text_size(px(14.))
                        .text_color(t.mute)
                        .child(div().size(px(11.)).rounded(px(round)).bg(rgb(color)))
                        .child(name),
                )
                .child(number(length(long), 18.).mt(px(2.)))
        });
        div()
            .mt(px(16.))
            .flex()
            .flex_wrap()
            .gap(px(26.))
            .children(each)
    });
    let agents = s.agents.iter().map(|a| {
        let name = agent_name(&a.source);
        div()
            .flex()
            .items_center()
            .gap(px(11.))
            .child(kit::logo(agent_logo(&a.source, ""), &name, 38.))
            .child(
                div()
                    .child(div().font_weight(kit::semibold()).child(name))
                    .child(
                        div()
                            .text_size(px(14.))
                            .line_height(px(18.))
                            .text_color(t.mute)
                            .child(format!("ran {}", length(a.ran))),
                    ),
            )
    });
    let agents = (!s.agents.is_empty()).then(|| {
        div()
            .flex()
            .flex_wrap()
            .content_start()
            .gap(px(20.))
            .when(!narrow, |d| d.flex_1().pt(px(4.)))
            .children(agents)
    });
    kit::card(t)
        .px(px(26.))
        .pt(px(18.))
        .pb(px(26.))
        .child(
            div()
                .flex()
                .items_start()
                .justify_between()
                .gap(px(12.))
                .child(
                    div()
                        .min_w_0()
                        .child(kit::heading(s.project.clone(), 21.).truncate())
                        .child(
                            div()
                                .text_size(px(14.))
                                .text_color(t.mute)
                                .child(time::between(s.at.start, s.at.end)),
                        ),
                )
                .child(
                    kit::icon_button("close-session", "close", "Close", true, t)
                        .mr(px(-10.))
                        .on_click(cx.listener(|shell, _, window, cx| shell.close(window, cx))),
                ),
        )
        .child(
            div()
                .mt(px(14.))
                .flex()
                .gap(px(if narrow { 22. } else { 48. }))
                .when(narrow, |d| d.flex_col())
                .child(
                    div()
                        .when(!narrow, |d| d.flex_1())
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .items_end()
                                .gap(px(8.))
                                .mb(px(14.))
                                .child(kit::heading(length(big), 46.).line_height(px(46.)))
                                .child(div().pb(px(5.)).text_color(t.mute).child(under)),
                        )
                        .child(draw::split(c, c.counted() + c.alone).w_full().h(px(16.)))
                        .children(key),
                )
                .children(agents),
        )
}
