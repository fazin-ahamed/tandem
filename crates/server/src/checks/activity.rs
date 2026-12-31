// SPDX-License-Identifier: AGPL-3.0-only
//! Summarizes timestamp patterns for a submission. A pattern is not proof of intent or a duration.
//! Only the submitted project in the claim window can be the destination of a repetition. Other
//! histories may supply a comparison, not a debit. Agent runtime by itself is not a human claim.

use super::{Finding, Weight};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use tandem_engine::DAY_MS;

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    /// Input in an editor.
    Typing,
    /// A prompt a person wrote.
    Prompt,
    /// A WakaTime plugin's heartbeat, which doesn't say who typed.
    Beat,
    /// An agent using a tool.
    Tool,
}

#[derive(Clone, Copy, Debug)]
pub struct Moment {
    /// When it happened, by the maker's clock.
    pub at: i64,
    /// When it reached this server, by the server's clock.
    pub received: i64,
    pub kind: Kind,
    /// On the project that was sent. Other projects are read only to find where a copy came from.
    pub here: bool,
    /// A key held down repeats like a machine, and is one.
    pub held: bool,
}

/// A one-way summary of six pauses in a row. It can be compared with another one and never read back into times.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Print(pub i64);

#[derive(Default)]
pub struct Seen {
    pub findings: Vec<Finding>,
    pub prints: Vec<Print>,
}

fn date(ms: i64) -> String {
    super::date(ms)
}

/// "Dec 14", for a sentence. Activity is never older than a few weeks.
fn day_name(ms: i64) -> String {
    let full = super::full_date(ms);
    full.split(',').next().unwrap_or_default().into()
}

fn quantile(sorted: &[i64], p: f64) -> i64 {
    sorted[((sorted.len() as f64 - 1.0) * p).round() as usize]
}

/// `moments` may cover more than the sent window: an original can be older than its copy. Only the project's own time
/// inside `from..to` is ever judged.
pub fn look(moments: &mut [Moment], from: i64, to: i64) -> Seen {
    moments.sort_by_key(|m| (m.at, m.kind));
    let inside = |m: &&Moment| m.here && (from..to).contains(&m.at);
    let pick = |kinds: &[Kind], all: bool| -> Vec<Moment> {
        let mut out: Vec<Moment> = moments
            .iter()
            .filter(|m| kinds.contains(&m.kind) && !m.held && (all || inside(m)))
            .copied()
            .collect();
        out.dedup_by_key(|m| m.at);
        out
    };
    let mut seen = Seen::default();
    let hands = [Kind::Typing, Kind::Prompt];
    // Agent tools can legitimately replay the same workflow on several projects. That is evidence
    // about a machine's run, not a conflicting claim about a person's work.
    for (kinds, what) in [
        (&hands[..], "typing and prompts"),
        (&[Kind::Beat][..], "WakaTime heartbeats"),
    ] {
        let submitted = pick(kinds, false);
        if submitted.is_empty() {
            continue;
        }
        let match_in = |prior: &[Moment]| {
            copied(prior, &submitted, what).or_else(|| stretched(prior, &submitted, what))
        };
        // Check exactly what the reviewer may see first. If an older observation outside the
        // submitted view is needed, do not disclose its timestamp, project or account in prose.
        let redact_source = |mut f: Finding| {
            f.seen = "A recorded sequence in the submitted period matches earlier observations. Source details outside the submission are not shown.".into();
            f
        };
        let mut found = match_in(&submitted);
        if found.is_none()
            && moments.iter().any(|m| {
                m.here && !m.held && kinds.contains(&m.kind) && !(from..to).contains(&m.at)
            })
        {
            // A concurrently active editor may have many more events; do not let it obscure a
            // real same-project match. Only build this view if there are older own observations.
            let mut own_history: Vec<_> = moments
                .iter()
                .filter(|m| m.here && !m.held && kinds.contains(&m.kind))
                .copied()
                .collect();
            own_history.dedup_by_key(|m| m.at);
            found = match_in(&own_history).map(redact_source);
        }
        if found.is_none()
            && moments
                .iter()
                .any(|m| !m.here && !m.held && kinds.contains(&m.kind))
        {
            found = match_in(&pick(kinds, true)).map(redact_source);
        }
        if kinds == [Kind::Beat] {
            if let Some(f) = &mut found {
                f.weight = Weight::Ask;
                f.title = "A heartbeat sequence repeats".into();
                f.usual = "The importer may have replayed a batch. It does not identify the person or determine any invalid duration.".into();
            }
        }
        seen.findings.extend(found);
    }
    let typed = pick(&hands, false);
    let beats = pick(&[Kind::Beat], false);
    // A recorder's regular heartbeat is normal and must not be judged as typing.
    seen.findings.extend(machine(&typed, "typing and prompts"));
    seen.findings.extend(rounded(&typed));
    seen.findings.extend(unbroken(&typed));
    let own: Vec<Moment> = moments
        .iter()
        .filter(|m| m.here && !m.held && m.kind != Kind::Tool && (from..to).contains(&m.at))
        .copied()
        .collect();
    seen.findings.extend(arrival(&own));
    if typed.is_empty() && !beats.is_empty() {
        seen.findings.push(Finding::unknown(
            "heartbeats_only",
            "All of it came from a WakaTime plugin",
            "Heartbeats say a file was open. They don't say who typed, and anyone with the key can send them.".into(),
        ));
    }
    seen.prints = prints(&typed);

    if typed.len() + beats.len() < 15 {
        seen.findings.push(Finding::unknown(
            "little_activity",
            "Too little to compare",
            format!(
                "Only {} timing observations are available here, so patterns can't be checked.",
                typed.len() + beats.len()
            ),
        ));
    }
    seen
}

// The same stretch twice.

/// How far two moments can be apart and still be the same one moved: a tight match, and one that survives a copy
/// with a second or so of noise added.
const BIN: i64 = 250;
const WINDOWS: [i64; 2] = [2, 12];
/// Only moments after a pause this long are compared. Inside a burst, everybody's typing arrives at the editor's own
/// five second beat, so it lines up with anything.
const THINK: i64 = 10_000;

struct Copy {
    original: i64,
    copy: i64,
    matched: usize,
    of: usize,
    start: i64,
    end: i64,
    shift: i64,
}

/// Historical rows may explain an observed repetition. Only the submitted project's own rows in
/// the claim window may be the *destination*. One unrelated event must not transfer a whole day.
fn copied(history: &[Moment], submitted: &[Moment], what: &str) -> Option<Finding> {
    fn grouped(set: &[Moment]) -> BTreeMap<i64, Vec<i64>> {
        let mut days: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
        let mut last = i64::MIN / 2;
        for m in set {
            let quiet = m.at - last;
            last = m.at;
            if quiet >= THINK {
                days.entry(m.at.div_euclid(DAY_MS)).or_default().push(m.at);
            }
        }
        days.retain(|_, v| v.len() >= 12);
        days
    }
    let days = grouped(history);
    let targets = grouped(submitted);
    let mut found = Vec::new();
    for (bd, b) in &targets {
        for (ad, a) in days.range(..=bd) {
            found.extend(slide(*ad, a, *bd, b));
        }
    }
    // One copied day can match several others. The earliest is the original.
    let mut best: BTreeMap<i64, Copy> = BTreeMap::new();
    for copy in found {
        best.entry(copy.copy).or_insert(copy);
    }
    let worst = best.values().max_by_key(|c| c.matched)?;
    let seen = if worst.original == worst.copy {
        format!(
            "On {}, {} of {} {what} between {} and {} UTC repeat an earlier stretch of the same day, {} later, pause for pause.",
            day_name(worst.copy * DAY_MS),
            worst.matched,
            worst.of,
            clock(worst.start),
            clock(worst.end),
            length(worst.shift),
        )
    } else {
        format!(
            "On {}, {} of {} {what} between {} and {} UTC follow {} pause for pause, moved by {}.",
            day_name(worst.copy * DAY_MS),
            worst.matched,
            worst.of,
            clock(worst.start),
            clock(worst.end),
            day_name(worst.original * DAY_MS),
            length(worst.shift),
        )
    };
    let more = best.len() - 1;
    let seen = match more {
        0 => seen,
        1 => format!("{seen} One more day does the same."),
        _ => format!("{seen} {more} more days do the same."),
    };
    Some(Finding {
        id: format!(
            "copied_{}",
            what.split(' ').next().unwrap_or_default().to_lowercase()
        ),
        weight: Weight::Conflict,
        title: "A recorded sequence repeats".into(),
        seen,
        usual: "The recorder or an import may have repeated a session. Timing alone does not establish who did the work or what part of the day was affected."
            .into(),
        ask: format!(
            "Your activity on {} has the same pauses as an earlier stretch. How was that day recorded, and what did you work on?",
            best.keys()
                .take(5)
                .map(|d| day_name(d * DAY_MS))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        days: best.keys().map(|d| date(d * DAY_MS)).collect(),
        off: false,
    })
}

fn slide(a_day: i64, a: &[i64], b_day: i64, b: &[i64]) -> Option<Copy> {
    let same = a_day == b_day;
    // Busy days are cut to a stretch that is still far longer than chance could repeat.
    let (a, b) = (&a[..a.len().min(300)], &b[..b.len().min(900)]);
    // How far each moment is from every other, in quarter seconds. The same day always matches itself, and anything
    // nearer than ten minutes is the rhythm of one sitting.
    let mut apart: Vec<i32> = a
        .iter()
        .flat_map(|x| b.iter().map(move |y| y - x))
        .filter(|shift| !same || *shift >= 10 * MINUTE)
        .map(|shift| shift.div_euclid(BIN) as i32)
        .collect();
    apart.sort_unstable();
    for window in WINDOWS {
        // How many pairs share an offset, at every offset any pair has. Most offsets show what luck looks like.
        let mut heights: Vec<u32> = Vec::with_capacity(apart.len());
        let (mut top, mut at, mut low) = (0u32, 0i32, 0usize);
        for (high, bin) in apart.iter().enumerate() {
            while i64::from(bin - apart[low]) >= window {
                low += 1;
            }
            if apart.get(high + 1) == Some(bin) {
                continue;
            }
            let height = (high + 1 - low) as u32;
            heights.push(height);
            if height > top {
                (top, at) = (height, *bin);
            }
        }
        if top < 12 {
            continue;
        }
        let place = heights.len() - 1 - heights.len() / 200;
        let luck = *heights.select_nth_unstable(place).1 as usize;
        let shift = (i64::from(at) + 1) * BIN - window * BIN / 2;
        let slack = window * BIN / 2 + BIN;
        let (matched, start, end) = pairs(a, b, shift, slack);
        // Of the moments in the stretch that lines up, how many do. A copy can have gaps, or sit among real work, so
        // the side with fewer moments says how complete it is.
        let within = |day: &[i64], from: i64, to: i64| {
            day.iter().filter(|at| (from..=to).contains(*at)).count()
        };
        let of = within(b, start, end)
            .min(within(a, start - shift - slack, end - shift + slack))
            .max(matched);
        let enough = matched >= 12 && matched * 10 >= of * 6 && end - start >= 5 * MINUTE;
        if enough && matched >= 2 * luck + 6 {
            return Some(Copy {
                original: a_day,
                copy: b_day,
                matched,
                of,
                start,
                end,
                shift,
            });
        }
    }
    None
}

/// The same pauses played back faster or slower. Each pause compared with the one before it doesn't change with speed,
/// so six such steps in a row are as telling as the pauses themselves.
fn stretched(history: &[Moment], submitted: &[Moment], what: &str) -> Option<Finding> {
    fn runs(set: &[Moment]) -> (Vec<i64>, Vec<f64>) {
        let mut starts = vec![];
        let mut last = i64::MIN / 2;
        for m in set {
            if m.at - last >= THINK {
                starts.push(m.at);
            }
            last = m.at;
        }
        let gaps: Vec<_> = starts.windows(2).map(|w| w[1] - w[0]).collect();
        let steps = gaps
            .windows(2)
            .map(|w| (w[1] as f64 / w[0] as f64).log2() * 24.0)
            .collect();
        (starts, steps)
    }
    fn key(run: &[f64], half: f64) -> Option<[i16; RUN]> {
        let key: [i16; RUN] = std::array::from_fn(|k| (run[k] + half).round() as i16);
        let mut kinds = key;
        kinds.sort_unstable();
        (kinds.windows(2).filter(|w| w[0] != w[1]).count() >= 4).then_some(key)
    }
    // Every point of a target shape is in scope, not just its first timestamp.
    let (prior, prior_steps) = runs(history);
    let (target, target_steps) = runs(submitted);
    let mut known: HashMap<[i16; RUN], Vec<usize>> = HashMap::new();
    let mut hits: BTreeMap<i64, Vec<(usize, usize, f64)>> = BTreeMap::new();
    for half in [0.0, 0.5] {
        known.clear();
        for (j, run) in prior_steps.windows(RUN).enumerate() {
            if let Some(k) = key(run, half) {
                let entry = known.entry(k).or_default();
                if entry.len() < 20 {
                    entry.push(j);
                }
            }
        }
        for (i, run) in target_steps.windows(RUN).enumerate() {
            let Some(originals) = key(run, half).and_then(|k| known.get(&k)) else {
                continue;
            };
            for &j in originals {
                if target[i] - prior[j] < 10 * MINUTE {
                    continue;
                }
                let speed = (target[i + RUN + 1] - target[i]) as f64
                    / (prior[j + RUN + 1] - prior[j]) as f64;
                if (0.2..5.0).contains(&speed) {
                    hits.entry(target[i].div_euclid(DAY_MS))
                        .or_default()
                        .push((i, j, speed));
                }
            }
        }
    }
    // One run could be luck. Eight on one day, all at one speed and in order, can't be.
    let mut found = None;
    for (day, mut runs) in hits {
        runs.sort_by(|a, b| a.2.total_cmp(&b.2));
        let middle = runs[runs.len() / 2];
        let mut agree: Vec<usize> = runs
            .iter()
            .filter(|r| (r.2 / middle.2 - 1.0).abs() < 0.01)
            .map(|r| r.0)
            .collect();
        agree.sort_unstable();
        agree.dedup();
        if agree.len() >= 8 {
            found = Some((day, middle, agree.len()));
            break;
        }
    }
    let (day, (_, original, speed), runs) = found?;
    let change = ((speed - 1.0) * 100.0).round();
    let how = match change as i64 {
        0 => "at the same speed".into(),
        slower @ 1.. => format!("{slower}% slower"),
        faster => format!("{}% faster", -faster),
    };
    Some(Finding {
        id: "copied_stretched".into(),
        weight: Weight::Conflict,
        title: "A recorded sequence repeats".into(),
        seen: format!(
            "On {}, {runs} stretches of {what} have the pauses of {}, {how}.",
            day_name(day * DAY_MS),
            day_name(prior[original])
        ),
        usual: "A recorder or import can repeat a session. The timing does not identify who did the work.".into(),
        ask: format!(
            "Your activity on {} follows an earlier day, only {how}. How was that day recorded?",
            day_name(day * DAY_MS)
        ),
        days: vec![date(day * DAY_MS)],
        off: false,
    })
}

/// The longest stretch where moments of `a`, moved by `shift`, each meet one of `b`, allowing some to be missing.
fn pairs(a: &[i64], b: &[i64], shift: i64, slack: i64) -> (usize, i64, i64) {
    let mut met = Vec::new();
    let mut j = 0;
    for (i, x) in a.iter().enumerate() {
        while j < b.len() && b[j] < x + shift - slack {
            j += 1;
        }
        if j < b.len() && b[j] <= x + shift + slack {
            met.push((i, b[j]));
            j += 1;
        }
    }
    let (mut best, mut start) = ((0, 0, 0), 0);
    for k in 0..met.len() {
        // Four strangers in a row end a stretch.
        if k > 0 && met[k].0 - met[k - 1].0 > 4 {
            start = k;
        }
        if k + 1 - start > best.0 {
            best = (k + 1 - start, met[start].1, met[k].1);
        }
    }
    best
}

// A beat no hand keeps.

/// Forty pauses in a row, or a whole project's, that are too alike for a person.
fn machine(set: &[Moment], what: &str) -> Option<Finding> {
    let gaps: Vec<(i64, i64)> = set
        .windows(2)
        .map(|w| (w[0].at, w[1].at - w[0].at))
        .filter(|(_, gap)| *gap < 15 * MINUTE)
        .collect();
    // Some WakaTime plugins only know whole seconds, where equal pauses mean less.
    let seconds = set.iter().filter(|m| m.at % 1000 == 0).count() * 2 > set.len();
    let mut days: Vec<i64> = Vec::new();
    let mut shown = None;
    let run = if seconds { 80 } else { 40 };
    for w in gaps.windows(run) {
        let mut sorted: Vec<i64> = w.iter().map(|(_, gap)| *gap).collect();
        sorted.sort_unstable();
        let (low, middle, high) = (
            quantile(&sorted, 0.1),
            quantile(&sorted, 0.5),
            quantile(&sorted, 0.9),
        );
        if middle >= 700 && high - low <= if seconds { 0 } else { 40 } {
            shown.get_or_insert((w[0].0, middle));
            days.extend([w[0].0, w[run - 1].0].map(|at| at.div_euclid(DAY_MS)));
        }
    }
    days.sort_unstable();
    days.dedup();
    let harmless = "An accessibility tool, keyboard repeat or a test can send input on a schedule. The clock pattern does not establish who was working.";
    if let Some((at, middle)) = shown {
        return Some(Finding {
            id: "machine_beat".into(),
            weight: Weight::Ask,
            title: "Input arrived at a regular interval".into(),
            seen: format!(
                "From {} on {}, {run} pauses in a row between {what} are all {} within a few hundredths of a second.",
                clock(at),
                day_name(at),
                seconds_text(middle),
            ),
            usual: harmless.into(),
            ask: format!(
                "On {} your input came at an exact {} beat for a long stretch. What was running on your computer?",
                day_name(at),
                seconds_text(middle),
            ),
            days: days.iter().map(|d| date(d * DAY_MS)).collect(),
            off: false,
        });
    }
    // Real work has quick bursts and long thinks. A script that picks a random pause between two limits has neither.
    let mut sorted: Vec<i64> = gaps.iter().map(|(_, gap)| *gap).collect();
    if sorted.len() < 200 || set[0].kind == Kind::Beat {
        // A WakaTime plugin speaks every two minutes, so its pauses are alike for everyone.
        return None;
    }
    sorted.sort_unstable();
    let (middle, long) = (quantile(&sorted, 0.5), quantile(&sorted, 0.98));
    (middle >= 700 && long * 10 < middle * 22).then(|| {
        let mut days: Vec<i64> = gaps.iter().map(|(at, _)| at.div_euclid(DAY_MS)).collect();
        days.dedup();
        Finding {
            id: "no_long_pauses".into(),
            weight: Weight::Ask,
            title: "Input intervals have a narrow range".into(),
            seen: format!(
                "Across {} pauses between {what}, the usual one is {} and 98 in 100 are under {}.",
                sorted.len(),
                seconds_text(middle),
                seconds_text(long),
            ),
            usual: "A steady task, assisted input or the recorder’s reporting cadence can produce the same observation. It does not measure thinking time.".into(),
            ask: "Your activity has almost no short or long pauses. How did you work on this, and was anything typing for you?".into(),
            days: days.iter().map(|d| date(d * DAY_MS)).collect(),
            off: false,
        }
    })
}

/// Record a concentration of whole-second timestamps as a source-resolution question.
fn rounded(set: &[Moment]) -> Option<Finding> {
    let round: Vec<&Moment> = set.iter().filter(|m| m.at % 1000 == 0).collect();
    // One in a thousand lands on a whole second by luck, so eight, and a fifth of them all, can't be luck.
    (round.len() >= 8 && round.len() * 5 >= set.len()).then(|| {
        let mut days: Vec<i64> = round.iter().map(|m| m.at.div_euclid(DAY_MS)).collect();
        days.dedup();
        Finding {
            id: "round_times".into(),
            weight: Weight::Ask,
            title: "Check the recorder's time resolution".into(),
            seen: format!(
                "{} of {} moments of typing and prompting fall exactly on a whole second. A recorder or importer with whole-second resolution can produce this.",
                round.len(),
                set.len()
            ),
            usual: "Tandem's recorder writes thousandths of a second. Another tool that sends to Tandem might not.".into(),
            ask: "Some of your activity has times on exact seconds, which our recorder doesn't write. What sent it?".into(),
            days: days.iter().map(|d| date(d * DAY_MS)).collect(),
            off: false,
        }
    })
}

fn unbroken(set: &[Moment]) -> Option<Finding> {
    let mut best = (0, 0);
    let mut start = set.first()?.at;
    for w in set.windows(2) {
        if w[1].at - w[0].at > 20 * MINUTE {
            start = w[1].at;
        }
        if w[1].at - start > best.1 - best.0 {
            best = (start, w[1].at);
        }
    }
    let long = best.1 - best.0;
    (long >= 14 * HOUR).then(|| Finding {
        id: "no_break".into(),
        weight: Weight::Ask,
        title: "No break for a very long time".into(),
        seen: format!(
            "{} without a 20 minute break, from {} {} UTC. This is activity from this project inside the submitted window.",
            length(long),
            day_name(best.0),
            clock(best.0),
        ),
        usual: "A hackathon night, or two people on one account.".into(),
        ask: format!(
            "Around {} there is activity for {} without a break. What was that day like?",
            day_name(best.0),
            length(long)
        ),
        days: vec![date(best.0)],
        off: false,
    })
}

/// The server's own clock can't be set by the maker. Work that arrived as it happened is hard to make up later.
fn arrival(set: &[Moment]) -> Option<Finding> {
    if set.len() < 15 {
        return None;
    }
    let latency = |m: &Moment| m.received.saturating_sub(m.at);
    let future = set.iter().filter(|m| latency(m) < -2 * MINUTE).count();
    if future > 0 && future * 10 >= set.len() {
        return Some(Finding::unknown("clock_disagreement", "The recorder and server clocks disagree",
            "The two clocks cannot establish when this work arrived. This does not imply intent or change credited time.".into()));
    }
    let soon = set
        .iter()
        .filter(|m| (-2 * MINUTE..=15 * MINUTE).contains(&latency(m)))
        .count();
    let long = set.iter().filter(|m| latency(m) > 6 * HOUR).count();
    if soon * 10 >= set.len() * 9 {
        return Some(Finding {
            id: "arrived_live".into(),
            weight: Weight::Clear,
            title: "Received near the recorded time".into(),
            seen: format!(
                "{} of {} receipts were close to the recorded time, allowing for a small device-clock offset. This concerns delivery, not who was present.",
                soon,
                set.len()
            ),
            ..Finding::default()
        });
    }
    if long * 2 < set.len() {
        return None;
    }
    let mut arrivals: Vec<i64> = set
        .iter()
        .filter(|m| latency(m) > 6 * HOUR)
        .map(|m| m.received)
        .collect();
    arrivals.sort_unstable();
    let uploads = 1 + arrivals.windows(2).filter(|w| w[1] - w[0] > HOUR).count();
    let mut days: Vec<i64> = set
        .iter()
        .filter(|m| latency(m) > 6 * HOUR)
        .map(|m| m.at.div_euclid(DAY_MS))
        .collect();
    days.dedup();
    Some(Finding {
        id: "arrived_late".into(),
        weight: Weight::Unknown,
        title: "Most of it arrived long after".into(),
        seen: format!(
            "{} of {} moments reached Tandem more than 6 hours after they say they happened, in {}.",
            long,
            set.len(),
            if uploads == 1 { "one upload".into() } else { format!("{uploads} uploads") }
        ),
        usual: "A laptop that was offline, or a WakaTime plugin that caught up. Then other days usually arrived on time.".into(),
        ask: String::new(),
        days: days.iter().map(|d| date(d * DAY_MS)).collect(),
        off: false,
    })
}

// Finding the same stretch in another maker's project, long after the times themselves are deleted.

const RUN: usize = 6;

/// Six pauses in a row, reduced to one number, kept only when they are unusual enough that nobody else makes them. The
/// lowest of every five neighbours is kept, so any shared stretch of eleven pauses leaves the same number behind.
fn prints(set: &[Moment]) -> Vec<Print> {
    let gaps: Vec<i64> = set.windows(2).map(|w| w[1].at - w[0].at).collect();
    let mut often: HashMap<i64, u32> = HashMap::new();
    for gap in &gaps {
        *often.entry(*gap).or_default() += 1;
    }
    let all = gaps.len() as f64;
    let made: Vec<Option<i64>> = gaps
        .windows(RUN)
        .map(|run| {
            let mut kinds = run.to_vec();
            kinds.sort_unstable();
            kinds.dedup();
            // Repeating one pause says nothing new, so each length counts once.
            let bits: f64 = kinds
                .iter()
                .map(|g| (all / f64::from(often[g])).log2())
                .sum();
            (kinds.len() >= 5 && bits >= 30.0).then(|| {
                let mut hash = Sha256::new();
                hash.update(b"tandem rhythm 1");
                for gap in run {
                    hash.update(gap.to_le_bytes());
                }
                i64::from_le_bytes(hash.finalize()[..8].try_into().expect("eight bytes"))
            })
        })
        .collect();
    let mut kept: Vec<Print> = made
        .windows(5.min(made.len().max(1)))
        .filter_map(|near| near.iter().flatten().min().copied().map(Print))
        .collect();
    kept.sort_unstable_by_key(|p| p.0);
    kept.dedup();
    kept.truncate(4000);
    kept
}

fn clock(ms: i64) -> String {
    let minutes = ms.rem_euclid(DAY_MS) / MINUTE;
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

fn length(ms: i64) -> String {
    let minutes = (ms.abs() + MINUTE / 2) / MINUTE;
    let (days, hours, minutes) = (minutes / 1440, minutes / 60 % 24, minutes % 60);
    let mut parts = Vec::new();
    if days > 0 {
        parts.push(format!("{days} {}", if days == 1 { "day" } else { "days" }));
    }
    if hours > 0 {
        parts.push(format!("{hours}h"));
    }
    if minutes > 0 {
        parts.push(format!("{minutes}m"));
    }
    parts.join(" ")
}

fn seconds_text(ms: i64) -> String {
    match ms {
        ..120_000 => format!("{:.1}s", ms as f64 / 1000.0),
        _ => format!("{:.0} minutes", ms as f64 / 60_000.0),
    }
}
