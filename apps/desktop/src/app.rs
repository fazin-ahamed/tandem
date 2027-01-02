// SPDX-License-Identifier: AGPL-3.0-only
//! The main window: the sidebar, the page beside it, and one session in a sheet over the right edge.

use crate::core::{Core, UPDATE};
use crate::draw::{self, Stream, Thick, Who};
use crate::hills;
use crate::kit::{self, Tone};
use crate::recorder::{HOUR, Kind, Period, Piece, Session, agent_name};
use crate::theme::{FONT, Theme, theme};
use crate::{chrome, time};
use gpui::{
    AnimationExt, AnyElement, App, Bounds, Context, Div, Entity, FocusHandle, KeyDownEvent, Pixels,
    Render, Role, ScrollHandle, SharedString, SpringAnimation, SpringConfig, Window, actions,
    canvas, deferred, div, point, prelude::*, px, relative, svg,
};
use std::cell::Cell;
use std::rc::Rc;

actions!(tandem, [NextControl, PreviousControl, CloseWindow, Quit]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Home,
    Sessions,
    Leaderboard,
    Settings,
}

impl Page {
    const ALL: [(Page, &'static str, &'static str); 4] = [
        (Page::Home, "Home", "home"),
        (Page::Sessions, "Sessions", "sessions"),
        (Page::Leaderboard, "Leaderboard", "leaderboard"),
        (Page::Settings, "Settings", "settings"),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Day,
    Week,
    Month,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Computer,
    Tools,
}

pub struct Shell {
    pub core: Entity<Core>,
    pub page: Page,
    pub view: View,
    /// Days back from today, on Home.
    pub day: usize,
    /// Blocks of seven days back, on Home's week and on Sessions.
    pub week: usize,
    pub filter: Option<Kind>,
    /// The only project Sessions shows, if one was picked, and whether it's being picked now.
    pub project: Option<String>,
    pub choosing: bool,
    pub period: Period,
    pub section: Section,
    /// The open session: in the sheet on Home, where it stays while the sheet slides away, and under its day on
    /// Sessions.
    pub open: Option<Session>,
    pub shown: bool,
    pub pausing: bool,
    pub unpairing: bool,
    /// The step of the first welcome, while it is shown, and whether that was decided.
    pub welcome: Option<usize>,
    pub greeted: bool,
    /// Where the pointer is along today's chart, from 0 to 1.
    pub pointer: Option<f32>,
    pub chart: Rc<Cell<Bounds<Pixels>>>,
    scroll: ScrollHandle,
    focus: FocusHandle,
    sheet_focus: FocusHandle,
    back_to: Option<FocusHandle>,
}

impl Shell {
    pub fn new(core: Entity<Core>, window: &mut Window, cx: &mut Context<Self>) -> Shell {
        cx.observe(&core, |shell, core, cx| {
            // A session that is still running grows while its sheet is open.
            if let Some(open) = &shell.open
                && let Some(history) = &core.read(cx).history
                && let Some(grown) = history.sessions.iter().find(|s| s.key() == open.key())
            {
                shell.open = Some(grown.clone());
            }
            shell.greet(cx);
            cx.notify();
        })
        .detach();
        core.update(cx, |core, cx| core.watch(cx));
        let watched = core.downgrade();
        cx.on_release(move |_, cx| {
            let _ = watched.update(cx, |core, _| core.unwatch());
        })
        .detach();
        cx.observe_window_appearance(window, |_, _, cx| crate::theme::follow(cx))
            .detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Shell {
            core,
            page: Page::Home,
            view: View::Day,
            day: 0,
            week: 0,
            filter: None,
            project: None,
            choosing: false,
            period: Period::Week,
            section: Section::Computer,
            open: None,
            shown: false,
            pausing: false,
            unpairing: false,
            welcome: None,
            greeted: crate::welcome::done(),
            pointer: None,
            chart: Rc::default(),
            scroll: ScrollHandle::new(),
            focus,
            sheet_focus: cx.focus_handle(),
            back_to: None,
        }
    }

    pub fn go(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.page != page {
            self.scroll.set_offset(point(px(0.), px(0.)));
        }
        self.page = page;
        self.shown = false;
        self.pausing = false;
        self.choosing = false;
        self.unpairing = false;
        self.week = 0;
        match page {
            Page::Leaderboard => self.board(self.period, cx),
            Page::Settings => self.core.update(cx, |core, cx| core.look_for_tools(cx)),
            Page::Home => (self.day, self.view) = (0, View::Day),
            Page::Sessions => {}
        }
        cx.notify();
    }

    pub fn board(&mut self, period: Period, cx: &mut Context<Self>) {
        self.period = period;
        self.core
            .update(cx, |core, cx| core.fetch_board(period, cx));
        cx.notify();
    }

    /// Shows one day on Home.
    pub fn show_day(&mut self, back: usize, cx: &mut Context<Self>) {
        self.go(Page::Home, cx);
        self.day = back;
        self.scroll.set_offset(point(px(0.), px(0.)));
    }

    pub fn show_session(&mut self, s: Session, window: &mut Window, cx: &mut Context<Self>) {
        if self.shown && self.open.as_ref().is_some_and(|o| o.key() == s.key()) {
            return self.close(window, cx);
        }
        if !self.shown || self.page == Page::Sessions {
            self.back_to = window.focused(cx);
        }
        if self.page == Page::Sessions {
            self.open = Some(s);
            self.shown = true;
            return cx.notify();
        }
        // The whole session, even when a day's page showed only its part of one that ran past midnight.
        let history = self.core.read(cx).history.clone();
        let whole = history.and_then(|h| {
            let same = |w: &&Session| {
                w.project == s.project && w.at.start <= s.at.start && w.at.end >= s.at.end
            };
            h.sessions.iter().find(same).cloned()
        });
        self.open = Some(whole.unwrap_or(s));
        self.shown = true;
        self.pointer = None;
        window.focus(&self.sheet_focus, cx);
        cx.notify();
    }

    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shown = false;
        let back = self.back_to.take().unwrap_or_else(|| self.focus.clone());
        window.focus(&back, cx);
        cx.notify();
    }

    /// How far back Home can go in this view, in its own steps.
    pub fn farthest(&self, cx: &App) -> usize {
        let days = self
            .core
            .read(cx)
            .history
            .as_ref()
            .map_or(1, |h| h.days.len().max(1));
        match (self.page, self.view) {
            (Page::Home, View::Day) => days - 1,
            (Page::Home, View::Month) => 0,
            _ => days.div_ceil(7) - 1,
        }
    }

    pub fn step(&mut self, back: bool, cx: &mut Context<Self>) {
        let most = self.farthest(cx);
        let at = match (self.page, self.view) {
            (Page::Home, View::Day) => &mut self.day,
            _ => &mut self.week,
        };
        *at = if back {
            (*at + 1).min(most)
        } else {
            at.saturating_sub(1)
        };
        self.shown = false;
        self.pointer = None;
        cx.notify();
    }

    fn key(&mut self, press: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let held = press.keystroke.modifiers;
        if held.control || held.alt || held.platform {
            return;
        }
        if self.welcome.is_some() {
            return match press.keystroke.key.as_str() {
                "left" => self.welcome_step(true, cx),
                "right" => self.welcome_step(false, cx),
                _ => {}
            };
        }
        let dated = matches!(self.page, Page::Home | Page::Sessions);
        match press.keystroke.key.as_str() {
            "escape" if self.pausing => self.pausing = false,
            "escape" if self.choosing => self.choosing = false,
            "escape" if self.shown => self.close(window, cx),
            "left" if dated => self.step(true, cx),
            "right" if dated => self.step(false, cx),
            "d" if self.page == Page::Home => self.view = View::Day,
            "w" if self.page == Page::Home => self.view = View::Week,
            "m" if self.page == Page::Home => self.view = View::Month,
            _ => return,
        }
        cx.notify();
    }

    fn sidebar(&self, t: Theme, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let at = Page::ALL.iter().position(|p| p.0 == self.page).unwrap_or(0);
        let thumb = div()
            .absolute()
            .left_0()
            .right_0()
            .h(px(40.))
            .rounded(px(10.))
            .bg(t.panel)
            .with_spring(
                "nav-thumb",
                SpringAnimation::new(kit::SPRING).to(at as f32 * 42.),
                |d, y| d.top(px(y)),
            );
        let links = Page::ALL.into_iter().map(|(page, name, icon)| {
            let on = page == self.page;
            div()
                .id(name)
                .role(Role::Link)
                .aria_label(name)
                .aria_selected(on)
                .tab_index(0)
                .group("link")
                .relative()
                .flex()
                .items_center()
                .gap(px(12.))
                .h(px(40.))
                .px(px(11.))
                .rounded(px(10.))
                .cursor_pointer()
                .text_color(if on { t.ink } else { t.mute })
                .font_weight(if on {
                    kit::semibold()
                } else {
                    gpui::FontWeight::MEDIUM
                })
                .hover(move |s| s.text_color(t.ink))
                .focus_visible(kit::ring(t.ink))
                .child(kit::icon(icon, 18., if on { t.ink } else { t.mute }))
                .child(name)
                .on_click(cx.listener(move |shell, _, _, cx| shell.go(page, cx)))
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(236.))
            .h_full()
            .px(px(16.))
            .pb(px(16.))
            .border_r_1()
            .border_color(t.line)
            .child(chrome::drag(window).h(px(chrome::above_logo(window))))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(10.))
                    .pb(px(30.))
                    .child(draw::mark(23., Kind::Tandem.into(), 0., t.mute))
                    .child(
                        svg()
                            .path("wordmark.svg")
                            .w(px(75.))
                            .h(px(23.))
                            .text_color(t.ink),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(thumb)
                    .children(links),
            )
            .child(div().flex_1())
            .children(update_offer(&self.core, t, cx).map(|offer| {
                let card = offer.p(px(14.)).mb(px(16.)).bg(t.panel).rounded(px(16.));
                kit::enter("update", 0, card)
            }))
            .child(self.live(t, cx))
            .child(self.sent(t, cx))
    }

    /// Who is working now, with a way to pause it.
    fn live(&self, t: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let core = self.core.read(cx);
        let now = core.now.as_ref();
        let current = now.and_then(|n| n.current.as_ref());
        let paused = now.and_then(|n| n.paused);
        let agent = current.and_then(|c| c.agent.as_deref());
        let project = current.and_then(|c| c.project.clone());
        let (title, under) = match (core.silent.is_some(), paused, current.is_some(), agent) {
            (true, ..) => (
                "Recorder not answering".to_owned(),
                "See Settings".to_owned(),
            ),
            (_, Some(until), ..) => (
                "Paused".to_owned(),
                match until {
                    Some(at) => format!("until {}", time::clock(at)),
                    None => "until you resume".to_owned(),
                },
            ),
            (_, _, true, Some(a)) => (
                format!("You and {}", agent_name(a)),
                project.map_or(String::new(), |p| format!("on {p}")),
            ),
            (_, _, true, None) => (
                "Just you".to_owned(),
                project.map_or(String::new(), |p| format!("on {p}")),
            ),
            _ => ("Nobody".to_owned(), "Ready for you".to_owned()),
        };
        let working = current.is_some() && paused.is_none();
        let who = Who {
            you: working,
            agent: working && agent.is_some(),
        };
        let is_paused = paused.is_some();
        // The two halves slide together when your agent joins you.
        let apart = if who.agent { 0. } else { 34. };
        let logo = div()
            .flex()
            .justify_center()
            .w(px(42.))
            .flex_none()
            .with_spring(
                "live-mark",
                SpringAnimation::new(SpringConfig::new(120., 14., 1.)).to(apart),
                move |d, x| d.child(draw::mark(20., who, x, t.mute)),
            );
        let toggle = kit::icon_button(
            "pause",
            if is_paused { "play" } else { "pause" },
            if is_paused {
                "Resume recording"
            } else {
                "Pause recording"
            },
            now.is_some(),
            t,
        )
        .when(now.is_some(), |d| {
            d.on_click(cx.listener(move |shell, _, _, cx| {
                if is_paused {
                    shell.core.update(cx, |core, cx| core.resume(cx));
                    shell.go(Page::Home, cx);
                } else {
                    shell.pausing = !shell.pausing;
                    cx.notify();
                }
            }))
        });
        div()
            .relative()
            .flex()
            .items_center()
            .gap(px(10.))
            .pl(px(4.))
            .pb(px(12.))
            .child(logo)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(13.5))
                    .line_height(px(18.))
                    .child(
                        div()
                            .line_clamp(2)
                            .font_weight(kit::semibold())
                            .child(title),
                    )
                    .child(div().truncate().text_color(t.mute).child(under)),
            )
            .child(toggle)
            .when(self.pausing, |d| {
                let core = self.core.clone();
                let menu = pause_menu("side-pause", t, {
                    let shell = cx.weak_entity();
                    move |minutes, _, cx| {
                        core.update(cx, |core, cx| core.pause(minutes, cx));
                        let _ = shell.update(cx, |shell, cx| {
                            shell.pausing = false;
                            cx.notify();
                        });
                    }
                })
                .on_mouse_down_out(cx.listener(|shell, _, _, cx| {
                    shell.pausing = false;
                    cx.notify();
                }));
                d.child(deferred(
                    div()
                        .absolute()
                        .bottom(px(66.))
                        .left_0()
                        .right_0()
                        .child(kit::enter("pause-menu", 0, div().child(menu))),
                ))
            })
    }

    /// This computer, and when it last sent its hours.
    fn sent(&self, t: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let core = self.core.read(cx);
        let now = core.now.as_ref();
        let name = now.map_or("This computer".to_owned(), |n| n.computer.clone());
        let sent = now.map_or("Settings".to_owned(), sent);
        let trouble = now.is_some_and(|n| n.problem.is_some());
        div()
            .id("this-computer")
            .role(Role::Link)
            .aria_label("This computer's settings")
            .tab_index(0)
            .flex()
            .items_center()
            .gap(px(11.))
            .px(px(10.))
            .pt(px(13.))
            .pb(px(2.))
            .border_t_1()
            .border_color(t.line)
            .cursor_pointer()
            .focus_visible(kit::ring(t.ink))
            .child(kit::icon("computer", 20., t.mute))
            .child(
                div()
                    .min_w_0()
                    .text_size(px(14.))
                    .line_height(px(19.))
                    .child(div().truncate().font_weight(kit::semibold()).child(name))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.))
                            .text_color(if trouble { t.red } else { t.mute })
                            .child(sent),
                    ),
            )
            .on_click(cx.listener(|shell, _, _, cx| {
                shell.section = Section::Computer;
                shell.go(Page::Settings, cx);
            }))
    }

    fn sheet(&self, t: Theme, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.shown && self.page != Page::Sessions;
        let content = self.open.as_ref().map(|s| self.session(s, t, cx));
        let sheet = div()
            .id("sheet")
            .role(Role::Dialog)
            .aria_label("Session")
            .track_focus(&self.sheet_focus)
            .occlude()
            .size_full()
            .overflow_y_scroll()
            .px(px(24.))
            .pt(px(18.))
            .pb(px(26.))
            .bg(t.panel)
            .border_1()
            .border_color(t.line)
            .rounded(px(24.))
            .shadow_2xl()
            .children(content);
        div()
            .absolute()
            .top(px(chrome::height(window).max(14.)))
            .bottom(px(14.))
            .w(px(392.))
            .with_spring(
                "sheet-slide",
                SpringAnimation::new(SpringConfig::new(300., 34., 1.)).to(shown),
                move |d, phase| {
                    let gone = 1. - phase.0;
                    d.right(px(14. - gone * 430.))
                        .when(shown || gone < 0.99, |d| d.child(sheet))
                },
            )
    }

    fn session(&self, s: &Session, t: Theme, cx: &mut Context<Self>) -> Div {
        let counted = s.clock.counted();
        let (big, under) = match counted {
            0 => (s.clock.alone, "agent alone, not counted"),
            _ => (counted, "counted"),
        };
        let stream = Stream {
            work: vec![s.pieces.clone()],
            faint: Vec::new(),
            shown: s.at.clone(),
            thick: Thick::SHEET,
            after: 0.,
            ink: t.ink,
        };
        let fact = |lead: Option<Kind>, name: String, value: String| {
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .py(px(11.))
                .border_t_1()
                .border_color(t.line)
                .children(lead.map(|k| draw::mark(18., k.into(), 0., t.mute)))
                .child(div().flex_1().child(name))
                .child(div().font_weight(kit::semibold()).child(value))
        };
        let why = match s.kind() {
            Kind::Alone => format!(
                "{} worked without any typing or prompts from you, so none of it counts.",
                s.agent_names()
            ),
            Kind::You => "You were active here, so that's what counts.".to_owned(),
            Kind::Tandem => "You were active here, so that's what counts. Time in tandem is \
                             already inside it and is never added twice."
                .to_owned(),
        };
        div()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .child(kit::heading(s.project.clone(), 20.).min_w_0().truncate())
                    .child(
                        kit::icon_button("close-sheet", "close", "Close", true, t)
                            .on_click(cx.listener(|shell, _, window, cx| shell.close(window, cx))),
                    ),
            )
            .child(
                div()
                    .text_color(t.mute)
                    .child(time::date(s.at.start))
                    .child(time::between(s.at.start, s.at.end)),
            )
            .child(div().mt(px(24.)).mb(px(4.)).child(kit::figure(
                "sheet-figure",
                time::length(big),
                52.,
            )))
            .child(div().text_color(t.mute).child(under))
            .child(
                div()
                    .mt(px(22.))
                    .mb(px(12.))
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |b, _, window, _| hills::stream(window, b, &stream, None, t, 1.),
                        )
                        .w_full()
                        .h(px(Thick::SHEET.height())),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .mt(px(8.))
                            .text_size(px(13.5))
                            .text_color(t.mute)
                            .child(time::clock(s.at.start))
                            .child(time::clock(s.at.end)),
                    ),
            )
            .child(fact(
                Some(Kind::You),
                "Just you".into(),
                time::length(s.clock.you),
            ))
            .child(fact(
                Some(Kind::Tandem),
                "In tandem".into(),
                time::length(s.clock.tandem),
            ))
            .child(fact(
                Some(Kind::Alone),
                "Agent alone".into(),
                time::length(s.clock.alone),
            ))
            .children(s.agents.iter().map(|a| {
                let ran = format!("ran {}", time::length(a.ran));
                fact(None, agent_name(&a.source), ran)
            }))
            .child(
                div()
                    .mt(px(14.))
                    .text_size(px(14.5))
                    .line_height(px(21.))
                    .text_color(t.mute)
                    .child(why),
            )
    }
}

/// Says there is a newer Tandem, until you take it or put it off.
pub fn update_offer(core: &Entity<Core>, t: Theme, cx: &App) -> Option<Div> {
    let update = core.read(cx).offers()?;
    let under = match core.read(cx).busy(UPDATE) {
        true => "Tandem opens again by itself.".to_owned(),
        false => format!("Tandem {}", update.version),
    };
    let said = div().child(kit::heading("Update available", 16.)).child(
        div()
            .text_size(px(13.5))
            .line_height(px(19.))
            .text_color(t.mute)
            .child(under),
    );
    Some(
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(said)
            .child(update_buttons(core, true, t, cx)),
    )
}

/// Takes the update, or puts it off for a day.
pub fn update_buttons(core: &Entity<Core>, later: bool, t: Theme, cx: &App) -> Div {
    let busy = core.read(cx).busy(UPDATE);
    let label = if busy { "Updating" } else { "Update" };
    let (install, put_off) = (core.clone(), core.clone());
    div()
        .flex()
        .flex_wrap()
        .gap(px(6.))
        .child(
            kit::button("update-now", label, Tone::Main, t)
                .flex_grow(1.)
                .when(busy, |b| b.opacity(0.55))
                .on_click(move |_, _, cx| install.update(cx, |core, cx| core.install(cx))),
        )
        .when(later && !busy, |d| {
            d.child(
                kit::button("update-later", "Remind me later", Tone::Plain, t)
                    .flex_grow(1.)
                    .on_click(move |_, _, cx| put_off.update(cx, |core, cx| core.remind_later(cx))),
            )
        })
}

/// The middle of a page with nothing on it: the two of them, what's going on, and what you can do about it.
pub fn blank(
    awake: bool,
    title: impl Into<SharedString>,
    under: impl Into<SharedString>,
    act: Option<AnyElement>,
    t: Theme,
) -> Div {
    let under = under.into();
    div()
        .flex()
        .flex_col()
        .items_center()
        .text_center()
        .pt(px(64.))
        .pb(px(40.))
        .child(crate::settings::pair(awake, t))
        .child(kit::heading(title, 25.).mt(px(14.)))
        .when(!under.is_empty(), |d| {
            d.child(
                div()
                    .mt(px(4.))
                    .max_w(px(440.))
                    .text_color(t.mute)
                    .child(under),
            )
        })
        .children(act.map(|act| div().mt(px(20.)).child(act)))
}

/// Synced 1 min ago, or why not.
pub fn sent(now: &crate::recorder::Now) -> String {
    match (now.paired, &now.problem, now.sent) {
        (false, ..) => "Not signed in".to_owned(),
        (_, Some(_), _) => "Couldn't sync".to_owned(),
        (_, _, Some(at)) => format!("Synced {}", time::ago(at, now.at)),
        _ => "Nothing sent yet".to_owned(),
    }
}

/// How long to pause for.
pub fn pause_menu(
    id: &'static str,
    t: Theme,
    pick: impl Fn(Option<u32>, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<Div> {
    let pick = Rc::new(pick);
    let choices = [
        (Some(30), "30 minutes"),
        (Some(60), "1 hour"),
        (Some(120), "2 hours"),
        (None, "Until I resume"),
    ];
    div()
        .id(id)
        .role(Role::Menu)
        .occlude()
        .p(px(5.))
        .bg(t.panel)
        .border_1()
        .border_color(t.line)
        .rounded(px(13.))
        .shadow_lg()
        .child(
            div()
                .px(px(10.))
                .pt(px(6.))
                .pb(px(4.))
                .text_size(px(13.))
                .text_color(t.mute)
                .child("Pause for"),
        )
        .children(
            choices
                .into_iter()
                .enumerate()
                .map(|(i, (minutes, label))| {
                    let pick = pick.clone();
                    div()
                        .id((id, i))
                        .role(Role::MenuItem)
                        .aria_label(label)
                        .tab_index(0)
                        .flex()
                        .items_center()
                        .h(px(34.))
                        .px(px(10.))
                        .rounded(px(8.))
                        .text_size(px(14.5))
                        .cursor_pointer()
                        .hover(move |s| s.bg(t.card))
                        .focus_visible(kit::ring(t.ink))
                        .child(label)
                        .on_click(move |_, window, cx| pick(minutes, window, cx))
                }),
        )
}

/// Asks what to do with work done while paused.
pub fn held_question(core: &Entity<Core>, t: Theme, narrow: bool, cx: &App) -> Option<Div> {
    let state = core.read(cx);
    let held = state.now.as_ref()?.held.as_ref()?;
    let long = time::length(held.counted);
    let since = time::clock(held.from).replace(' ', "\u{a0}");
    let who = match (&held.agent, &held.project) {
        (Some(a), Some(p)) => format!("With {} on {p}, since {since}.", agent_name(a)),
        (None, Some(p)) => format!("On {p}, since {since}."),
        _ => format!("Since {since}."),
    };
    let still = state.now.as_ref()?.paused.is_some();
    let title = match still {
        true => format!("You did {long} of work while paused"),
        false => format!("{long} of work from your pause is waiting"),
    };
    let does = |id, label: String, tone, act: fn(&mut Core, &mut Context<Core>)| {
        let core = core.clone();
        kit::button(id, label, tone, t)
            .on_click(move |_, _, cx| core.update(cx, act))
            .when(narrow, |b| b.flex_grow(1.).px(px(8.)))
    };
    Some(
        kit::card(t)
            .px(px(22.))
            .py(px(18.))
            .gap(px(14.))
            .when(!narrow, |d| d.flex_row().items_center())
            .child(
                div()
                    .flex_1()
                    .child(kit::heading(title, 17.))
                    .child(div().mt(px(3.)).text_color(t.mute).child(who))
                    .child(
                        div()
                            .text_size(px(13.5))
                            .text_color(t.mute)
                            .child("Only \"Leave it out\" deletes this work."),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .when(narrow, |d| d.flex_wrap())
                    .child(does(
                        "held-add",
                        format!("Count {long}"),
                        Tone::Main,
                        |c, cx| c.settle(true, cx),
                    ))
                    .child(does(
                        "held-drop",
                        "Leave it out".into(),
                        Tone::Bad,
                        |c, cx| c.settle(false, cx),
                    ))
                    .when(still, |d| {
                        d.child(does(
                            "held-keep",
                            "Keep paused".into(),
                            Tone::Plain,
                            |c, cx| c.keep_paused(cx),
                        ))
                    }),
            ),
    )
}

/// Whether you have stepped away: nothing from you in the last ten minutes.
pub fn asleep(pieces: &[Piece], now: i64) -> bool {
    let yours = pieces.iter().filter(|p| p.kind != Kind::Alone);
    yours.map(|p| p.at.end).max().unwrap_or(0) < now - HOUR / 6
}

/// The two of them, floating where the streams have got to.
pub fn pals(part: f32, thick: Thick, side: f32, asleep: bool, furry: bool) -> Div {
    let place = |left: f32, middle: f32| {
        div()
            .absolute()
            .left(px(left))
            .top(px(middle - side * 0.52))
    };
    let (first, second) = (
        thick.shore + thick.half / 2.,
        thick.shore + thick.half * 1.5 - thick.overlap,
    );
    div()
        .absolute()
        .top_0()
        .left(relative(part))
        .child(place(side * -0.14, first).child(draw::pal(
            if asleep { "you-asleep" } else { "you" },
            furry,
            side,
        )))
        .child(place(side * 0.72, second).child(draw::pal("agent", furry, side)))
}

/// The three kinds of time side by side.
pub fn kinds(clock: crate::recorder::Clock, size: f32, gap: f32, t: Theme) -> Div {
    let one = |kind: Kind, id: &'static str, ms: i64| {
        div()
            .flex()
            .flex_col()
            .child(draw::mark(
                size * 0.68,
                kind.into(),
                0.,
                t.mute.opacity(0.6),
            ))
            .child(
                div()
                    .mt(px(size * 0.36))
                    .child(kit::figure(id, time::length(ms), size)),
            )
            .child(
                div()
                    .text_size(px(14.))
                    .whitespace_nowrap()
                    .text_color(t.mute)
                    .child(kind.said()),
            )
    };
    div()
        .flex()
        .gap(px(gap))
        .child(one(Kind::You, "figure-you", clock.you))
        .child(one(Kind::Tandem, "figure-tandem", clock.tandem))
        .child(one(Kind::Alone, "figure-alone", clock.alone))
}

/// The hours written under a chart. The first and last keep inside it.
pub fn hour_labels(shown: std::ops::Range<i64>, step: i64, color: gpui::Hsla) -> Div {
    let count = (shown.end - shown.start) / step.max(HOUR);
    div()
        .relative()
        .h(px(20.))
        .text_size(px(14.))
        .line_height(px(20.))
        .text_color(color)
        .children((0..=count).map(|i| {
            let at = shown.start + i * step;
            let place = div().absolute().whitespace_nowrap().child(time::hour(at));
            match i {
                0 => place.left_0(),
                i if i == count => place.right_0(),
                // Centred on its line by a box of a known width.
                _ => place
                    .left(relative(i as f32 / count as f32))
                    .ml(px(-30.))
                    .w(px(60.))
                    .text_center(),
            }
        }))
}

impl Shell {
    fn root(&self, t: Theme, window: &Window, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        chrome::frame(window, t)
            .id("tandem")
            .key_context("Tandem")
            .track_focus(&self.focus)
            .on_action(|_: &NextControl, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousControl, window, cx| window.focus_prev(cx))
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .on_key_down(cx.listener(Self::key))
            .font_family(FONT)
            .text_size(px(15.5))
            .line_height(px(22.))
            .text_color(t.ink)
            .bg(t.page)
    }

    /// What went wrong or was done, over the bottom of the page, which begins at `left`.
    fn notice(&self, left: f32, t: Theme, cx: &App) -> Option<impl IntoElement + use<>> {
        let said = self.core.read(cx).notice.clone()?;
        let id = SharedString::from(format!("notice-{said}"));
        let said = div()
            .id("notice")
            .role(Role::Alert)
            .aria_label(said.clone())
            .max_w(px(560.))
            .px(px(16.))
            .py(px(11.))
            .rounded(px(12.))
            .bg(t.ink)
            .text_color(t.on_ink)
            .shadow_lg()
            .child(said);
        let row = div().flex().justify_center().child(said);
        Some(deferred(
            div()
                .absolute()
                .bottom(px(22.))
                .left(px(left))
                .right_0()
                .child(kit::enter(id, 0, row)),
        ))
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        let waits = !self.greeted && self.core.read(cx).silent.is_none();
        if self.welcome.is_some() || waits {
            let step = self.welcome.map(|step| self.welcoming(step, t, window, cx));
            return self
                .root(t, window, cx)
                .children(step)
                .children(self.notice(0., t, cx))
                .children(chrome::edges(window));
        }
        let page: AnyElement = match self.page {
            Page::Home => self.home(t, window, cx),
            Page::Sessions => self.sessions(t, window, cx),
            Page::Leaderboard => self.leaderboard(t, cx),
            Page::Settings => self.settings(t, window, cx),
        };
        let body = div()
            .flex()
            .flex_1()
            .min_h_0()
            .child(self.sidebar(t, window, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .children(chrome::bar(window, t))
                    .child(
                        div()
                            .id("page")
                            .role(Role::Main)
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .child(
                                div()
                                    .w_full()
                                    .max_w(px(1328.))
                                    .mx_auto()
                                    .px(px(if window.viewport_size().width < px(1060.) {
                                        28.
                                    } else {
                                        44.
                                    }))
                                    .pt(px(if chrome::height(window) > 0. { 6. } else { 30. }))
                                    .pb(px(56.))
                                    .child(page),
                            ),
                    ),
            );
        self.root(t, window, cx)
            .child(body)
            .child(self.sheet(t, window, cx))
            .children(self.notice(236., t, cx))
            .children(chrome::edges(window))
    }
}

/// A short length or number in the heavier type.
pub fn number(text: String, size: f32) -> Div {
    div()
        .font_weight(gpui::FontWeight::BOLD)
        .text_size(px(size))
        .whitespace_nowrap()
        .child(text)
}
