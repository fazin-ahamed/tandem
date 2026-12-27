// SPDX-License-Identifier: AGPL-3.0-only
//! The widget is a view over credited intervals, not a new time calculation.
//! Keep the previous implementation here as an executable parity oracle and benchmark baseline.
use super::*;
use std::collections::BTreeSet;
use std::hint::black_box;
use std::time::Instant;
use tandem_engine::{CreditSpan, Reason, Tier};

fn legacy_segments(ledger: &Ledger, window: Span) -> Vec<Segment> {
    let projects: BTreeSet<Uuid> = ledger
        .spans
        .iter()
        .map(|c| c.project)
        .chain(ledger.agent_wall.keys().copied())
        .collect();
    let mut out: Vec<Segment> = Vec::new();
    for project in projects {
        let human: Vec<Span> = ledger
            .spans
            .iter()
            .filter(|c| c.project == project)
            .filter_map(|c| c.span.clip(window))
            .collect();
        let agent: Vec<Span> = ledger
            .agent_wall
            .get(&project)
            .into_iter()
            .flatten()
            .filter_map(|s| s.clip(window))
            .collect();
        let mut cuts: Vec<i64> = human
            .iter()
            .chain(&agent)
            .flat_map(|s| [s.start, s.end])
            .collect();
        cuts.sort_unstable();
        cuts.dedup();
        let covers =
            |spans: &[Span], a: i64, b: i64| spans.iter().any(|s| s.start <= a && s.end >= b);
        let mut last: Option<Segment> = None;
        for pair in cuts.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let kind = match (covers(&human, a, b), covers(&agent, a, b)) {
                (true, true) => Kind::WithAgent,
                (true, false) => Kind::You,
                (false, true) => Kind::AgentAlone,
                (false, false) => {
                    out.extend(last.take());
                    continue;
                }
            };
            match &mut last {
                Some(seg) if seg.kind == kind && seg.span.end == a => seg.span.end = b,
                _ => {
                    out.extend(last.take());
                    last = Some(Segment {
                        span: Span::new(a, b),
                        project,
                        kind,
                    });
                }
            }
        }
        out.extend(last);
    }
    out.sort_by_key(|s| (s.span.start, s.span.end));
    out
}

fn project(v: u128) -> Uuid {
    Uuid::from_u128(v)
}

fn credit(project: Uuid, a: i64, b: i64) -> CreditSpan {
    CreditSpan {
        project,
        span: Span::new(a, b),
        kind: tandem_engine::Kind::Direct,
        reason: Reason::HumanEdit,
        tier: Some(Tier::Direct),
        task: None,
        weight_ppm: 1_000_000,
    }
}

fn empty() -> Ledger {
    compute(&[], &Policy::strict(), 0)
}

#[test]
fn clips_merges_and_keeps_project_tie_order() {
    let mut l = empty();
    let (x, y) = (project(9), project(10));
    // Deliberately unordered, including overlapping, touching, duplicated, invalid and clipped intervals.
    l.spans = vec![
        credit(y, 10, 20),
        credit(x, 12, 15),
        credit(x, 5, 13),
        credit(x, 5, 13),
        credit(x, 15, 20),
        credit(x, 30, 28),
        credit(x, 18, 18),
        credit(x, 40, 41),
    ];
    l.agent_wall.insert(
        x,
        vec![Span::new(16, 22), Span::new(12, 16), Span::new(12, 16)],
    );
    l.agent_wall
        .insert(y, vec![Span::new(28, 35), Span::new(12, 22)]);
    let entry = |project, a, b, kind| Segment {
        project,
        span: Span::new(a, b),
        kind,
    };
    let want = vec![
        entry(x, 10, 12, Kind::You),
        entry(y, 10, 12, Kind::You),
        entry(x, 12, 20, Kind::WithAgent),
        entry(y, 12, 20, Kind::WithAgent),
        entry(x, 20, 22, Kind::AgentAlone),
        entry(y, 20, 22, Kind::AgentAlone),
        entry(y, 28, 31, Kind::AgentAlone),
    ];
    for implementation in [legacy_segments, segments] {
        assert_eq!(implementation(&l, Span::new(10, 31)), want);
        assert!(implementation(&l, Span::new(15, 15)).is_empty());
        assert!(implementation(&l, Span::new(16, 15)).is_empty());
    }
}

#[test]
fn candidate_matches_previous_output_on_seeded_timelines() {
    let template = empty();
    for seed in 1..=512_u64 {
        let mut l = template.clone();
        let mut rng = seed;
        let mut next = || {
            rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
            rng >> 32
        };
        for _ in 0..(next() % 70) {
            let p = project((next() % 5) as u128);
            let at = (next() % 61) as i64 - 30;
            let end = at + (next() % 13) as i64 - 2;
            if next() % 2 == 0 {
                l.spans.push(credit(p, at, end));
            } else {
                l.agent_wall.entry(p).or_default().push(Span::new(at, end));
            }
        }
        let start = (next() % 41) as i64 - 20;
        let w = Span::new(start, start + (next() % 51) as i64 - 1);
        assert_eq!(
            segments(&l, w),
            legacy_segments(&l, w),
            "fixture seed {seed}"
        );
    }
}

fn fixture(count: usize, projects: usize) -> (Ledger, Span) {
    let mut l = empty();
    for i in 0..count {
        let a = i as i64 * 12_000;
        let p = project((i % projects) as u128);
        // Valid disjoint human spans. The agent starts halfway through each and runs past its end.
        l.spans.push(credit(p, a, a + 8_000));
        l.agent_wall
            .entry(p)
            .or_default()
            .push(Span::new(a + 4_000, a + 10_000));
    }
    (l, Span::new(0, count as i64 * 12_000))
}

#[test]
#[ignore = "opt-in wall-time microbenchmark; not a CI threshold"]
fn benchmark_same_segments() {
    // Each pair gets the exact same ledger and cutoff; construction is outside the timer.
    // Alternating old/new order, opt-in release build, warm calls, multiple sample pairs.
    let min_large: Option<f64> = std::env::var("TANDEM_WIDGET_MIN_SPEEDUP")
        .ok()
        .map(|s| s.parse().unwrap());
    for (count, projects, batch) in [
        (4, 1, 500),
        (32, 1, 100),
        (128, 1, 20),
        (512, 1, 3),
        (2048, 1, 1),
        (512, 16, 5),
    ] {
        let (l, w) = fixture(count, projects);
        let want = legacy_segments(&l, w);
        assert_eq!(segments(&l, w), want);
        assert_eq!(want.len(), 3 * count);
        type Split = fn(&Ledger, Span) -> Vec<Segment>;
        let sample = |f: Split| -> f64 {
            let t = Instant::now();
            for _ in 0..batch {
                black_box(f(black_box(&l), black_box(w)));
            }
            t.elapsed().as_secs_f64() * 1_000_000.0 / batch as f64
        };
        for _ in 0..3 {
            sample(segments);
            sample(legacy_segments);
        }
        let (mut old, mut new, mut ratios) = (vec![], vec![], vec![]);
        for i in 0..31 {
            let (o, n) = if i % 2 == 0 {
                let o = sample(legacy_segments);
                (o, sample(segments))
            } else {
                let n = sample(segments);
                (sample(legacy_segments), n)
            };
            old.push(o);
            new.push(n);
            ratios.push(o / n);
        }
        old.sort_by(f64::total_cmp);
        new.sort_by(f64::total_cmp);
        ratios.sort_by(f64::total_cmp);
        println!(
            "per_lane={count},projects={projects},old_median_us={:.3},new_median_us={:.3},paired_p10_x={:.2},paired_median_x={:.2},paired_p90_x={:.2}",
            old[15], new[15], ratios[3], ratios[15], ratios[27]
        );
        if count == 512
            && projects == 1
            && let Some(min) = min_large
        {
            assert!(
                ratios[15] >= min,
                "512+512 span median speedup {:.2}x, required {min}x",
                ratios[15]
            );
        }
    }
}

#[test]
fn device_clock_unions_other_projects_and_preserves_weight_across_cuts() {
    let mut l = empty();
    l.spans.push(credit(project(1), 1, 21));
    l.spans[0].weight_ppm = 500_000;
    for p in [project(2), project(3)] {
        l.agent_wall.insert(p, vec![Span::new(4, 31)]);
    }
    let clock = device_clock(&l, Span::new(2, 31));
    assert_eq!(clock.iter().map(Piece::counted).sum::<i64>(), 10);
    assert_eq!(
        clock
            .iter()
            .filter(|s| s.kind == Kind::AgentAlone)
            .map(|s| s.span.len())
            .sum::<i64>(),
        10
    );
    assert_eq!(clock.iter().map(|s| s.span.len()).sum::<i64>(), 29);
}
