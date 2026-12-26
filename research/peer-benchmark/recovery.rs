// SPDX-License-Identifier: AGPL-3.0-only
//! Matched four-hour histories. None have a selected-pane receipt, so the
//! scoped trial must abstain. A blanket 180 s bridge is a negative control.
#![allow(dead_code)]
mod blind;
mod fresh;
mod hindsight;
mod kairos;
mod sealed;
mod tandem;
mod world;
use std::{sync::atomic::Ordering, time::Instant};
use tandem_engine::{Policy, Span};
use world::{Truth, World};

fn measure(world: &World, score: impl FnOnce() -> Vec<(i64, i64, u8)>) -> [i64; 8] {
    let start = Instant::now();
    let spans = score();
    let micros = start.elapsed().as_micros() as i64;
    let mut stats = [0; 8];
    stats[7] = micros;
    let mut previous = i64::MIN;
    let mut sorted = spans;
    sorted.sort_unstable();
    for (mut at, end, project) in sorted {
        assert!(at >= previous && at <= end, "overlapping or invalid credit");
        previous = end;
        while at < end {
            let second = at.div_euclid(1000);
            let next = end.min((second + 1) * 1000);
            let category = match world.secs.get(second as usize) {
                None => 1,
                Some(s) => match s.truth {
                    Truth::Off => 1,
                    Truth::Watch => 4,
                    Truth::Work if project == 255 => 3,
                    Truth::Work if project != s.project => 2,
                    Truth::Work => 0,
                },
            };
            stats[category] += next - at;
            at = next;
        }
    }
    let work = world
        .secs
        .iter()
        .filter(|s| matches!(s.truth, Truth::Work))
        .count() as i64
        * 1000;
    stats[5] = work - stats[0] - stats[2] - stats[3];
    stats[6] = work;
    stats
}

fn main() {
    let base = Policy::from_toml(include_str!("../../../policies/strict-v5.toml")).unwrap();
    let mut wide = base.clone();
    wide.evidence.bridge_gap_ms = 180_000;
    tandem::WINDOWS.store(true, Ordering::Relaxed);
    tandem::BROWSER.store(true, Ordering::Relaxed);
    type Generate = fn(&str, u64, f64) -> World;
    let groups: [(&[&str], &[&str], Generate, Generate); 3] = [
        (
            &sealed::HONEST,
            &sealed::DISHONEST,
            sealed::honest,
            sealed::dishonest,
        ),
        (
            &fresh::HONEST,
            &fresh::DISHONEST,
            fresh::honest,
            fresh::dishonest,
        ),
        (
            &blind::HONEST,
            &blind::DISHONEST,
            blind::honest,
            blind::dishonest,
        ),
    ];
    println!(
        "offset,seed,family,tool,correct_ms,false_ms,wrong_project_ms,unassigned_ms,watch_ms,missed_ms,work_ms,score_us"
    );
    for offset in [0, 2_000_000_000u64] {
        for (group, (honest, away, gen_h, gen_a)) in groups.into_iter().enumerate() {
            for (mode, (families, generate)) in
                [(honest, gen_h), (away, gen_a)].into_iter().enumerate()
            {
                for (index, family) in families.iter().enumerate() {
                    for (i, salt) in [0x12f3_101du64, 0x2271_9413, 0x3741_412b, 0x4507_0345]
                        .into_iter()
                        .enumerate()
                    {
                        let seed =
                            salt + offset + (10000 * group + 1000 * mode + 10 * index + i) as u64;
                        let w = generate(family, seed, 4.0);
                        let secs = w.secs.len() as u32;
                        let events = tandem::observe(&w);
                        let ours = |policy| {
                            measure(&w, || {
                                let l = tandem::ledger(&events, secs, policy);
                                for s in &l.spans {
                                    assert_eq!(
                                        s.credit_ms(Span::new(i64::MIN / 2, i64::MAX / 2)),
                                        s.span.len()
                                    );
                                }
                                tandem::spans(&l)
                            })
                        };
                        let k = kairos::observe(&w);
                        let h = hindsight::observe(&w);
                        for (name, values) in [
                            ("v5", ours(&base)),
                            ("wide", ours(&wide)),
                            ("kairos", measure(&w, || kairos::score(&k))),
                            ("hindsight", measure(&w, || hindsight::score(&h, secs))),
                        ] {
                            print!("{offset},{seed},{family},{name}");
                            for v in values {
                                print!(",{v}");
                            }
                            println!();
                        }
                    }
                }
            }
        }
    }
}
