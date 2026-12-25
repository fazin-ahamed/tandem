// SPDX-License-Identifier: AGPL-3.0-only
//! Runs Tandem, Kairos and Hindsight over the same made-up days and compares each with what really happened.

mod blind;
mod fresh;
mod hindsight;
mod kairos;
mod sealed;
mod tandem;
mod world;

use std::hint::black_box;
use std::time::{Duration, Instant};
use tandem_engine::Policy;
use world::{Truth, World};

const TOOLS: [&str; 3] = ["Tandem", "Kairos", "Hindsight"];

/// Seconds over a set of days. `watched` is what a tool credited while the person only looked on.
#[derive(Clone, Copy, Default)]
struct Score {
    work: f64,
    missed: f64,
    invented: f64,
    watch: f64,
    watched: f64,
    /// Work credited to the wrong project.
    misplaced: f64,
}

fn compare(world: &World, spans: &[(i64, i64, u8)]) -> Score {
    let mut mine = vec![0.0f64; world.secs.len()];
    let mut placed = vec![0.0f64; world.secs.len()];
    let mut outside = 0.0;
    for &(from, to, project) in spans {
        let mut at = from;
        while at < to {
            let second = at.div_euclid(1000);
            let until = ((second + 1) * 1000).min(to);
            let part = (until - at) as f64 / 1000.0;
            match world.secs.get(second.max(0) as usize).filter(|_| second >= 0) {
                Some(s) => {
                    mine[second as usize] += part;
                    if s.project == project {
                        placed[second as usize] += part;
                    }
                }
                None => outside += part,
            }
            at = until;
        }
    }
    let mut score = Score { invented: outside, ..Default::default() };
    for ((s, &got), &placed) in world.secs.iter().zip(&mine).zip(&placed) {
        match s.truth {
            Truth::Work => {
                score.work += 1.0;
                score.missed += (1.0 - got).max(0.0);
                score.invented += (got - 1.0).max(0.0);
                score.misplaced += (got - placed).max(0.0);
            }
            Truth::Watch => {
                score.watch += 1.0;
                score.watched += got;
            }
            Truth::Off => score.invented += got,
        }
    }
    score
}

fn add(a: &mut Score, b: Score) {
    a.work += b.work;
    a.missed += b.missed;
    a.invented += b.invented;
    a.watch += b.watch;
    a.watched += b.watched;
    a.misplaced += b.misplaced;
}

fn score(world: &World, policy: &Policy) -> [Score; 3] {
    let secs = world.secs.len() as u32;
    let events = tandem::observe(world);
    [
        compare(world, &tandem::spans(&tandem::ledger(&events, secs, policy))),
        compare(world, &kairos::score(&kairos::observe(world))),
        compare(world, &hindsight::score(&hindsight::observe(world), secs)),
    ]
}

/// Seconds of work inside real struggles, and how many a tool's struggle time gets wrong. Looking on is neither.
fn struggle_time(world: &World, mine: &tandem::Struggles) -> (f64, f64) {
    let mut counted = vec![0.0; world.secs.len()];
    for &(from, to) in &mine.counted {
        for second in from / 1000..(to + 999) / 1000 {
            let part = (to.min((second + 1) * 1000) - from.max(second * 1000)) as f64 / 1000.0;
            if let Some(c) = counted.get_mut(second as usize) {
                *c += part;
            }
        }
    }
    let mut inside = vec![false; world.secs.len()];
    for s in &world.struggles {
        inside[s.from as usize..s.to as usize].fill(true);
    }
    let (mut real, mut wrong) = (0.0, 0.0);
    for ((s, got), inside) in world.secs.iter().zip(counted).zip(inside) {
        match s.truth {
            Truth::Work if inside => {
                real += 1.0;
                wrong += (1.0 - got as f64).abs();
            }
            Truth::Watch if inside => {}
            _ => wrong += got,
        }
    }
    (real, wrong)
}

fn row(name: &str, cells: [String; 3]) {
    println!("| {name} | {} | {} | {} |", cells[0], cells[1], cells[2]);
}

fn head(title: &str) {
    println!("\n### {title}\n\n| | {} | {} | {} |\n|---|---:|---:|---:|", TOOLS[0], TOOLS[1], TOOLS[2]);
}

fn median(mut times: Vec<Duration>) -> Duration {
    times.sort();
    times[times.len() / 2]
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let held_out = args.iter().any(|a| a == "held-out");
    let days: u64 = args.iter().find_map(|a| a.parse().ok()).unwrap_or(40);
    let salt = if held_out { 0x5EED_0000 } else { 0x0DE7_0000 };
    let policy_text = if args.iter().any(|a| a == "v5") {
        include_str!("../../../policies/strict-v5.toml")
    } else if args.iter().any(|a| a == "v4") {
        include_str!("../../../policies/strict-v4.toml")
    } else if args.iter().any(|a| a == "v3") {
        include_str!("../../../policies/strict-v3.toml")
    } else if args.iter().any(|a| a == "v1") {
        include_str!("../../../policies/strict-v1.toml")
    } else {
        include_str!("../../../policies/strict-v2.toml")
    };
    // Compare the same generators on disjoint days without changing their defaults.
    let first_day = args.iter().find_map(|a| a.strip_prefix("start-day="))
        .map_or(0, |d| d.parse::<u64>().expect("a day number"));
    assert!(days > 0 && first_day < 1000 && days <= 1000 - first_day, "day ranges must stay within a family");
    let policy = match std::env::var("POLICY_EDIT") {
        Ok(edits) => {
            let mut text = policy_text.to_owned();
            for edit in edits.split(',') {
                let (key, value) = edit.split_once('=').expect("key=value");
                let line = text.lines().find(|l| l.starts_with(&format!("{key} "))).expect("a policy key").to_owned();
                text = text.replace(&line, &format!("{key} = {value}"));
            }
            Policy::from_toml(&text).expect("a valid policy")
        }
        Err(_) => Policy::from_toml(policy_text).expect("a valid policy"),
    };
    tandem::WINDOWS.store(args.iter().any(|a| a == "windows"), std::sync::atomic::Ordering::Relaxed);
    tandem::BROWSER.store(args.iter().any(|a| a == "browser"), std::sync::atomic::Ordering::Relaxed);
    // Three sets by authors who had not seen how any of the three tools decides. `blind` and `fresh` have since been
    // tuned against.
    let set = args.iter().map(String::as_str).find(|a| matches!(*a, "blind" | "fresh" | "sealed" | "held-out")).unwrap_or("tuning");
    let (honest_kinds, dishonest_kinds): (&[&'static str], &[&'static str]) = match set {
        "blind" => (&blind::HONEST, &blind::DISHONEST),
        "fresh" => (&fresh::HONEST, &fresh::DISHONEST),
        "sealed" => (&sealed::HONEST, &sealed::DISHONEST),
        _ => (&world::HONEST, &world::DISHONEST),
    };
    let honest = |name: &'static str, seed| match set {
        "blind" => blind::honest(name, seed, 4.0),
        "fresh" => fresh::honest(name, seed, 4.0),
        "sealed" => sealed::honest(name, seed, 4.0),
        _ => world::honest(name, seed, 4.0, held_out),
    };
    let dishonest = |name: &'static str, seed| match set {
        "blind" => blind::dishonest(name, seed, 4.0),
        "fresh" => fresh::dishonest(name, seed, 4.0),
        "sealed" => sealed::dishonest(name, seed, 4.0),
        _ => world::dishonest(name, seed, 4.0, held_out),
    };
    let seed = |family: usize, day: u64| salt + family as u64 * 1000 + first_day + day;

    println!("{} days a family, {} worlds, policy {}", days, set, policy.id);

    if first_day != 0 { println!("Starting at day {first_day}"); }
    head("Honest days: wrong seconds per hour of work (missed + invented)");
    let mut all = [Score::default(); 3];
    for (f, name) in honest_kinds.iter().enumerate() {
        let mut total = [Score::default(); 3];
        for day in 0..days {
            let world = honest(name, seed(f, day));
            for (t, s) in total.iter_mut().zip(score(&world, &policy)) {
                add(t, s);
            }
        }
        row(name, total.map(|s| {
            format!("{:.0} ({:.0} + {:.0})", (s.missed + s.invented) / s.work * 3600.0, s.missed / s.work * 3600.0, s.invented / s.work * 3600.0)
        }));
        for (a, s) in all.iter_mut().zip(total) {
            add(a, s);
        }
    }
    row("**all**", all.map(|s| {
        format!("**{:.0}** ({:.0} + {:.0})", (s.missed + s.invented) / s.work * 3600.0, s.missed / s.work * 3600.0, s.invented / s.work * 3600.0)
    }));
    row("watching credited", all.map(|s| format!("{:.0}%", s.watched / s.watch * 100.0)));
    row("if watching is work", all.map(|s| format!("{:.0}", (s.missed + s.invented + s.watch - s.watched) / (s.work + s.watch) * 3600.0)));
    row("if watching is not", all.map(|s| format!("{:.0}", (s.missed + s.invented + s.watched) / s.work * 3600.0)));
    row("wrong project", all.map(|s| format!("{:.0}", s.misplaced / s.work * 3600.0)));

    head("Nobody there: seconds credited per hour");
    let mut sums = [0.0; 3];
    for (f, name) in dishonest_kinds.iter().enumerate() {
        let (mut total, mut hours) = ([0.0; 3], 0.0);
        for day in 0..days {
            let world = dishonest(name, seed(f + 50, day));
            hours += world.secs.len() as f64 / 3600.0;
            for (t, s) in total.iter_mut().zip(score(&world, &policy)) {
                *t += s.invented;
            }
        }
        row(name, total.map(|t| format!("{:.0}", t / hours)));
        for (a, t) in sums.iter_mut().zip(total) {
            *a += t / hours / dishonest_kinds.len() as f64;
        }
    }
    row("**mean**", sums.map(|s| format!("**{s:.0}**")));

    println!("\n### Problems worked through\n");
    let (mut truth, mut tandem_tp, mut tandem_n, mut peer_tp, mut peer_n, mut solvable) = (0u64, 0u64, 0u64, 0u64, 0u64, 0u64);
    let (mut worked, mut time_error) = (0.0, 0.0);
    let mut loops = Vec::new();
    for (f, name) in honest_kinds.iter().enumerate() {
        let before = [tandem_tp, tandem_n, truth, peer_tp, peer_n, solvable];
        for day in 0..days {
            let world = honest(name, seed(f, day));
            let secs = world.secs.len() as u32;
            truth += world.struggles.len() as u64;
            let events = tandem::observe(&world);
            let ledger = tandem::ledger(&events, secs, &policy);
            let mine = tandem::struggles(&events, &ledger);
            let mut left = mine.found.clone();
            for s in &world.struggles {
                let hit = left.iter().position(|&(from, to, p)| {
                    let (a, b) = (i64::from(s.from) * 1000, i64::from(s.to) * 1000);
                    let both = (to.min(b) - from.max(a)).max(0);
                    p == s.project && both * 2 >= to.max(b) - from.min(a)
                });
                if let Some(hit) = hit {
                    left.swap_remove(hit);
                    tandem_tp += 1;
                }
            }
            tandem_n += mine.found.len() as u64;
            // Hindsight counts only what got solved, and keeps no more than a number for the day, so every one that
            // could be right is taken as right.
            let solved = world.struggles.iter().filter(|s| s.solved).count() as u64;
            let theirs = hindsight::struggles(&hindsight::observe(&world), secs);
            solvable += solved;
            peer_tp += theirs.min(solved);
            peer_n += theirs;
            let (real, wrong) = struggle_time(&world, &mine);
            worked += real;
            time_error += wrong;
        }
        let now = [tandem_tp, tandem_n, truth, peer_tp, peer_n, solvable];
        let [tp, n, real, theirs, reported, solved]: [u64; 6] = std::array::from_fn(|i| now[i] - before[i]);
        loops.push(format!("- {name}: {tp} / {n} / {real}, Hindsight {theirs} / {reported} / {solved} solved"));
    }
    let f1 = |tp: u64, n: u64, real: u64| 2.0 * tp as f64 / (n + real) as f64;
    println!("| | Tandem | Kairos | Hindsight |\n|---|---:|---:|---:|");
    row("found / reported / real", [format!("{tandem_tp} / {tandem_n} / {truth}"), "no such figure".into(), format!("{peer_tp} / {peer_n} / {solvable} solved")]);
    row("F1", [format!("{:.3}", f1(tandem_tp, tandem_n, truth)), "-".into(), format!("{:.3}", f1(peer_tp, peer_n, solvable))]);
    row("struggle time, wrong seconds", [format!("{:.0}%", time_error / worked * 100.0), "-".into(), "-".into()]);

    if args.iter().any(|a| a == "metrics") {
        let t = all[0];
        println!("metrics {}", serde_json::json!({
            "work_error": (t.missed + t.invented) * 3600.0 / t.work,
            "missed": t.missed * 3600.0 / t.work,
            "invented": t.invented * 3600.0 / t.work,
            "watch": t.watched * 100.0 / t.watch,
            "misplaced": t.misplaced * 3600.0 / t.work,
            "unattended": sums[0],
            "loop_error": time_error * 100.0 / worked,
            "loop_f1": f1(tandem_tp, tandem_n, truth),
        }));
    }
    if args.iter().any(|a| a == "why") {
        println!("\nFound / reported / real:\n\n{}\n", loops.join("\n"));
        let mut why = std::collections::BTreeMap::new();
        for (f, name) in honest_kinds.iter().enumerate() {
            for day in 0..days {
                let world = honest(name, seed(f, day));
                let ledger = tandem::ledger(&tandem::observe(&world), world.secs.len() as u32, &policy);
                tandem::explain(&world, &ledger, &mut why);
            }
        }
        for (f, name) in dishonest_kinds.iter().enumerate() {
            let (mut why, mut hours) = (std::collections::BTreeMap::new(), 0.0);
            for day in 0..days {
                let world = dishonest(name, seed(f + 50, day));
                hours += world.secs.len() as f64 / 3600.0;
                let ledger = tandem::ledger(&tandem::observe(&world), world.secs.len() as u32, &policy);
                tandem::explain(&world, &ledger, &mut why);
            }
            let mut why: Vec<_> = why.into_iter().collect();
            why.sort_by(|a, b| b.1.total_cmp(&a.1));
            let top: Vec<String> = why.iter().take(4).map(|(what, secs)| format!("{} {:.0}", what.trim_start_matches("invented "), secs / hours)).collect();
            println!("- {name}: {}", top.join(", "));
        }
        println!("\n### Tandem's wrong seconds per hour of work, by where they come from\n");
        let mut why: Vec<_> = why.into_iter().collect();
        why.sort_by(|a, b| b.1.total_cmp(&a.1));
        for (what, secs) in why.iter().take(14) {
            println!("- {what}: {:.0}", secs / all[0].work * 3600.0);
        }
    }
    if args.iter().any(|a| a == "sums") {
        let mut worlds = Vec::new();
        for day in 0..days {
            worlds.extend(honest_kinds.iter().enumerate().map(|(f, name)| honest(name, seed(f, day))));
            worlds.extend(dishonest_kinds.iter().enumerate().map(|(f, name)| dishonest(name, seed(f + 50, day))));
        }
        arithmetic(&worlds, &policy);
    }
    if args.iter().any(|a| a == "speed") {
        speed(&policy);
    }
}

/// Milliseconds credited more than once.
fn twice(spans: &[(i64, i64, u8)]) -> i64 {
    let mut spans = spans.to_vec();
    spans.sort_unstable();
    let (mut end, mut twice) = (i64::MIN / 2, 0);
    for (from, to, _) in spans {
        twice += (end.min(to) - from).max(0);
        end = end.max(to);
    }
    twice
}

/// Milliseconds credited in one count and not, or to another project, in the other.
fn differ(a: &[(i64, i64, u8)], b: &[(i64, i64, u8)]) -> i64 {
    let mut edges: Vec<(i64, u8, i64)> = Vec::new();
    for (spans, sign) in [(a, 1), (b, -1)] {
        edges.extend(spans.iter().flat_map(|&(from, to, p)| [(from, p, sign), (to, p, -sign)]));
    }
    edges.sort_unstable();
    let (mut open, mut last, mut total) = ([0i64; 256], i64::MIN, 0);
    for (at, p, sign) in edges {
        if open.iter().any(|&n| n != 0) {
            total += at - last;
        }
        open[usize::from(p)] += sign;
        last = at;
    }
    total
}

/// Everything twice, in an order that has nothing to do with time.
fn redeliver<T: Clone>(events: &[T]) -> Vec<T> {
    let mut out: Vec<(u64, T)> = events.iter().chain(events).enumerate()
        .map(|(i, e)| ((i as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15), e.clone())).collect();
    out.sort_by_key(|(key, _)| *key);
    out.into_iter().map(|(_, e)| e).collect()
}

fn arithmetic(worlds: &[World], policy: &Policy) {
    let (mut double, mut moved) = ([0i64; 3], [0i64; 3]);
    for world in worlds {
        let secs = world.secs.len() as u32;
        let (t, k, h) = (tandem::observe(world), kairos::observe(world), hindsight::observe(world));
        // Kairos numbers its events, and its server keeps one of each number and scores them in that order.
        let mut numbered = redeliver(&k.iter().cloned().enumerate().collect::<Vec<_>>());
        numbered.sort_by_key(|(n, _)| *n);
        numbered.dedup_by_key(|(n, _)| *n);
        let again: Vec<_> = numbered.into_iter().map(|(_, e)| e).collect();
        // Hindsight's server keeps one of each id and orders them by time alone.
        let mut once = redeliver(&h);
        once.sort_by_key(|e| e.id);
        once.dedup_by_key(|e| e.id);
        once.sort_by_key(|e| e.ts);
        let counts = [
            [tandem::spans(&tandem::ledger(&t, secs, policy)), tandem::spans(&tandem::ledger(&redeliver(&t), secs, policy))],
            [kairos::score(&k), kairos::score(&again)],
            [hindsight::score(&h, secs), hindsight::score(&once, secs)],
        ];
        for (i, [one, other]) in counts.iter().enumerate() {
            double[i] += twice(one);
            moved[i] += differ(one, other);
        }
    }
    let hours = worlds.iter().map(|w| w.secs.len() as f64 / 3600.0).sum::<f64>();
    println!("\n### Sums, seconds per hour\n\n| | Tandem | Kairos | Hindsight |\n|---|---:|---:|---:|");
    row("credited twice", double.map(|ms| format!("{:.2}", ms as f64 / 1000.0 / hours)));
    row("changed by a repeated, shuffled upload", moved.map(|ms| format!("{:.2}", ms as f64 / 1000.0 / hours)));
}

fn speed(policy: &Policy) {
    println!("\n### CPU time to score one history, median\n\n| history | Tandem | Kairos | Hindsight |\n|---|---:|---:|---:|");
    for hours in [4.0, 40.0, 200.0] {
        let world = world::honest("quick_turns", 7, hours, false);
        let secs = world.secs.len() as u32;
        let (t, k, h) = (tandem::observe(&world), kairos::observe(&world), hindsight::observe(&world));
        let rounds = if hours > 100.0 { 9 } else { 25 };
        let time = |f: &dyn Fn()| {
            median((0..rounds).map(|_| {
                let from = Instant::now();
                f();
                from.elapsed()
            }).collect())
        };
        let times = [
            time(&|| { black_box(tandem::ledger(black_box(&t), secs, policy)); }),
            time(&|| { black_box(kairos::score(black_box(&k))); }),
            time(&|| { black_box(hindsight::score(black_box(&h), secs)); }),
        ];
        let digests = time(&|| { black_box(t.iter().map(|e| e.digest()[0] as u64).sum::<u64>()); });
        eprintln!("{hours} h: event digests alone {:.2} ms", digests.as_secs_f64() * 1000.0);
        let counts = [t.len(), k.len(), h.len()];
        let cells: [String; 3] = std::array::from_fn(|i| {
            format!("{:.2} ms ({} events)", times[i].as_secs_f64() * 1000.0, counts[i])
        });
        row(&format!("{hours} h"), cells);
    }
}

#[cfg(test)]
mod tests {
    use super::{differ, twice};

    #[test]
    fn the_arithmetic_check_sees_a_planted_mistake() {
        let right = [(0, 1000, 1), (1000, 2000, 2)];
        assert_eq!((twice(&right), differ(&right, &right)), (0, 0));
        assert_eq!(twice(&[(0, 1000, 1), (400, 2000, 2)]), 600);
        assert_eq!(differ(&right, &[(0, 1000, 1), (1000, 1700, 2)]), 300);
        assert_eq!(differ(&right, &[(0, 1000, 1), (1000, 2000, 1)]), 1000);
    }
}
