// SPDX-License-Identifier: AGPL-3.0-only
//! Settings: this computer, the tools connected on it, and the look. All of it happens here, through the recorder.

use crate::app::{Section, Shell, sent};
use crate::draw;
use crate::kit::{self, Tone, line};
use crate::pages::header;
use crate::recorder::{Tool, agent_logo};
use crate::theme::{self, Look, Theme, theme};
use crate::time;
use gpui::{
    AnimationExt, AnyElement, Context, Div, Role, SpringAnimation, Window, div, img, prelude::*, px,
};

const SECTIONS: [(Section, &str, f32); 3] = [
    (Section::Computer, "This computer", 98.),
    (Section::Tools, "Tools", 37.),
    (Section::Look, "Look", 34.),
];
const BETWEEN: f32 = 26.;

fn group(t: Theme) -> Div {
    kit::card(t).px(px(22.)).py(px(4.))
}

fn titled(title: &'static str, content: Div) -> Div {
    div()
        .child(
            div()
                .ml(px(2.))
                .mb(px(10.))
                .text_size(px(14.))
                .font_weight(kit::semibold())
                .child(title),
        )
        .child(content)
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
    pub fn settings(&mut self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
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
            Section::Computer => ("section-computer", self.computer(t, cx)),
            Section::Tools => ("section-tools", self.tools(t, cx)),
            Section::Look => ("section-look", self.looks(t, cx)),
        };
        div()
            .max_w(px(760.))
            .child(header("Settings".to_owned()))
            .child(
                div()
                    .id("sections")
                    .role(Role::TabList)
                    .relative()
                    .flex()
                    .gap(px(BETWEEN))
                    .mb(px(26.))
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

    fn computer(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let core = self.core.read(cx);
        let running = core.tools.as_ref().is_none_or(|t| t.running);
        let set = core.history.as_ref().map(|h| h.settings);
        let Some(now) = core.now.clone() else {
            let said = core
                .silent
                .clone()
                .unwrap_or_else(|| "Asking the recorder".to_owned());
            return group(t).child(line(true, None, "Recorder", said, None, t));
        };
        let state = match (running, now.paused, &now.problem) {
            (false, ..) => {
                "The recorder isn't running. Run \"tandem setup\" in a terminal to start it."
                    .to_owned()
            }
            (_, Some(Some(until)), _) => format!("Paused until {}", time::clock(until)),
            (_, Some(None), _) => "Paused until you resume".to_owned(),
            (_, _, Some(problem)) => problem.clone(),
            _ => format!("Recording. {}.", sent(&now)),
        };
        let icon = || Some(kit::icon("computer", 22., t.mute).into_any_element());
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
            group(t).child(line(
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
                Some("Signed in. Your hours are on their way."),
                Tone::Main,
                cx,
            );
            let paste = kit::button("paste-code", "Paste code", Tone::Plain, t)
                .on_click(cx.listener(|shell, _, _, cx| shell.paste_code(cx)))
                .into_any_element();
            group(t)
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
        let mut content = div()
            .flex()
            .flex_col()
            .gap(px(26.))
            .child(group(t).child(line(true, icon(), now.computer.clone(), state, sync, t)))
            .child(titled("Account", account));
        if let Some(set) = set {
            let flips = [
                (
                    "auto-update",
                    "Update by itself",
                    "Signed updates, checked once a day.",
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
                    "Only for GitHub, GitLab, Codeberg and Bitbucket, so one project matches across computers.",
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
            content = content.child(titled("Recording", group(t).children(lines)));
        }
        content.child(
            div()
                .ml(px(2.))
                .text_size(px(13.5))
                .line_height(px(20.))
                .text_color(t.mute)
                .child(format!("Tandem {}. The app keeps about a month of hours here, and your account has the rest. Your handle, public profile and leaderboard choice belong to the account, so they're changed on the website.", now.version)),
        )
    }

    fn paste_code(&mut self, cx: &mut Context<Self>) {
        let copied = cx.read_from_clipboard().and_then(|c| c.text());
        self.core
            .update(cx, |core, cx| match copied.as_deref().and_then(code) {
                Some(code) => core.ask(
                    &format!("pair {code}"),
                    Some("Signed in. Your hours are on their way."),
                    cx,
                ),
                None => core.say(
                    "There's no code on the clipboard. Copy it first.".to_owned(),
                    cx,
                ),
            });
    }

    fn tools(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let Some(tools) = self.core.read(cx).tools.clone() else {
            return group(t).child(line(true, None, "Looking for your tools", "", None, t));
        };
        let now = self.core.read(cx).now.as_ref().map_or(0, |n| n.at);
        let (on, off): (Vec<Tool>, Vec<Tool>) = tools.found.into_iter().partition(|t| t.connected);
        let none = on.is_empty() && off.is_empty();
        let mut lines = |tools: Vec<Tool>| {
            let lines = tools.into_iter().enumerate();
            let lines: Vec<_> = lines
                .map(|(i, tool)| self.tool(i == 0, tool, now, t, cx))
                .collect();
            group(t).children(lines)
        };
        div()
            .flex()
            .flex_col()
            .gap(px(26.))
            .when(!on.is_empty(), |d| d.child(titled("Connected", lines(on))))
            .when(!off.is_empty(), |d| {
                d.child(titled("Found here", lines(off)))
            })
            .when(none, |d| {
                d.child(group(t).child(line(
                    true,
                    None,
                    "No coding tools found yet",
                    "Install one and it shows up here.",
                    None,
                    t,
                )))
            })
    }

    fn tool(&self, first: bool, tool: Tool, now: i64, t: Theme, cx: &mut Context<Self>) -> Div {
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
        let logo = agent_logo(&tool.source, &tool.name).map(|path| {
            // This one is drawn in white.
            let tile = match path {
                "agents/omp.svg" => t.hero,
                _ => gpui::white(),
            };
            div()
                .size(px(34.))
                .flex_none()
                .p(px(7.))
                .rounded(px(9.))
                .bg(tile)
                .border_1()
                .border_color(t.line)
                .child(img(path).size_full().object_fit(gpui::ObjectFit::Contain))
                .into_any_element()
        });
        let logo = logo.unwrap_or_else(|| {
            div()
                .size(px(34.))
                .flex_none()
                .rounded(px(9.))
                .bg(t.card)
                .flex()
                .items_center()
                .justify_center()
                .child(crate::app::number(name.chars().take(1).collect(), 14.))
                .into_any_element()
        });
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

    fn looks(&self, t: Theme, cx: &mut Context<Self>) -> Div {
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
                .rounded(px(14.))
                .bg(t.panel)
                .border_2()
                .border_color(if on { t.ink } else { t.line })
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
                .on_click(move |_, _: &mut Window, cx| theme::choose(look, cx))
        });
        div().flex().gap(px(14.)).children(cards)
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
