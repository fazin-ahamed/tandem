// SPDX-License-Identifier: AGPL-3.0-only
//! Settings: this computer, the look, and the tools connected on it. All of it happens here, through the recorder.

use crate::app::{Section, Shell, pals, sent, update_buttons};
use crate::draw::{self, Stream, Thick};
use crate::kit::{self, Tone, line};
use crate::pages::{flowing, header};
use crate::recorder::{Kind, Piece, Tool, agent_logo};
use crate::theme::{self, Look, Theme, YELLOW, theme};
use crate::time;
use gpui::{
    AnimationExt, AnyElement, Context, Div, Hsla, Role, SpringAnimation, Window, div, prelude::*,
    px, rgb,
};

const SECTIONS: [(Section, &str, f32); 2] = [
    (Section::Computer, "This computer", 98.),
    (Section::Tools, "Tools", 37.),
];
const BETWEEN: f32 = 26.;
const RECORDING: &str = "Recording";
pub const SIGNED_IN: &str = "Signed in. Your hours are on their way.";

/// One subject: what it's about on one side, its controls on the other, and a line above to part it from the last.
fn part(
    title: &'static str,
    under: impl Into<String>,
    narrow: bool,
    t: Theme,
    controls: Div,
) -> Div {
    let under = Some(under.into()).filter(|u| !u.is_empty());
    div()
        .flex()
        .gap(px(if narrow { 18. } else { 56. }))
        .when(narrow, |d| d.flex_col())
        .pt(px(28.))
        .pb(px(18.))
        .border_t_1()
        .border_color(t.line)
        .child(
            div()
                .when(!narrow, |d| d.w(px(240.)))
                .flex_none()
                .child(kit::heading(title, 19.))
                .children(under.map(|under| {
                    div()
                        .mt(px(4.))
                        .text_size(px(14.))
                        .line_height(px(20.))
                        .text_color(t.mute)
                        .child(under)
                })),
        )
        .child(controls.when(!narrow, |d| d.flex_1()).min_w_0())
}

/// The two of them on their water, awake while the recorder is.
pub fn pair(awake: bool, t: Theme) -> Div {
    const THICK: Thick = Thick::SHEET;
    let stream = Stream {
        work: vec![vec![
            Piece {
                at: 4..34,
                kind: Kind::You,
            },
            Piece {
                at: 34..76,
                kind: Kind::Tandem,
            },
        ]],
        faint: Vec::new(),
        shown: 0..100,
        thick: THICK,
        after: 0.,
        ink: t.ink,
    };
    div()
        .relative()
        .flex_none()
        .w(px(350.))
        .h(px(THICK.height()))
        .child(flowing("pair".to_owned(), move |window, b, grown| {
            draw::stream(window, b, &stream, grown)
        }))
        .child(pals(0.56, THICK, 76., !awake, t.furry))
}

/// A one-time code looks like letters and digits, perhaps in groups. Anything else on the clipboard isn't sent.
pub fn code(text: &str) -> Option<&str> {
    let text = text.trim();
    let fits = (4..=64).contains(&text.len())
        && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && !text.starts_with('-');
    fits.then_some(text)
}

impl Shell {
    pub fn settings(&mut self, t: Theme, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let narrow = window.viewport_size().width < px(1060.);
        let at = SECTIONS
            .iter()
            .position(|s| s.0 == self.section)
            .unwrap_or(0);
        let left: f32 = SECTIONS[..at].iter().map(|s| s.2 + BETWEEN).sum();
        let under = div()
            .absolute()
            .bottom(px(-1.))
            .h(px(2.))
            .bg(t.ink)
            .with_spring(
                "section-width",
                SpringAnimation::new(kit::SPRING).to(SECTIONS[at].2),
                |d, w: f32| d.w(px(w)),
            );
        let under = div().absolute().bottom_0().child(under).with_spring(
            "section-left",
            SpringAnimation::new(kit::SPRING).to(left),
            |d, x: f32| d.left(px(x)),
        );
        let tabs = SECTIONS.map(|(section, name, width)| {
            let on = section == self.section;
            div()
                .id(name)
                .role(Role::Tab)
                .aria_label(name)
                .aria_selected(on)
                .tab_index(0)
                .flex()
                .items_center()
                .w(px(width))
                .h(px(42.))
                .rounded(px(6.))
                .whitespace_nowrap()
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(if on { t.ink } else { t.mute })
                .cursor_pointer()
                .hover(move |s| s.text_color(t.ink))
                .focus_visible(kit::ring(t.ink))
                .child(name)
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.section = section;
                    shell.unpairing = false;
                    cx.notify();
                }))
        });
        let (id, body) = match self.section {
            Section::Computer => ("section-computer", self.computer(narrow, t, cx)),
            Section::Tools => ("section-tools", self.tools(narrow, t, cx)),
        };
        div()
            .max_w(px(1088.))
            .child(header("Settings".to_owned()))
            .child(
                div()
                    .id("sections")
                    .role(Role::TabList)
                    .relative()
                    .flex()
                    .gap(px(BETWEEN))
                    .border_b_1()
                    .border_color(t.line)
                    .children(tabs)
                    .child(under),
            )
            .child(kit::enter(id, 0, body))
            .into_any_element()
    }

    /// A button that runs one command, and says so while it does.
    fn does(
        &self,
        label: &'static str,
        doing: &'static str,
        command: &'static str,
        done: Option<&'static str>,
        tone: Tone,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = theme(cx);
        let busy = self.core.read(cx).busy(command);
        kit::button(command, if busy { doing } else { label }, tone, t)
            .when(busy, |b| b.opacity(0.55))
            .on_click(cx.listener(move |shell, _, _, cx| {
                shell.unpairing = false;
                shell
                    .core
                    .update(cx, |core, cx| core.ask(command, done, cx));
            }))
            .into_any_element()
    }

    fn computer(&self, narrow: bool, t: Theme, cx: &mut Context<Self>) -> Div {
        let core = self.core.read(cx);
        let running = core.tools.as_ref().is_none_or(|t| t.running);
        let set = core.history.as_ref().map(|h| h.settings);
        let status = |light: Hsla, title: &'static str, said: String, end: Option<AnyElement>| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(30.))
                .min_h(px(166.))
                .pt(px(22.))
                .pb(px(24.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(13.))
                                .child(div().size(px(11.)).flex_none().rounded_full().bg(light))
                                .child(kit::heading(title, 34.)),
                        )
                        .child(div().mt(px(8.)).text_color(t.mute).child(said))
                        .children(end.map(|end| div().mt(px(16.)).flex().child(end))),
                )
                .when(!narrow, |d| d.child(pair(title == RECORDING, t)))
        };
        let Some(now) = core.now.clone() else {
            return match core.silent.clone() {
                Some(said) => status(t.red, "Not answering", said, None),
                None => status(t.off, "Checking", "Asking the recorder.".to_owned(), None),
            };
        };
        let (light, title, said) = match (running, now.paused, &now.problem) {
            (false, ..) => (
                t.red,
                "Not running",
                "Run \"tandem setup\" in a terminal to start it.".to_owned(),
            ),
            (_, Some(until), _) => (
                Hsla::from(rgb(YELLOW)),
                "Paused",
                match until {
                    Some(at) => format!("Until {}.", time::clock(at)),
                    None => "Until you resume.".to_owned(),
                },
            ),
            (_, _, Some(problem)) => (t.red, "Needs a look", problem.clone()),
            _ => (
                t.good,
                RECORDING,
                format!("{}. {}.", now.computer, sent(&now)),
            ),
        };
        let sync = now.paired.then(|| {
            self.does(
                "Sync now",
                "Syncing",
                "sync",
                Some("Everything is sent."),
                Tone::Plain,
                cx,
            )
        });
        let place = now
            .server
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .to_owned();
        let account = if now.paired {
            let end = if self.unpairing {
                div()
                    .flex()
                    .gap(px(8.))
                    .child(self.does(
                        "Yes, sign out",
                        "Signing out",
                        "unpair",
                        None,
                        Tone::Bad,
                        cx,
                    ))
                    .child(
                        kit::button("stay", "Cancel", Tone::Plain, t).on_click(cx.listener(
                            |shell, _, _, cx| {
                                shell.unpairing = false;
                                cx.notify();
                            },
                        )),
                    )
                    .into_any_element()
            } else {
                kit::button("sign-out", "Sign out", Tone::Plain, t)
                    .on_click(cx.listener(|shell, _, _, cx| {
                        shell.unpairing = true;
                        cx.notify();
                    }))
                    .into_any_element()
            };
            let under = match self.unpairing {
                true => {
                    "Your hours stay online, and this computer keeps recording without sending."
                }
                false => "Hours from this computer go to your account.",
            };
            div().child(line(
                true,
                None,
                format!("Signed in to {place}"),
                under,
                Some(end),
                t,
            ))
        } else {
            let waits = self.core.read(cx).busy("login");
            let sign = self.does(
                "Sign in",
                "Waiting for your browser",
                "login",
                Some(SIGNED_IN),
                Tone::Main,
                cx,
            );
            let paste = kit::button("paste-code", "Paste code", Tone::Plain, t)
                .on_click(cx.listener(|shell, _, _, cx| shell.paste_code(cx)))
                .into_any_element();
            div()
                .child(line(
                    true,
                    None,
                    "Sign in with Hack Club",
                    match waits {
                        true => "Finish in the browser window that opened, then come back.",
                        false => "Hack Club asks you once in your browser. Until then, hours stay on this computer.",
                    },
                    Some(sign),
                    t,
                ))
                .child(line(
                    false,
                    None,
                    "Or use a code",
                    "Copy a one-time code from Settings on the website, then paste it here.",
                    Some(paste),
                    t,
                ))
        };
        let online = if now.paired {
            "Where your hours go."
        } else {
            "Hours stay here until you sign in."
        };
        let mut content = div()
            .child(status(light, title, said, sync))
            .child(part("Account", online, narrow, t, account));
        if let Some(set) = set {
            let flips = [
                (
                    "auto-update",
                    "Update by itself",
                    match set.auto_update {
                        true => "Signed updates, checked once a day.",
                        false => "Tandem asks you first.",
                    },
                    set.auto_update,
                ),
                (
                    "auto-connect",
                    "Connect new tools",
                    "A coding tool you install later is connected within the hour.",
                    set.auto_connect,
                ),
                (
                    "repo-links",
                    "Send repository links",
                    "So one project matches across computers. Only GitHub, GitLab, Codeberg and Bitbucket.",
                    set.repo_links,
                ),
                (
                    "windows",
                    "Check which kind of app is in front",
                    "So a browser or a game isn't taken for work. Only yes or no is kept.",
                    set.window_check,
                ),
            ];
            let lines = flips
                .into_iter()
                .enumerate()
                .map(|(i, (key, title, under, on))| {
                    let command = format!("{key} {}", if on { "off" } else { "on" });
                    // Move at once, and back if the recorder refuses.
                    let on = on != self.core.read(cx).busy(&command);
                    let flip = kit::switch(key, title, on, t)
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            shell
                                .core
                                .update(cx, |core, cx| core.ask(&command, None, cx))
                        }))
                        .into_any_element();
                    line(i == 0, None, title, under, Some(flip), t)
                });
            let lines: Vec<_> = lines.collect();
            let recording = div().children(lines);
            content = content.child(part("Recording", "", narrow, t, recording));
        }
        let about = div().child(line(
            true,
            None,
            format!("Tandem {}", now.version.trim_start_matches('v')),
            "This app keeps about a month of hours, and your account has the rest. Your handle and public profile are on the website.",
            None,
            t,
        ))
        .child(
            div()
                .flex()
                .gap(px(8.))
                .pb(px(14.))
                .child(self.look_for_update(t, cx))
                .child(
                    kit::button("welcome-again", "Show the welcome again", Tone::Plain, t)
                        .on_click(cx.listener(|shell, _, _, cx| {
                            shell.welcome = Some(0);
                            cx.notify();
                        })),
                ),
        );
        content
            .child(part("Look", "", narrow, t, self.looks(t, cx).pb(px(10.))))
            .child(part("About", "", narrow, t, about))
    }

    fn look_for_update(&self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        const LOOK: &str = "update --check";
        if self.core.read(cx).update().is_some() {
            return update_buttons(&self.core, false, t, cx).into_any_element();
        }
        let busy = self.core.read(cx).busy(LOOK);
        let label = if busy {
            "Checking"
        } else {
            "Check for updates"
        };
        kit::button("check-update", label, Tone::Plain, t)
            .when(busy, |b| b.opacity(0.55))
            .on_click(cx.listener(|shell, _, _, cx| {
                shell.core.update(cx, |core, cx| core.ask_aloud(LOOK, cx))
            }))
            .into_any_element()
    }

    pub fn paste_code(&mut self, cx: &mut Context<Self>) {
        let copied = cx.read_from_clipboard().and_then(|c| c.text());
        self.core
            .update(cx, |core, cx| match copied.as_deref().and_then(code) {
                Some(code) => core.ask(&format!("pair {code}"), Some(SIGNED_IN), cx),
                None => core.say(
                    "There's no code on the clipboard. Copy it first.".to_owned(),
                    cx,
                ),
            });
    }

    fn tools(&self, narrow: bool, t: Theme, cx: &mut Context<Self>) -> Div {
        // The first line of the page is the one under the tabs.
        let page = div().mt(px(-1.));
        let Some(tools) = self.core.read(cx).tools.clone() else {
            let said = "Looking for your tools.";
            return page.child(part("Connected", said, narrow, t, div()));
        };
        let now = self.core.read(cx).now.as_ref().map_or(0, |n| n.at);
        let (on, off): (Vec<Tool>, Vec<Tool>) = tools.found.into_iter().partition(|t| t.connected);
        if on.is_empty() && off.is_empty() {
            let none = line(
                true,
                None,
                "No coding tools found yet",
                "Install one and it shows up here.",
                None,
                t,
            );
            return page.child(part("Tools", "", narrow, t, div().child(none)));
        }
        let mut lines = |title, under: String, tools: Vec<Tool>| {
            (!tools.is_empty()).then(|| {
                let lines = tools.into_iter().enumerate();
                let lines: Vec<_> = lines
                    .map(|(i, tool)| self.tool(i == 0, tool, now, t, cx))
                    .collect();
                part(title, under, narrow, t, div().children(lines))
            })
        };
        let many = match on.len() {
            1 => "1 tool".to_owned(),
            n => format!("{n} tools"),
        };
        page.children(lines("Connected", many, on)).children(lines(
            "Found here",
            "On this computer, not connected yet.".to_owned(),
            off,
        ))
    }

    pub fn tool(&self, first: bool, tool: Tool, now: i64, t: Theme, cx: &mut Context<Self>) -> Div {
        // "Codex (also in T3 Code)" reads better in two lines.
        let (name, note) = match tool.label.split_once(" (") {
            Some((name, note)) => (name.to_owned(), note.trim_end_matches(')').to_owned()),
            None => (tool.label.clone(), String::new()),
        };
        let under = match (tool.connected, tool.outdated, tool.last) {
            (_, true, _) => "Connected with an older file".to_owned(),
            (true, _, Some(at)) => format!("Last seen {}", time::ago(at, now)),
            (true, _, None) => "Nothing from it yet".to_owned(),
            _ => note,
        };
        let logo = kit::logo(agent_logo(&tool.source, &tool.name), &name, 36.).into_any_element();
        let (verb, doing, label, tone) = match (tool.connected, tool.outdated) {
            (true, false) => ("disconnect", "Disconnecting", "Disconnect", Tone::Plain),
            (_, true) => ("connect", "Updating", "Update", Tone::Main),
            _ => ("connect", "Connecting", "Connect", Tone::Main),
        };
        let command = format!("{verb} {}", tool.name);
        let busy = self.core.read(cx).busy(&command);
        let id = gpui::SharedString::from(command.clone());
        let end = kit::button(id, if busy { doing } else { label }, tone, t)
            .when(busy, |b| b.opacity(0.55))
            .on_click(cx.listener(move |shell, _, _, cx| {
                shell
                    .core
                    .update(cx, |core, cx| core.ask(&command, None, cx))
            }))
            .into_any_element();
        line(first, Some(logo), name, under, Some(end), t)
    }

    /// The three looks, as small pictures to pick from.
    pub fn look_cards(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let chosen = theme::look(cx);
        let (light, dark) = (Theme::light(), Theme::dark());
        let looks = [
            (Look::Computer, "Match my computer", [light, dark]),
            (Look::Light, "Light", [light, light]),
            (Look::Dark, "Dark", [dark, dark]),
        ];
        let cards = looks.map(|(look, name, halves)| {
            let on = look == chosen;
            div()
                .id(name)
                .role(Role::RadioButton)
                .aria_label(name)
                .aria_selected(on)
                .tab_index(0)
                .flex_1()
                .p(px(6.))
                .rounded(px(18.))
                .bg(t.panel)
                .border_2()
                .border_color(if on { t.ink } else { t.panel })
                .cursor_pointer()
                .hover(move |s| s.bg(t.card))
                .focus_visible(kit::ring(t.ink))
                .child(draw::look_picture(halves).w_full().h(px(126.)))
                .child(
                    div()
                        .px(px(8.))
                        .pt(px(10.))
                        .pb(px(6.))
                        .font_weight(kit::semibold())
                        .child(name),
                )
                .on_click(move |_, _: &mut Window, cx| theme::choose(look, t.furry, cx))
        });
        div().flex().gap(px(14.)).children(cards)
    }

    fn looks(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let chosen = theme::look(cx);
        let flip = kit::switch("furry", "Furry mode", t.furry, t)
            .on_click(move |_, _: &mut Window, cx| theme::choose(chosen, !t.furry, cx))
            .into_any_element();
        div()
            .child(self.look_cards(t, cx))
            .child(
                div()
                    .mt(px(20.))
                    .child(line(true, None, "Furry mode", "", Some(flip), t)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::code;

    #[test]
    fn only_something_like_a_code_leaves_the_clipboard() {
        assert_eq!(code("  AB12-CD34\n"), Some("AB12-CD34"));
        for not in [
            "",
            "abc",
            "--server",
            "two words",
            "https://example.com",
            "pass;word",
        ] {
            assert_eq!(code(not), None, "{not}");
        }
    }
}
