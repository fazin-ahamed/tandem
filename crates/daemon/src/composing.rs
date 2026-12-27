// SPDX-License-Identifier: AGPL-3.0-only
//! How long you spent writing a prompt, from which of the last seconds had any input. Not which keys, and not where.
//! The daemon keeps those seconds in memory for fifteen minutes and never writes them down. Only aggregate durations leave it.

use std::collections::VecDeque;

/// How far back the seconds go. A prompt that took longer counts this much.
pub const REMEMBERED_SECS: usize = tandem_events::INPUT_HISTORY_MS as usize / 1000;
/// A pause to think inside a prompt.
const PAUSE_SECS: usize = 20;
/// Typing fills most seconds. Reading with a hand on the mouse, or a device that nudges it, fills few.
const FILLED: (usize, usize) = (2, 5);
/// Typing has to fill the last stretch this long too, so a busy hand on the mouse before it isn't added.
const STRETCH_SECS: usize = 20;
/// Continuous input this long suppresses typing for as long as the hold is remembered.
const UNBROKEN_SECS: usize = 2 * 60;
/// You left when this long went by without input.
const LEFT_SECS: usize = 60;
/// A prompt takes at most this long to write, however long the typing before it went on.
const BASE_MS: u32 = 5_000;
const WORD_MS: u32 = 2_500;

/// What the last seconds say, in seconds back from now.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Lately {
    /// Since typing began, or zero when the last seconds don't look like typing.
    pub typing: u32,
    /// Since you came to the computer.
    pub present: u32,
    /// A key is down and stays down.
    #[serde(default)]
    pub held: bool,
    /// A lower bucket of varied input immediately before composition.
    #[serde(default)]
    pub engaged: u32,
}

/// One flag for each of the last seconds, the newest at the front.
#[derive(Default)]
pub struct Seconds(VecDeque<bool>);

impl Seconds {
    pub fn push(&mut self, input: bool) {
        self.0.push_front(input);
        self.0.truncate(REMEMBERED_SECS);
    }

    /// None until a minute has been watched: a recorder that just started can't say you weren't typing.
    pub fn lately(&self) -> Option<Lately> {
        (self.0.len() >= LEFT_SECS).then(|| self.observed())
    }

    /// A newly attached remote client has a known boundary. Use only the
    /// seconds seen since then, including on a short first prompt.
    pub fn observed(&self) -> Lately {
        let typing = typing(self.0.iter().copied());
        Lately {
            typing: typing as u32,
            engaged: if typing >= 5 {
                engaged(self.0.iter().skip(typing).copied())
            } else {
                0
            },
            present: present(self.0.iter().copied()) as u32,
            held: self.held(),
        }
    }

    pub fn note_input(&mut self, back: usize) {
        if let Some(second) = self.0.get_mut(back) {
            *second = true;
        }
    }

    pub fn held(&self) -> bool {
        held(self.0.iter().copied())
    }
}

// Count separated bursts, not individual input seconds. Stop at a long pause or hold.
// Regular nudges, a single scroll and unobserved seconds supply no duration.
fn engaged(seconds: impl Iterator<Item = bool>) -> u32 {
    let (mut silent, mut held, mut last, mut spacing, mut varied, mut covered) =
        (0, 0, None, None, false, 0);
    for (i, input) in seconds.take(90).enumerate() {
        if !input {
            held = 0;
            silent += 1;
            if silent > 12 {
                break;
            }
            continue;
        }
        silent = 0;
        held += 1;
        if held > 12 {
            break;
        }
        if held == 1
            && let Some(previous) = last.replace(i)
        {
            let distance = i - previous;
            varied |= spacing.get_or_insert(distance).abs_diff(distance) >= 2;
        }
        covered = i + 1;
    }
    tandem_events::ENGAGEMENT
        .into_iter()
        .rev()
        .find(|(s, _)| varied && *s <= covered as u32)
        .map_or(0, |(s, _)| s)
}

/// Whether a key is being held down now.
pub fn held(newest_first: impl Iterator<Item = bool>) -> bool {
    newest_first.take_while(|input| *input).count() >= UNBROKEN_SECS
}

/// How far back input goes without a minute's silence.
pub fn present(newest_first: impl Iterator<Item = bool>) -> usize {
    let mut since = 0;
    for (back, input) in newest_first.enumerate() {
        if input {
            since = back + 1;
        } else if back + 1 - since >= LEFT_SECS {
            break;
        }
    }
    since
}

/// How long you have been typing, or zero with a key held down not long ago.
pub fn typing(newest_first: impl Iterator<Item = bool> + Clone) -> usize {
    let mut unbroken = 0;
    let held = newest_first.clone().any(|input| {
        unbroken = if input { unbroken + 1 } else { 0 };
        unbroken >= UNBROKEN_SECS
    });
    if held { 0 } else { episode(newest_first) }
}

/// `newest_first` says for each second, going back from now, whether it had input.
fn episode(newest_first: impl Iterator<Item = bool>) -> usize {
    let (mut filled, mut pause, mut best) = (0, 0, 0);
    let mut stretch = VecDeque::with_capacity(STRETCH_SECS + 1);
    let mut lately = 0;
    for (back, input) in newest_first.enumerate() {
        stretch.push_back(input);
        lately += usize::from(input);
        if stretch.len() > STRETCH_SECS {
            lately -= usize::from(stretch.pop_front() == Some(true));
        }
        if !input {
            pause += 1;
            if pause > PAUSE_SECS {
                break;
            }
            continue;
        }
        pause = 0;
        filled += 1;
        let enough = |n: usize, of: usize| n * FILLED.1 >= of * FILLED.0;
        if filled >= 2 && enough(filled, back + 1) && enough(lately, stretch.len()) {
            best = back + 1;
        }
    }
    best
}

/// What a prompt of `words` can claim of that typing.
pub fn composition_ms(typing_secs: u32, words: usize) -> u32 {
    let most = BASE_MS.saturating_add(WORD_MS.saturating_mul(words.min(10_000) as u32));
    typing_secs.saturating_mul(1000).min(most)
}

/// What input in the windows you work in adds up to. Times are in seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Report {
    /// Input from one second to another, with only short silences.
    Here {
        from: i64,
        to: i64,
    },
    /// You went to another window, and stayed there.
    Left(i64),
    Back(i64),
}

/// Turns one look a second at the window in front into the few reports worth storing.
#[derive(Default)]
pub struct Stay {
    open: Option<(i64, i64)>,
    /// Since when another window has been in front, and whether that was reported.
    away: Option<(i64, bool)>,
}

/// Silences this short don't end a stay.
const JOIN_SECS: i64 = 30;
/// A look at another window this short isn't leaving.
const GLANCE_SECS: i64 = 10;
/// A long stay is reported in parts, so little is lost if the recorder stops.
const PART_SECS: i64 = 300;

impl Stay {
    /// A broken sensor is neither proven absence nor continuous presence.
    pub fn interrupt(&mut self) -> Option<Report> {
        self.away = None;
        self.open.take().map(|(from, to)| Report::Here { from, to })
    }

    /// `input` says whether the second starting at `now` had input, or None when another window was in front.
    pub fn step(&mut self, now: i64, input: Option<bool>) -> Vec<Report> {
        let mut reports = Vec::new();
        if input.is_some() {
            if let Some((_, true)) = self.away.take() {
                reports.push(Report::Back(now));
            }
        } else {
            let (since, told) = self.away.get_or_insert((now, false));
            if !*told && now - *since >= GLANCE_SECS {
                *told = true;
                reports.push(Report::Left(*since));
            }
        }
        let over = |&(from, to): &(i64, i64)| {
            input.is_none() || now - to >= JOIN_SECS || to - from >= PART_SECS
        };
        if let Some((from, to)) = self.open.filter(over) {
            reports.push(Report::Here { from, to });
            self.open = None;
        }
        if input == Some(true) {
            self.open = Some((self.open.map_or(now, |(from, _)| from), now + 1));
        }
        reports
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typing(pattern: &str) -> usize {
        super::typing(pattern.chars().rev().map(|c| c == 'x'))
    }

    #[test]
    fn typing_with_pauses_counts_from_its_first_key() {
        assert_eq!(typing("xxxx"), 4);
        assert_eq!(typing("...xxxxxxxx....xxxxxx"), 18);
        // Two keys are enough for a short reply, and a long pause ends it.
        assert_eq!(typing("xx"), 2);
        assert_eq!(typing(&format!("xxxxxxxx{}xxxx", ".".repeat(21))), 4);
    }

    #[test]
    fn nudges_and_scrolling_are_not_typing() {
        for every in 3..40 {
            let nudges: String = (0..600)
                .map(|i| if i % every == 0 { 'x' } else { '.' })
                .collect();
            assert_eq!(typing(&nudges), 0, "a nudge every {every} s");
        }
        assert_eq!(typing(""), 0);
        let down = "x".repeat(UNBROKEN_SECS);
        assert_eq!(typing(&down[1..]), UNBROKEN_SECS - 1);
        let released = format!("{down}......xxxxxx");
        assert_eq!(typing(&released), 0, "a key held down");
        let held = |pattern: &str| super::held(pattern.chars().rev().map(|c| c == 'x'));
        assert!(held(&down) && !held(&down[1..]) && !held(&released));
        // Scrolling first, then typing: little of the scrolling.
        let scrolled = format!("{}xxxxxxxxxx", "x.........".repeat(12));
        assert!(
            (10..=20).contains(&typing(&scrolled)),
            "{}",
            typing(&scrolled)
        );
    }

    #[test]
    fn a_prompt_claims_no_more_than_its_words_can_take() {
        assert_eq!(composition_ms(600, 1), 7_500);
        assert_eq!(composition_ms(40, 60), 40_000);
        assert_eq!(composition_ms(0, 60), 0);
    }

    #[test]
    fn being_there_ends_at_a_minute_without_input() {
        let at = |pattern: &str| present(pattern.chars().rev().map(|c| c == 'x'));
        assert_eq!(at(&format!("x{}x", ".".repeat(59))), 61);
        assert_eq!(at(&format!("x{}x", ".".repeat(60))), 1);
        assert_eq!(at(&format!("x{}x...", ".".repeat(61))), 4);
        assert_eq!(at(&".".repeat(90)), 0);
    }

    #[test]
    fn a_pause_ends_presence_but_cannot_rearm_a_repeated_hold() {
        let down = "x".repeat(UNBROKEN_SECS);
        let away = ".".repeat(LEFT_SECS);
        let restart = format!("{down}{away}xxxxxx");
        assert_eq!(present(restart.chars().rev().map(|c| c == 'x')), 6);
        assert_eq!(typing(&restart), 0);
        assert_eq!(typing(&format!("{down}{away}{down}")), 0);
        let mut history = Seconds::default();
        for input in format!("{down}{}xxxxxx", ".".repeat(REMEMBERED_SECS)).chars() {
            history.push(input == 'x');
        }
        assert_eq!(history.observed().typing, 6);
    }

    #[test]
    fn old_seconds_are_forgotten() {
        let mut seconds = Seconds::default();
        for i in 0..3 * REMEMBERED_SECS {
            seconds.push(i % 10 != 9);
        }
        assert_eq!(
            seconds.lately().map(|l| l.typing as usize),
            Some(REMEMBERED_SECS)
        );
    }

    #[test]
    fn lost_coverage_splits_even_a_short_stay() {
        let mut s = Stay::default();
        s.step(0, Some(true));
        assert_eq!(s.interrupt(), Some(Report::Here { from: 0, to: 1 }));
        s.step(15, Some(true));
        assert_eq!(s.interrupt(), Some(Report::Here { from: 15, to: 16 }));
    }

    #[test]
    fn a_stay_is_one_report_and_a_glance_away_is_none() {
        let mut stay = Stay::default();
        let mut reports = Vec::new();
        for now in 0..200 {
            let input = match now {
                0..60 | 65..100 | 160.. => Some(now % 4 == 0),
                _ => None,
            };
            reports.extend(stay.step(now, input));
        }
        assert_eq!(
            reports,
            [
                Report::Here { from: 0, to: 57 },
                Report::Here { from: 68, to: 97 },
                Report::Left(100),
                Report::Back(160),
            ]
        );
    }
}

#[cfg(test)]
mod engagement_tests {
    use super::*;

    #[test]
    fn activity_is_measured_before_the_composition_not_inside_it() {
        let mut seconds = Seconds::default();
        for back in (0..120).rev() {
            seconds.push(back < 10 || [21, 25, 32, 40, 44, 50, 56, 61, 65, 72, 81].contains(&back));
        }
        let sample = seconds.lately().unwrap();
        // The existing composition rule includes the first nearby burst.
        assert_eq!(sample.typing, 22);
        assert_eq!(sample.engaged, 60);
        assert!(sample.present >= sample.typing + sample.engaged);
    }

    #[test]
    fn coarse_input_requires_variation_and_continuity() {
        assert_eq!(engaged((0..90).map(|i| i % 6 == 0)), 0);
        assert_eq!(engaged(std::iter::repeat(true)), 0);
        assert_eq!(engaged((0..90).map(|i| [0, 20, 22, 29].contains(&i))), 0);
        assert_eq!(
            engaged((0..90).map(|i| [1, 4, 13, 20, 24, 31].contains(&i))),
            30
        );
    }
}
