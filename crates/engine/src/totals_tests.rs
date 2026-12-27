// SPDX-License-Identifier: AGPL-3.0-only
//! Exact old/new query parity, including public, externally constructed ledgers.
use super::*;
use std::hint::black_box;
use std::time::Instant;

fn reference_totals(ledger: &Ledger, project: Option<Uuid>, window: Span) -> Totals {
    let mut totals = Totals::default();
    let mine = |p: Uuid| project.is_none_or(|want| want == p);
    let mut human = Vec::new();
    for credit in ledger.spans.iter().filter(|c| mine(c.project)) {
        let Some(part) = credit.span.clip(window) else {
            continue;
        };
        let ms = credit.credit_ms(window);
        totals.credit_ms += ms;
        match credit.kind {
            Kind::Direct => totals.direct_ms += ms,
            Kind::Inferred => totals.inferred_ms += ms,
            Kind::WaitingAllowance | Kind::DelegationAllowance => totals.allowance_ms += ms,
        }
        if credit.kind.is_human() {
            human.push((credit, part));
        }
    }
    for (_, wall) in ledger.agent_wall.iter().filter(|(p, _)| mine(**p)) {
        totals.agent_wall_ms += wall
            .iter()
            .filter_map(|s| s.clip(window))
            .map(|s| s.len())
            .sum::<i64>();
    }
    for (credit, part) in human {
        if let Some(wall) = ledger.agent_wall.get(&credit.project) {
            let alongside = wall.iter().filter_map(|w| part.clip(*w));
            totals.agent_alongside_ms += alongside.map(|part| credit.credit_ms(part)).sum::<i64>();
        }
    }
    totals
}

fn credit(project: Uuid, span: Span, kind: Kind, weight_ppm: u32) -> CreditSpan {
    CreditSpan {
        project,
        span,
        kind,
        reason: Reason::HumanActivity,
        tier: None,
        task: None,
        weight_ppm,
    }
}

#[test]
fn window_totals_keep_weight_rounding_and_handle_any_wall_order() {
    let empty = compute(&[], &Policy::strict(), 0);
    let kinds = [
        Kind::Direct,
        Kind::Inferred,
        Kind::WaitingAllowance,
        Kind::DelegationAllowance,
    ];
    for seed in 1..=256_u64 {
        let mut l = empty.clone();
        let mut x = seed;
        let mut next = || {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            x >> 32
        };
        for _ in 0..100 {
            let p = Uuid::from_u128((next() % 3) as u128);
            let at = (next() % 101) as i64 - 50;
            let span = Span::new(at, at + (next() % 31) as i64 - 3);
            let weight = [0, 1, 333_333, 500_000, 890_123, 1_000_000][(next() % 6) as usize];
            if next() % 2 == 0 {
                l.spans
                    .push(credit(p, span, kinds[(next() % 4) as usize], weight));
            } else {
                l.agent_wall.entry(p).or_default().push(span);
            }
        }
        // Normal canonical unions, nested intervals sorted only by start, reverse time and shuffled.
        for wall in l.agent_wall.values_mut() {
            match seed % 4 {
                0 => *wall = union(wall.iter().copied()),
                1 => wall.sort_by_key(|s| s.start),
                2 => wall.sort_by_key(|s| std::cmp::Reverse(s.end)),
                _ => (),
            }
        }
        for _ in 0..6 {
            let at = (next() % 151) as i64 - 75;
            let w = Span::new(at, at + (next() % 81) as i64 - 2);
            for p in [
                None,
                Some(Uuid::from_u128(0)),
                Some(Uuid::from_u128(1)),
                Some(Uuid::from_u128(5)),
            ] {
                assert_eq!(
                    l.totals(p, w),
                    reference_totals(&l, p, w),
                    "fixture {seed}, window {w:?}, project {p:?}"
                );
            }
        }
    }
}

#[test]
fn canonical_large_wall_keeps_fractional_intersections_and_half_open_boundaries() {
    let project = Uuid::from_u128(2);
    let mut ledger = compute(&[], &Policy::strict(), 0);
    for i in -15..20 {
        let at = i * 11;
        ledger
            .agent_wall
            .entry(project)
            .or_default()
            .push(Span::new(at, at + 5));
    }
    for (a, b, kind, weight) in [
        (-167, 180, Kind::Direct, 333_333),
        (-66, -55, Kind::Inferred, 499_999),
        (11, 28, Kind::Direct, 1_000_000),
        (111, 211, Kind::WaitingAllowance, 700_001),
    ] {
        ledger
            .spans
            .push(credit(project, Span::new(a, b), kind, weight));
    }
    for start in -170..220 {
        for width in [0, 1, 5, 11, 80, 250] {
            let w = Span::new(start, start + width);
            assert_eq!(
                ledger.totals(Some(project), w),
                reference_totals(&ledger, Some(project), w)
            );
        }
    }
}

fn benchmark_ledger(count: usize, projects: usize) -> (Ledger, Span) {
    let mut l = compute(&[], &Policy::strict(), 0);
    for i in 0..count {
        let p = Uuid::from_u128((i % projects) as u128);
        let at = i as i64 * 16_000;
        let kind = if i % 4 == 0 {
            Kind::Inferred
        } else {
            Kind::Direct
        };
        let weight = if i % 7 == 0 { 333_333 } else { 1_000_000 };
        l.spans
            .push(credit(p, Span::new(at, at + 8_000), kind, weight));
        if i % 5 != 0 {
            let delay = if i % 3 == 0 { 9_000 } else { 2_000 };
            let s = Span::new(at + delay, at + 13_000);
            l.agent_wall.entry(p).or_default().push(s);
        }
    }
    (l, Span::new(0, count as i64 * 16_000))
}

#[test]
#[ignore = "opt-in timing check, not a CI threshold"]
fn benchmark_window_totals() {
    type Query = fn(&Ledger, Option<Uuid>, Span) -> Totals;
    let min = std::env::var("TANDEM_TOTALS_MIN_SPEEDUP")
        .ok()
        .map(|s| s.parse::<f64>().unwrap());
    for (n, p, batch) in [
        (4, 1, 1000),
        (32, 1, 128),
        (128, 1, 16),
        (512, 1, 4),
        (512, 16, 16),
        (2048, 1, 1),
    ] {
        let (l, w) = benchmark_ledger(n, p);
        assert_eq!(reference_totals(&l, None, w), l.totals(None, w));
        let sample = |f: Query| {
            let t = Instant::now();
            for _ in 0..batch {
                black_box(f(black_box(&l), None, black_box(w)));
            }
            t.elapsed().as_secs_f64() * 1e6 / batch as f64
        };
        let (mut old, mut new, mut ratio) = (vec![], vec![], vec![]);
        for _ in 0..3 {
            sample(reference_totals);
            sample(Ledger::totals);
        }
        for i in 0..31 {
            let (a, b) = if i % 2 == 0 {
                let o = sample(reference_totals);
                (o, sample(Ledger::totals))
            } else {
                let n = sample(Ledger::totals);
                (sample(reference_totals), n)
            };
            old.push(a);
            new.push(b);
            ratio.push(a / b);
        }
        old.sort_by(f64::total_cmp);
        new.sort_by(f64::total_cmp);
        ratio.sort_by(f64::total_cmp);
        println!(
            "human={n},projects={p},old_median_us={:.3},new_median_us={:.3},paired_p10_x={:.2},paired_median_x={:.2},paired_p90_x={:.2}",
            old[15], new[15], ratio[3], ratio[15], ratio[27]
        );
        if n == 512
            && p == 1
            && let Some(min) = min
        {
            assert!(
                ratio[15] >= min,
                "median {:.2}x, expected {min}x",
                ratio[15]
            );
        }
    }
}

#[test]
fn nested_parallel_work_has_one_elapsed_clock_and_two_allocations() {
    let mut ledger = compute(&[], &Policy::strict(), 3_600_000);
    ledger
        .agent_wall
        .insert(Uuid::from_u128(1), vec![Span::new(180_000, 2_460_000)]);
    ledger
        .agent_wall
        .insert(Uuid::from_u128(2), vec![Span::new(280_000, 2_360_000)]);
    let hour = Span::new(0, 3_600_000);
    assert_eq!(ledger.totals(None, hour).agent_wall_ms, 4_360_000);
    assert_eq!(span::measure(&ledger.agent_union(hour)), 2_280_000);
    assert_eq!(
        ledger.agent_union(Span::new(200_000, 300_000)),
        vec![Span::new(200_000, 300_000)]
    );
    assert_eq!(ledger.totals(None, hour).credit_ms, 0);
}
