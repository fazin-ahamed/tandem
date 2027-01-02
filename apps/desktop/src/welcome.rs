// SPDX-License-Identifier: AGPL-3.0-only
//! The first time Tandem opens. The two of them float down the window, further with every step.

use crate::app::{Page, Shell, pals};
use crate::draw::{self, Stream, Thick};
use crate::kit::{self, Tone};
use crate::recorder::{Kind, Piece};
use crate::theme::{self, Theme};
use crate::{chrome, settings};
use gpui::{
    AnimationExt, AnyElement, Context, Div, Role, SpringAnimation, SpringConfig, Window, canvas,
    div, prelude::*, px, svg,
};

const LOGIN: &str = "login";
const LAST: usize = 4;
/// How far along the water they are at each step.
const ALONG: [f32; LAST + 1] = [0.08, 0.27, 0.46, 0.65, 0.84];

fn file() -> Option<std::path::PathBuf> {
    Some(theme::folder()?.join("welcomed"))
}

/// Whether this was ever gone through on this computer.
pub fn done() -> bool {
    file().is_none_or(|f| f.exists())
}

fn remember() {
    let Some(file) = file() else { return };
    if let Some(folder) = file.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    let _ = std::fs::write(file, "");
}

/// The water with what the two of them have done so far on it.
fn river(step: usize, thick: Thick, t: Theme) -> impl IntoElement {
    // A day well spent: on your own, together, and the agent finishing something by itself.
    const DAY: [(i64, Kind); 5] = [
        (120, Kind::You),
        (330, Kind::Tandem),
        (420, Kind::You),
        (560, Kind::Alone),
        (1000, Kind::Tandem),
    ];
    let to = SpringAnimation::new(SpringConfig::new(26., 10., 1.)).to(ALONG[step]);
    div()
        .relative()
        .flex_none()
        .w_full()
        .h(px(thick.height()))
        .with_spring("welcome-river", to.from(0.), move |d, part: f32| {
            let reached = (part * 1000.) as i64;
            let mut from = 0;
            let mut work = Vec::new();
            for (to, kind) in DAY {
                let at = from..to.min(reached);
                from = to;
                if at.start < at.end {
                    work.push(Piece { at, kind });
                }
            }
            let stream = Stream {
                work: vec![work],
                faint: Vec::new(),
                shown: 0..1000,
                thick,
                after: 0.,
                ink: t.ink,
            };
            let water = canvas(
                |_, _, _| (),
                move |b, _, window, _| draw::stream(window, b, &stream, 1.),
            );
            // The furry two have arms, legs and tails to fit in.
            let side = thick.half * if t.furry { 2.3 } else { 1.45 };
            d.child(water.absolute().size_full())
                .child(pals(part, thick, side, false, t.furry))
        })
}

fn said(title: &'static str, under: &'static str, t: Theme) -> Div {
    div().child(kit::heading(title, 46.)).child(
        div()
            .mt(px(10.))
            .max_w(px(520.))
            .text_size(px(18.))
            .line_height(px(26.))
            .text_color(t.mute)
            .child(under),
    )
}

/// What each colour is, and whether it counts.
fn rules(t: Theme) -> Div {
    let rule = |kind: Kind, name: &'static str, under: &'static str| {
        kit::card(t)
            .flex_1()
            .min_w_0()
            .p(px(20.))
            .child(draw::mark(30., kind.into(), 0., t.mute.opacity(0.6)))
            .child(kit::heading(name, 19.).mt(px(16.)))
            .child(
                div()
                    .mt(px(2.))
                    .text_size(px(14.5))
                    .line_height(px(20.))
                    .text_color(t.mute)
                    .child(under),
            )
    };
    div()
        .flex()
        .gap(px(14.))
        .child(rule(Kind::You, "Just you", "Counts."))
        .child(rule(Kind::Tandem, "In tandem", "Counts once, not twice."))
        .child(rule(Kind::Alone, "Agent alone", "Shown, never counted."))
}

impl Shell {
    /// Decides once the recorder has first answered: only a computer with nothing on it yet is greeted.
    pub fn greet(&mut self, cx: &gpui::App) {
        let core = self.core.read(cx);
        let (Some(_), Some(history), false) = (&core.now, &core.history, self.greeted) else {
            return;
        };
        self.greeted = true;
        match history.sessions.is_empty() {
            true => self.welcome = Some(0),
            false => remember(),
        }
    }

    pub fn welcome_step(&mut self, back: bool, cx: &mut Context<Self>) {
        let Some(at) = self.welcome else { return };
        self.welcome = match (back, at) {
            (true, _) => Some(at.saturating_sub(1)),
            (_, LAST) => None,
            _ => Some(at + 1),
        };
        if self.welcome.is_none() {
            remember();
            self.go(Page::Home, cx);
        }
        if self.welcome == Some(3) {
            self.core.update(cx, |core, cx| core.look_for_tools(cx));
        }
        cx.notify();
    }

    pub fn welcoming(&self, step: usize, t: Theme, window: &Window, cx: &mut Context<Self>) -> Div {
        let low = window.viewport_size().height < px(720.);
        let core = self.core.read(cx);
        let paired = core.now.as_ref().is_some_and(|n| n.paired);
        let mut next = "Next";
        let content = match step {
            0 => {
                next = "Let's go";
                said(
                    "Hey, this is Tandem",
                    "It counts the hours you build, with your agents or on your own.",
                    t,
                )
            }
            1 => said(
                "Only your time counts",
                "So there's no point leaving an agent running all night.",
                t,
            )
            .child(rules(t).mt(px(28.))),
            2 if paired => said(
                "You're signed in",
                "Hours from this computer go to your account.",
                t,
            ),
            2 => {
                next = "Skip for now";
                let under = match core.busy(LOGIN) {
                    true => "Finish in the browser window that opened, then come back here.",
                    false => {
                        "Your hours show up on your account. Until you do, they stay on this computer."
                    }
                };
                said("Sign in with Hack Club", under, t)
            }
            3 => self.welcome_tools(low, t, cx),
            _ => {
                next = "Open Tandem";
                said("Pick a look", "You can change it in Settings.", t)
                    .child(self.look_cards(t, cx).mt(px(26.)))
            }
        };
        let signing = step == 2 && !paired;
        let big = |b: gpui::Stateful<Div>| b.h(px(46.)).px(px(22.)).text_size(px(16.));
        let code = signing.then(|| {
            big(kit::button("welcome-code", "Paste code", Tone::Plain, t))
                .on_click(cx.listener(|shell, _, _, cx| shell.paste_code(cx)))
        });
        let login = signing.then(|| {
            let waits = self.core.read(cx).busy(LOGIN);
            let label = match waits {
                true => "Waiting for your browser",
                false => "Sign in",
            };
            big(kit::button(LOGIN, label, Tone::Main, t))
                .when(waits, |b| b.opacity(0.55))
                .on_click(cx.listener(|shell, _, _, cx| {
                    let done = Some(settings::SIGNED_IN);
                    shell.core.update(cx, |core, cx| core.ask(LOGIN, done, cx))
                }))
        });
        let tone = if signing { Tone::Plain } else { Tone::Main };
        let quiet = |b: gpui::Stateful<Div>| b.bg(gpui::transparent_black()).px(px(14.));
        let on = big(kit::button(("welcome-next", step), next, tone, t))
            .when(signing, quiet)
            .on_click(cx.listener(|shell, _, _, cx| shell.welcome_step(false, cx)));
        let back = (step > 0).then(|| {
            quiet(big(kit::button(
                ("welcome-back", step),
                "Back",
                Tone::Plain,
                t,
            )))
            .on_click(cx.listener(|shell, _, _, cx| shell.welcome_step(true, cx)))
        });
        let buttons = div()
            .flex()
            .gap(px(10.))
            .mt(px(if low { 22. } else { 34. }))
            .children(login)
            .children(code)
            .child(on)
            .children(back);
        let logo = div()
            .absolute()
            .top(px(chrome::above_logo(window)))
            .left(px(26.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(draw::mark(23., Kind::Tandem.into(), 0., t.mute))
            .child(
                svg()
                    .path("wordmark.svg")
                    .w(px(75.))
                    .h(px(23.))
                    .text_color(t.ink),
            );
        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .children(chrome::bar(window, t))
            .child(logo)
            .child(
                div()
                    .id("welcome")
                    .role(Role::Main)
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .w_full()
                    .max_w(px(760.))
                    .mx_auto()
                    .px(px(40.))
                    .pt(px(24.))
                    .child(kit::enter(
                        ("welcome-step", step),
                        0,
                        div().child(content).child(buttons),
                    )),
            )
            .child(div().pb(px(if low { 8. } else { 40. })).child(river(
                step,
                if low { Thick::SHEET } else { Thick::BIG },
                t,
            )))
    }

    fn welcome_tools(&self, low: bool, t: Theme, cx: &mut Context<Self>) -> Div {
        const TITLE: &str = "Connect your tools";
        let core = self.core.read(cx);
        let now = core.now.as_ref().map_or(0, |n| n.at);
        let Some(tools) = core.tools.clone() else {
            return said(TITLE, "Looking for them.", t);
        };
        if tools.found.is_empty() {
            return said(
                TITLE,
                "No coding tools found yet. Install one and it shows up in Settings.",
                t,
            );
        }
        let off = tools.found.iter().filter(|t| !t.connected || t.outdated);
        let all: Vec<_> = off.map(|t| format!("connect {}", t.name)).collect();
        let many = all.len() > 1;
        let all = all.join("\n");
        let busy = core.busy(&all);
        let button = many.then(|| {
            let label = if busy { "Connecting" } else { "Connect all" };
            kit::button("connect-all", label, Tone::Main, t)
                .when(busy, |b| b.opacity(0.55))
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.core.update(cx, |core, cx| core.ask(&all, None, cx))
                }))
        });
        let lines = tools.found.into_iter().enumerate();
        let lines: Vec<AnyElement> = lines
            .map(|(i, tool)| self.tool(i == 0, tool, now, t, cx).into_any_element())
            .collect();
        let under = "This is how Tandem knows when an agent is at work.";
        div()
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(20.))
                    .child(said(TITLE, under, t).flex_1())
                    .children(button),
            )
            .child(
                div()
                    .id("welcome-tools")
                    .mt(px(24.))
                    .max_h(px(if low { 170. } else { 300. }))
                    .overflow_y_scroll()
                    .children(lines),
            )
    }
}
