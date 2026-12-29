// SPDX-License-Identifier: AGPL-3.0-only
//! What the app knows and the few things it can ask the recorder to do. Both windows and the tray watch this.

use crate::recorder::{self, Board, History, MINUTE, Now, Period, Tools};
use gpui::{AppContext, Context, EventEmitter};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Held work is worth a question once it would count for this long,
const ASK_FROM: i64 = 2 * MINUTE;
/// and after "Keep paused", again only once this much more has been held.
const ASK_AGAIN: i64 = 10 * MINUTE;

const WATCHED: Duration = Duration::from_secs(5);
const UNWATCHED: Duration = Duration::from_secs(20);
/// History moves slowly, so it is read less often than the present.
const STALE: Duration = Duration::from_secs(60);
const NOTICE: Duration = Duration::from_secs(7);

pub enum Event {
    /// There is held work to ask about, and there wasn't a moment ago.
    Asked,
}

#[derive(Default)]
pub struct Core {
    pub now: Option<Now>,
    /// Why the recorder isn't answering, when it isn't.
    pub silent: Option<String>,
    pub history: Option<Arc<History>>,
    pub tools: Option<Tools>,
    boards: [Option<Result<Board, String>>; 2],
    /// What went wrong, or was done, for a few seconds.
    pub notice: Option<String>,
    notices: usize,
    busy: Vec<String>,
    asking: bool,
    /// The held work you chose to leave: where it began and how long it was then.
    quiet: Option<(i64, i64)>,
    polling: bool,
    reading: bool,
    read: Option<Instant>,
    /// Open windows.
    pub watched: usize,
}

impl EventEmitter<Event> for Core {}

impl Core {
    pub fn new(cx: &mut Context<Self>) -> Core {
        cx.spawn(async move |this, cx| {
            while let Ok(wait) = this.update(cx, |core, cx| {
                core.poll(cx);
                match core.watched {
                    0 => UNWATCHED,
                    _ => WATCHED,
                }
            }) {
                cx.background_executor().timer(wait).await;
            }
        })
        .detach();
        Core::default()
    }

    /// A window opened: catch up at once.
    pub fn watch(&mut self, cx: &mut Context<Self>) {
        self.watched += 1;
        self.poll(cx);
        self.reread(cx);
    }

    pub fn unwatch(&mut self) {
        self.watched = self.watched.saturating_sub(1);
    }

    pub fn poll(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.polling, true) {
            return;
        }
        let read = cx.background_spawn(async { recorder::now() });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            this.update(cx, |core, cx| {
                core.polling = false;
                match read {
                    Ok(now) => core.heard(now, cx),
                    Err(said) => core.silent = Some(said),
                }
                cx.notify();
            })
        })
        .detach();
    }

    fn heard(&mut self, now: Now, cx: &mut Context<Self>) {
        let moved = self
            .now
            .as_ref()
            .is_none_or(|before| before.clock != now.clock || before.paused != now.paused);
        self.silent = None;
        self.now = Some(now);
        let asked = self.asks();
        if asked && !std::mem::replace(&mut self.asking, asked) {
            cx.emit(Event::Asked);
        }
        self.asking = asked;
        if self.watched > 0 && (moved || self.read.is_none_or(|at| at.elapsed() > STALE)) {
            self.reread(cx);
        }
    }

    /// Whether to ask about held work now.
    pub fn asks(&self) -> bool {
        self.now
            .as_ref()
            .and_then(|n| n.held.as_ref())
            .is_some_and(|h| worth_asking(h.from, h.counted, self.quiet))
    }

    pub fn reread(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.reading, true) {
            return;
        }
        let read = cx.background_spawn(async { recorder::history() });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            this.update(cx, |core, cx| {
                core.reading = false;
                core.read = Some(Instant::now());
                match read {
                    Ok(history) => core.history = Some(Arc::new(history)),
                    Err(said) => core.silent = Some(said),
                }
                cx.notify();
            })
        })
        .detach();
    }

    pub fn look_for_tools(&mut self, cx: &mut Context<Self>) {
        let read = cx.background_spawn(async { recorder::tools() });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            this.update(cx, |core, cx| {
                match read {
                    Ok(tools) => core.tools = Some(tools),
                    Err(said) => core.say(said, cx),
                }
                cx.notify();
            })
        })
        .detach();
    }

    pub fn board(&self, period: Period) -> Option<&Result<Board, String>> {
        self.boards[period as usize].as_ref()
    }

    pub fn fetch_board(&mut self, period: Period, cx: &mut Context<Self>) {
        let read = cx.background_spawn(async move { recorder::board(period) });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            this.update(cx, |core, cx| {
                let slot = &mut core.boards[period as usize];
                // An hour-old board beats an error.
                if read.is_ok() || !matches!(slot, Some(Ok(_))) {
                    *slot = Some(read);
                }
                cx.notify();
            })
        })
        .detach();
    }

    pub fn busy(&self, what: &str) -> bool {
        self.busy.iter().any(|b| b == what)
    }

    /// Runs one `tandem` command, then reads everything it could have changed. The command itself is the key for
    /// `busy`, so a second click while it runs does nothing.
    pub fn ask(&mut self, command: &str, done: Option<&'static str>, cx: &mut Context<Self>) {
        if self.busy(command) {
            return;
        }
        let command = command.to_owned();
        self.busy.push(command.clone());
        cx.notify();
        let running = command.clone();
        let ran = cx.background_spawn(async move {
            let args: Vec<&str> = running.split(' ').collect();
            recorder::run(&args)
        });
        cx.spawn(async move |this, cx| {
            let ran = ran.await;
            this.update(cx, |core, cx| {
                core.busy.retain(|b| *b != command);
                match ran {
                    Ok(_) => {
                        if let Some(done) = done {
                            core.say(done.to_owned(), cx);
                        }
                    }
                    Err(said) => core.say(said, cx),
                }
                core.poll(cx);
                core.reread(cx);
                if core.tools.is_some() {
                    core.look_for_tools(cx);
                }
                cx.notify();
            })
        })
        .detach();
    }

    pub fn pause(&mut self, minutes: Option<u32>, cx: &mut Context<Self>) {
        match minutes {
            Some(m) => self.ask(&format!("pause --for {m}m"), None, cx),
            None => self.ask("pause", None, cx),
        }
    }

    pub fn holds(&self) -> bool {
        self.now.as_ref().is_some_and(|n| n.held.is_some())
    }

    /// Resumes. Held work needs a choice first, and both windows show that question while there is any.
    pub fn resume(&mut self, cx: &mut Context<Self>) {
        self.quiet = None;
        match self.holds() {
            true => cx.notify(),
            false => self.ask("resume", None, cx),
        }
    }

    pub fn settle(&mut self, add: bool, cx: &mut Context<Self>) {
        self.quiet = None;
        self.ask(if add { "resume --add" } else { "resume --drop" }, None, cx);
    }

    /// Leaves the held work where it is, and stays quiet about it for a while.
    pub fn keep_paused(&mut self, cx: &mut Context<Self>) {
        let held = self.now.as_ref().and_then(|n| n.held.as_ref());
        self.quiet = held.map(|h| (h.from, h.counted));
        self.asking = false;
        cx.notify();
    }

    pub fn say(&mut self, text: String, cx: &mut Context<Self>) {
        self.notices += 1;
        let mine = self.notices;
        self.notice = Some(text);
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NOTICE).await;
            this.update(cx, |core, cx| {
                if core.notices == mine {
                    core.notice = None;
                    cx.notify();
                }
            })
        })
        .detach();
    }
}

fn worth_asking(from: i64, counted: i64, quiet: Option<(i64, i64)>) -> bool {
    counted >= ASK_FROM && !quiet.is_some_and(|(kept, at)| kept == from && counted < at + ASK_AGAIN)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_waits_for_enough_work_and_for_more_after_keep_paused() {
        assert!(!worth_asking(1, ASK_FROM - 1, None));
        assert!(worth_asking(1, ASK_FROM, None));
        let quiet = Some((1, ASK_FROM));
        assert!(!worth_asking(1, ASK_FROM + ASK_AGAIN - 1, quiet));
        assert!(worth_asking(1, ASK_FROM + ASK_AGAIN, quiet));
        assert!(worth_asking(2, ASK_FROM, quiet), "other work");
    }
}
