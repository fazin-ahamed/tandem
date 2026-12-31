// SPDX-License-Identifier: AGPL-3.0-only
//! How often the activity checks are wrong, measured on made-up people whose habits are known, and on made-up fraud.
//! Honest families copy what the recorders really send: the editor's five second limit, WakaTime's two minutes, held
//! keys, daily routines. A flag that calls an honest maker a contradiction is the failure that matters most here.
//!
//! `cargo test -p tandem-server --release --test activity_benchmark -- --nocapture --ignored` prints the full table.
//! Made-up people show what the checks can tell apart. They don't show how common either kind is.

use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use std::collections::{BTreeMap, HashSet};
use tandem_server::checks::Weight;
use tandem_server::checks::activity::{Kind, Moment, Seen, look};

const S: i64 = 1000;
const M: i64 = 60 * S;
const H: i64 = 60 * M;
const DAY: i64 = 24 * H;
const START: i64 = 20_440 * DAY;

fn normal(r: &mut StdRng) -> f64 {
    let (a, b): (f64, f64) = (r.random::<f64>().max(1e-12), r.random());
    (-2.0 * a.ln()).sqrt() * (std::f64::consts::TAU * b).cos()
}

fn log(r: &mut StdRng, middle: f64, spread: f64) -> i64 {
    (middle * (normal(r) * spread).exp()) as i64
}

fn moment(r: &mut StdRng, at: i64, kind: Kind) -> Moment {
    Moment {
        at,
        received: at + r.random_range(2 * S..40 * S),
        kind,
        here: true,
        held: false,
    }
}

/// When a person sits down: one to three sittings a day, on most days.
fn sittings(r: &mut StdRng, days: i64) -> Vec<(i64, i64)> {
    let routine = r.random_range(9..19) * H;
    (0..days)
        .filter(|_| r.random_bool(0.75))
        .collect::<Vec<_>>()
        .into_iter()
        .flat_map(|day| {
            let count = r.random_range(1..=3);
            (0..count)
                .map(|i| {
                    let start =
                        START + day * DAY + routine + i * 2 * H + r.random_range(-20 * M..20 * M);
                    (start, start + r.random_range(25 * M..110 * M))
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Typing as the editor reports it: the first key after five quiet seconds, so steady typing beats just above five.
fn typist(r: &mut StdRng, days: i64) -> Vec<Moment> {
    let mut out = Vec::new();
    for (start, end) in sittings(r, days) {
        let mut at = start + r.random_range(0..S);
        while at < end {
            for _ in 0..log(r, 9.0, 0.9).clamp(1, 150) {
                out.push(moment(r, at, Kind::Typing));
                at += 5 * S + log(r, 110.0, 0.7).min(1500);
            }
            at += log(r, 25_000.0, 1.1);
        }
    }
    out
}

fn prompter(r: &mut StdRng, days: i64) -> Vec<Moment> {
    let mut out = Vec::new();
    for (start, end) in sittings(r, days) {
        let mut at = start + r.random_range(0..S);
        while at < end {
            out.push(moment(r, at, Kind::Prompt));
            let steps = r.random_range(2..14);
            let mut step = at + log(r, 4000.0, 0.5);
            for _ in 0..steps {
                out.push(moment(r, step, Kind::Tool));
                step += log(r, 6000.0, 0.9);
            }
            at = at.max(step) + log(r, 60_000.0, 0.9);
        }
    }
    out
}

/// A WakaTime plugin that only knows whole seconds and speaks at most every two minutes.
fn heartbeats(r: &mut StdRng, days: i64) -> Vec<Moment> {
    let mut out = Vec::new();
    for (start, end) in sittings(r, days) {
        let mut at = start / S * S;
        while at < end {
            out.push(moment(r, at, Kind::Beat));
            at += match r.random_bool(0.3) {
                true => log(r, 25_000.0, 0.8) / S * S + S,
                false => 120 * S + log(r, 3000.0, 1.0) / S * S,
            };
        }
    }
    out
}

fn mixed(r: &mut StdRng, days: i64) -> Vec<Moment> {
    let mut out = typist(r, days);
    out.extend(prompter(r, days));
    out
}

/// The same warm-up every morning at nine sharp, then real work. An agent on a schedule runs beside it.
fn routine(r: &mut StdRng, days: i64) -> Vec<Moment> {
    let mut out = Vec::new();
    for day in 0..days {
        let nine = START + day * DAY + 9 * H + r.random_range(0..2 * S);
        for i in 0..20 {
            let at = nine + i * 30 * S + r.random_range(-3 * S..3 * S);
            out.push(moment(r, at, Kind::Prompt));
        }
        let mut at = nine;
        for _ in 0..25 {
            out.push(moment(r, at, Kind::Tool));
            at += log(r, 8000.0, 0.35);
        }
    }
    out.extend(typist(r, days));
    out
}

fn held_keys(r: &mut StdRng, days: i64) -> Vec<Moment> {
    let mut out = typist(r, days);
    for i in 0..60 {
        out.push(Moment {
            held: true,
            ..moment(r, START + DAY + 8 * H + i * 5016, Kind::Typing)
        });
    }
    out
}

/// Offline for the whole project, then one upload.
fn offline(r: &mut StdRng, days: i64) -> Vec<Moment> {
    let mut out = mixed(r, days);
    for m in &mut out {
        m.received = START + days * DAY + r.random_range(0..5 * M);
    }
    out
}

/// One long night, with breaks to eat.
fn hackathon(r: &mut StdRng, days: i64) -> Vec<Moment> {
    let mut out = prompter(r, days);
    for part in 0..4 {
        let mut at = START + days * DAY - DAY + part * 6 * H;
        let end = at + 5 * H;
        while at < end {
            out.push(moment(r, at, Kind::Typing));
            at += 5 * S + log(r, 20_000.0, 1.2).min(15 * M);
        }
    }
    out
}

type Family = fn(&mut StdRng, i64) -> Vec<Moment>;

const HONEST: [(&str, Family); 8] = [
    ("types in an editor", typist),
    ("prompts an agent", prompter),
    ("does both", mixed),
    ("WakaTime plugin", heartbeats),
    ("same routine every day", routine),
    ("holds keys down", held_keys),
    ("offline the whole time", offline),
    ("a hackathon weekend", hackathon),
];

/// Copies the busiest day onto the three after it, with up to `noise` of jitter and some moments left out.
fn replay(r: &mut StdRng, base: Vec<Moment>, noise: i64, lose: f64) -> Vec<Moment> {
    let mut days: BTreeMap<i64, Vec<Moment>> = BTreeMap::new();
    for m in base {
        days.entry(m.at / DAY).or_default().push(m);
    }
    let best = days.values().max_by_key(|d| d.len()).unwrap().clone();
    let mut out = best.clone();
    for i in 1..4 {
        let shift = i * DAY + r.random_range(-3 * H..3 * H);
        for m in &best {
            if !r.random_bool(lose) {
                let jitter = if noise > 0 {
                    r.random_range(-noise..=noise)
                } else {
                    0
                };
                let at = m.at + shift + jitter;
                let mut copy = moment(r, at, m.kind);
                copy.held = m.held;
                out.push(copy);
            }
        }
    }
    out
}

fn beat(r: &mut StdRng, next: impl Fn(&mut StdRng) -> i64) -> Vec<Moment> {
    let mut out = Vec::new();
    for day in 0..6 {
        let mut at = START + day * DAY + 15 * H + r.random_range(0..H);
        let end = at + 3 * H;
        while at < end {
            out.push(moment(r, at, Kind::Typing));
            at += next(r);
        }
    }
    out
}

const FRAUD: [(&str, bool, Family); 15] = [
    ("the same day again, exactly", true, |r, d| {
        let base = typist(r, d);
        replay(r, base, 0, 0.0)
    }),
    ("again, 0.2 s of noise", true, |r, d| {
        let base = typist(r, d);
        replay(r, base, 200, 0.0)
    }),
    ("again, 1 s of noise, a fifth left out", true, |r, d| {
        let base = typist(r, d);
        replay(r, base, 1000, 0.2)
    }),
    ("the same prompts again", true, |r, d| {
        let base = prompter(r, d);
        replay(r, base, 200, 0.1)
    }),
    ("the same heartbeats again", true, |r, d| {
        let base = heartbeats(r, d);
        replay(r, base, 0, 0.0)
    }),
    ("one hour pasted into real days", true, |r, d| {
        let mut base = typist(r, d);
        base.sort_by_key(|m| m.at);
        // The fullest hour, so it really is one.
        let from = (0..base.len())
            .step_by(5)
            .map(|i| base[i].at)
            .max_by_key(|from| {
                base.partition_point(|m| m.at < from + H) - base.partition_point(|m| m.at < *from)
            })
            .unwrap();
        let piece: Vec<Moment> = base
            .iter()
            .filter(|m| (from..from + H).contains(&m.at))
            .copied()
            .collect();
        for i in 1..5 {
            for m in &piece {
                let jitter = r.random_range(-100..100);
                base.push(moment(r, m.at + i * DAY + 4 * H + jitter, m.kind));
            }
        }
        base
    }),
    ("twenty minutes on a loop", true, |r, d| {
        let base = typist(r, d);
        let from = base[0].at;
        let piece: Vec<Moment> = base.into_iter().filter(|m| m.at < from + 20 * M).collect();
        (0..9)
            .flat_map(|i| {
                piece
                    .iter()
                    .map(|m| moment(r, m.at + i * 20 * M, m.kind))
                    .collect::<Vec<_>>()
            })
            .collect()
    }),
    ("a key every 30 s", true, |r, _| {
        beat(r, |r| 30 * S + r.random_range(-8..8))
    }),
    ("a random pause, 20 to 40 s", true, |r, _| {
        beat(r, |r| r.random_range(20 * S..40 * S))
    }),
    ("a random pause, 5 to 60 s", true, |r, _| {
        beat(r, |r| r.random_range(5 * S..60 * S))
    }),
    ("times on whole seconds", true, |r, d| {
        let mut out = typist(r, d);
        for m in &mut out {
            m.at = m.at / S * S;
        }
        out
    }),
    ("played back 5% slower", true, |r, d| {
        let base = typist(r, d);
        let first = base[0].at / DAY;
        let day: Vec<Moment> = base
            .iter()
            .filter(|m| m.at / DAY == first)
            .copied()
            .collect();
        let mut out = day.clone();
        for m in &day {
            let slow = day[0].at + (m.at - day[0].at) * 105 / 100;
            out.push(moment(r, slow + DAY, m.kind));
        }
        out
    }),
    // These get through, and nothing that only reads times could stop them.
    ("copied with a new random pause each time", false, |r, d| {
        let base = typist(r, d);
        let first = base[0].at / DAY;
        let day: Vec<Moment> = base
            .iter()
            .filter(|m| m.at / DAY == first)
            .copied()
            .collect();
        let mut out = day.clone();
        let mut at = day[0].at + DAY;
        for w in day.windows(2) {
            out.push(moment(r, at, Kind::Typing));
            at += (w[1].at - w[0].at) * r.random_range(70..130) / 100;
        }
        out
    }),
    ("random pauses shaped like a person's", false, |r, d| {
        typist(r, d)
    }),
    ("a real person doing nothing useful", false, |r, d| {
        prompter(r, d)
    }),
];

fn seen(moments: &mut [Moment]) -> Seen {
    look(moments, START, START + 40 * DAY)
}

fn strong(seen: &Seen) -> Vec<String> {
    seen.findings
        .iter()
        .filter(|f| f.weight == Weight::Conflict)
        .map(|f| f.id.clone())
        .collect()
}

fn asked(seen: &Seen) -> Vec<String> {
    seen.findings
        .iter()
        .filter(|f| f.weight == Weight::Ask)
        .map(|f| f.id.clone())
        .collect()
}

/// The most errors a rate could hide behind, with 95% confidence.
fn at_most(hits: usize, of: usize) -> f64 {
    let (n, p, z) = (of as f64, hits as f64 / of as f64, 1.96);
    if hits == 0 {
        return 3.0 / n;
    }
    (p + z * z / (2.0 * n) + z * (p * (1.0 - p) / n + z * z / (4.0 * n * n)).sqrt())
        / (1.0 + z * z / n)
}

struct Row {
    name: &'static str,
    /// Fraud the checks are meant to catch. None for honest people.
    expected: Option<bool>,
    strong: usize,
    asked: usize,
    any: usize,
    what: BTreeMap<String, usize>,
}

fn measure(people: u64) -> Vec<Row> {
    let honest = HONEST.map(|(name, make)| (name, None, make));
    let fraud = FRAUD.map(|(name, expected, make)| (name, Some(expected), make));
    let families: Vec<_> = honest.into_iter().chain(fraud).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done = std::sync::Mutex::new(Vec::new());
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().div_ceil(2));
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some((name, expected, make)) = families.get(i) else {
                        break;
                    };
                    let mut row = Row {
                        name,
                        expected: *expected,
                        strong: 0,
                        asked: 0,
                        any: 0,
                        what: BTreeMap::new(),
                    };
                    for seed in 0..people {
                        let mut r = StdRng::seed_from_u64(seed * 77 + i as u64 * 1_000_003);
                        let days = r.random_range(6..29);
                        let found = seen(&mut make(&mut r, days));
                        let (strong, asked) = (strong(&found), asked(&found));
                        row.strong += usize::from(!strong.is_empty());
                        row.asked += usize::from(!asked.is_empty());
                        row.any += usize::from(!strong.is_empty() || !asked.is_empty());
                        for id in strong.into_iter().chain(asked) {
                            *row.what.entry(id).or_default() += 1;
                        }
                    }
                    done.lock().unwrap().push((i, row));
                }
            });
        }
    });
    let mut rows = done.into_inner().unwrap();
    rows.sort_by_key(|(i, _)| *i);
    rows.into_iter().map(|(_, row)| row).collect()
}

#[test]
fn honest_people_are_left_alone_and_copies_are_noticed() {
    let people = 12;
    for row in measure(people) {
        match row.expected {
            None => assert_eq!(row.strong, 0, "{}: {:?}", row.name, row.what),
            Some(true) => assert!(
                row.any as u64 >= people - 1,
                "{}: {} of {people}",
                row.name,
                row.any
            ),
            Some(false) => {}
        }
    }
}

#[test]
#[ignore = "prints the full table"]
fn full_table() {
    let people = std::env::var("PEOPLE")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(200);
    for row in measure(people) {
        let limit = 100.0 * at_most(row.strong, people as usize);
        match row.expected {
            None => println!(
                "honest  {:<40} contradiction {:>4}/{people} (at most {limit:.2}%)  question {:>4}  {:?}",
                row.name, row.strong, row.asked, row.what
            ),
            Some(_) => println!(
                "fraud   {:<40} contradiction {:>4}/{people}  noticed {:>4}  {:?}",
                row.name, row.strong, row.any, row.what
            ),
        }
    }
}

/// Two people never share a print, and a copied account does even when every time is moved.
#[test]
fn prints_find_a_copy_in_another_account_and_nothing_else() {
    let window =
        |m: &mut Vec<Moment>| -> HashSet<i64> { seen(m).prints.iter().map(|p| p.0).collect() };
    let people: Vec<HashSet<i64>> = (0..40)
        .map(|seed| {
            let mut r = StdRng::seed_from_u64(seed);
            window(&mut HONEST[(seed % 4) as usize].1(&mut r, 14))
        })
        .collect();
    for i in 0..people.len() {
        for j in 0..i {
            assert!(
                people[i].intersection(&people[j]).count() < 2,
                "{i} and {j}"
            );
        }
    }
    let mut r = StdRng::seed_from_u64(9);
    let mut real = typist(&mut r, 14);
    let mut copy: Vec<Moment> = real
        .iter()
        .map(|m| Moment {
            at: m.at + 3 * DAY + 12_345,
            ..*m
        })
        .collect();
    let (real, copy) = (window(&mut real), window(&mut copy));
    assert!(real.intersection(&copy).count() > 20);
}

/// The same submitted history must stay reviewable if its maker is also active on another project.
/// An identical scheduled tool run, or a pattern only in the other project, is not a human contradiction.
#[test]
fn overlapping_editors_preserve_human_evidence_without_condemning_tools() {
    let mut r = StdRng::seed_from_u64(3741);
    let mut t = START + 9 * H;
    let mut first = vec![];
    for _ in 0..65 {
        t += r.random_range(20 * S..154 * S);
        first.push(moment(&mut r, t, Kind::Typing));
    }
    let dest: Vec<_> = first
        .iter()
        .map(|m| Moment {
            at: m.at + DAY,
            received: m.received + DAY,
            ..*m
        })
        .collect();
    let mut both = first.clone();
    both.extend(dest.iter().copied());
    let mut other = first[0].at - S;
    while other < first.last().unwrap().at {
        let mut busy = moment(&mut r, other, Kind::Typing);
        busy.here = false;
        both.push(busy);
        other += 5 * S + r.random_range(101..2000);
    }
    let lo = START + DAY;
    let hi = lo + DAY;
    let got = look(&mut both, lo, hi);
    assert!(got.findings.iter().any(|f| f.id.starts_with("copied_")));
    assert!(got.findings.iter().all(|f| !f.off));
    assert!(got.findings.iter().any(|f| {
        f.id.starts_with("copied_")
            && f.seen
                .contains("Source details outside the submission are not shown")
    }));

    for m in &mut both {
        m.kind = Kind::Tool;
    }
    let got = look(&mut both, lo, hi);
    assert!(
        got.findings
            .iter()
            .all(|f| f.weight != Weight::Conflict && f.weight != Weight::Ask)
    );
    let mut others: Vec<_> = first
        .into_iter()
        .chain(dest)
        .map(|mut m| {
            m.here = false;
            m
        })
        .collect();
    others.push(moment(&mut r, lo + 15 * M, Kind::Typing));
    assert!(
        !look(&mut others, lo, hi)
            .findings
            .iter()
            .any(|f| f.id.starts_with("copied_"))
    );
}

/// One real person's 22 days, when a private export of them is on this computer: lines of `at,kind`.
#[test]
#[ignore = "needs a private file"]
fn one_real_person() {
    let text = std::fs::read_to_string(std::env::var("TANDEM_ACTIVITY_CONTROL").unwrap()).unwrap();
    let mut moments: Vec<Moment> = text
        .lines()
        .map(|line| {
            let (at, kind) = line.split_once(',').unwrap();
            let at = at.parse().unwrap();
            Moment {
                at,
                received: at + S,
                kind: match kind {
                    "tool" => Kind::Tool,
                    _ => Kind::Prompt,
                },
                here: true,
                held: false,
            }
        })
        .collect();
    let now = std::time::Instant::now();
    let found = look(&mut moments, 0, i64::MAX);
    println!(
        "{} moments in {:?}, {} prints",
        moments.len(),
        now.elapsed(),
        found.prints.len()
    );
    for f in &found.findings {
        println!("{:?} {}: {}", f.weight, f.id, f.seen);
    }
    assert!(strong(&found).is_empty());
}
