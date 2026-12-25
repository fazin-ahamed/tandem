// SPDX-License-Identifier: AGPL-3.0-only
//! Owner-only estimate. Never used to publish, rank or pin human time.
use crate::{
    AppState,
    error::Result,
    time::{Current, Proposal, credit},
};
use std::collections::{BTreeMap, BTreeSet};
use tandem_engine::{Conflict, Reason, Run, Span, Status, span::subtract, union};
use uuid::Uuid;

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;

#[derive(sqlx::FromRow)]
struct Prompt {
    device: Uuid,
    project: Uuid,
    task: String,
    at: i64,
    typed: i64,
}

pub(super) async fn proposal(
    state: &AppState,
    user: Uuid,
    ledger: &Current,
    runs: &[Run],
    project: Uuid,
    window: Span,
) -> Result<Proposal> {
    let human: i64 = credit(state, user, ledger, Some(&[project]), window)
        .await?
        .values()
        .sum();
    let (extra, pending_runs) = if runs.iter().any(|r| {
        r.project == project
            && r.ended
            && r.progress
            && r.active.iter().any(|a| a.clip(window).is_some())
    }) {
        allowance(state, user, ledger, runs, project, window).await?
    } else {
        (0, 0)
    };
    Ok(Proposal {
        policy_id: "delegated-v3".into(),
        approval: "shadow".into(),
        total_seconds: (human + extra) / 1000,
        delegated_seconds: extra / 1000,
        pending_runs,
    })
}

async fn allowance(
    state: &AppState,
    user: Uuid,
    ledger: &Current,
    runs: &[Run],
    project: Uuid,
    window: Span,
) -> Result<(i64, usize)> {
    let mut prompts: Vec<Prompt> = sqlx::query_as(
        "SELECT device_id AS device, project_id AS project, envelope->>'root_task_id' AS task,
                occurred_at_ms AS at, coalesce((envelope #>> '{payload,typed_ms}')::bigint,
                (envelope #>> '{payload,composition_ms}')::bigint,0) AS typed
         FROM events WHERE user_id=$1 AND event_type='human.prompt.submit'
           AND project_id IS NOT NULL AND envelope->>'root_task_id' IS NOT NULL
           AND envelope->>'actor'='human' AND received_at <= $2 AND occurred_at_ms <= $3
         ORDER BY occurred_at_ms",
    )
    .bind(user)
    .bind(ledger.as_of)
    .bind(ledger.input_cutoff_ms)
    .fetch_all(&state.db)
    .await?;
    let mut consistent = BTreeMap::new();
    prompts.retain(|p| {
        *consistent
            .entry(p.project)
            .or_insert_with(|| ledger.evidence(p.project).0 != Status::Inconsistent)
    });
    let Some(first) = prompts.iter().find(|p| p.typed >= 5000) else {
        return Ok((0, 0));
    };
    // All projects, including carried-forward human time. A narrower view must never free up time.
    let rows: Vec<(Uuid, i64, i64, String)> = sqlx::query_as(
        "SELECT project_id, lower(span), upper(span), reason FROM credit_spans
             WHERE user_id=$1 AND policy_id=$2 AND revision=$3 AND upper(span) >= $4
             ORDER BY lower(span)",
    )
    .bind(user)
    .bind(&ledger.policy_id)
    .bind(ledger.revision)
    .bind(first.at - 600_000)
    .fetch_all(&state.db)
    .await?;
    let conflicts: Vec<Conflict> =
        serde::Deserialize::deserialize(&ledger.detail["conflicts"]).unwrap_or_default();
    Ok(estimate(&prompts, &rows, &conflicts, runs, project, window))
}

struct Budget {
    remaining: i64,
    rate: i64,
    pending: bool,
    project: Uuid,
}

// Integral of rate / (1 + elapsed / hour)^2. Difference of endpoints keeps split
// windows additive down to a millisecond, even at a direction's cap.
fn accrued(elapsed: i64, rate: i64) -> i64 {
    (i128::from(rate) * i128::from(HOUR) * i128::from(elapsed)
        / (100 * (i128::from(HOUR) + i128::from(elapsed)))) as i64
}

fn estimate(
    prompts: &[Prompt],
    rows: &[(Uuid, i64, i64, String)],
    conflicts: &[Conflict],
    runs: &[Run],
    project: Uuid,
    window: Span,
) -> (i64, usize) {
    let mut composed = BTreeMap::new();
    let mut reads = BTreeMap::new();
    for (id, a, b, reason) in rows {
        match reason.as_str() {
            r if r == Reason::HumanPromptCompose.code() => {
                composed.insert((*id, *b), *a);
            }
            r if r == Reason::BoundedRead.code() && b - a >= 5000 => {
                reads.insert((*id, *b), *a);
            }
            _ => {}
        }
    }
    // Multiple claims on the same credited submission are ambiguous. Drop all of them.
    let mut seen = BTreeSet::new();
    for p in prompts {
        if !seen.insert((p.project, p.at)) {
            composed.remove(&(p.project, p.at));
        }
    }
    let mut directions = BTreeMap::new();
    for p in prompts {
        let Some(&start) = composed.get(&(p.project, p.at)) else {
            continue;
        };
        let duration = (p.at - start).min(p.typed).min(MINUTE);
        if duration >= 5000 {
            directions
                .entry((p.device, p.project, p.task.as_str()))
                .or_insert_with(BTreeMap::new)
                .insert(p.at, (duration, reads.get(&(p.project, start)).copied()));
        }
    }
    let occupied = union(
        rows.iter()
            .map(|(_, a, b, _)| Span::new(*a, *b))
            .chain(conflicts.iter().map(|c| c.span)),
    );
    let mut pieces = Vec::new();
    let mut budgets = Vec::new();
    let mut eligible: Vec<_> = runs
        .iter()
        .filter(|r| {
            r.ended
                && r.progress
                && !r.uncertain_tail
                && !r.active.is_empty()
                && !r.activity.is_empty()
        })
        .collect();
    eligible.sort_unstable_by_key(|r| (r.activity[0].start, r.device, r.project, &r.task, &r.run));
    for run in eligible {
        let Some(task) = directions.get_mut(&(run.device, run.project, run.task.as_str())) else {
            continue;
        };
        let start = run.activity[0].start;
        let end = run.active.last().unwrap().end;
        let Some((&at, &(duration, _))) = task.range(..=start).next_back() else {
            continue;
        };
        if at < start - 30_000 {
            continue;
        }
        // Never fall back to a second, older direction for another copy of this run.
        while task.first_key_value().is_some_and(|(&t, _)| t <= start) {
            task.pop_first();
        }
        let reviewed = task.first_key_value().is_some_and(|(&t, (_, read))| {
            t <= end + 90 * MINUTE && read.is_some_and(|from| from >= end)
        });
        let i = budgets.len();
        budgets.push(Budget {
            project: run.project,
            remaining: duration * if reviewed { 5 } else { 2 },
            rate: if reviewed { 30 } else { 10 },
            pending: !reviewed,
        });
        // Skip the synthetic start marker. A long or unclosed tool gets at most
        // a minute from its start, even when it later reports a completion.
        let moving = union(
            run.activity
                .iter()
                .skip(1)
                .map(|op| Span::new(op.start, op.start + MINUTE)),
        );
        for m in moving {
            let first = run.active.partition_point(|a| a.end <= m.start);
            for active in run.active[first..].iter().take_while(|a| a.start < m.end) {
                for part in subtract(active.clip(m).unwrap(), &run.repeated) {
                    pieces.push((part.start, i, part.end));
                }
            }
        }
    }
    // Earliest piece owns the overlap, with the stable run order breaking ties.
    // Even a capped piece advances the shared clock, so spawning another agent
    // cannot evade the decay. Clip the requested view only after allocation.
    pieces.sort_unstable();
    let (mut cursor, mut elapsed, mut total) = (i64::MIN, 0, 0);
    let mut last_work = i64::MIN;
    let mut pending = BTreeSet::new();
    for (start, i, end) in pieces {
        let span = Span::new(start.max(cursor), end);
        if span.is_empty() {
            continue;
        }
        cursor = end;
        let budget = &mut budgets[i];
        for part in subtract(span, &occupied) {
            if part.start.saturating_sub(last_work) >= 6 * HOUR {
                elapsed = 0;
            }
            last_work = part.end;
            let amount = |d| {
                (accrued(elapsed + d, budget.rate) - accrued(elapsed, budget.rate))
                    .min(budget.remaining)
            };
            if budget.project == project
                && let Some(hit) = part.clip(window)
            {
                let ms = amount(hit.end - part.start) - amount(hit.start - part.start);
                total += ms;
                if ms > 0 && budget.pending {
                    pending.insert(i);
                }
            }
            budget.remaining -= amount(part.len());
            elapsed += part.len();
        }
    }
    (total, pending.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Uuid = Uuid::from_u128(1);
    const B: Uuid = Uuid::from_u128(2);
    const ALL: Span = Span {
        start: 0,
        end: 24 * HOUR,
    };

    fn prompt(at: i64) -> Prompt {
        Prompt {
            device: A,
            project: A,
            task: "task".into(),
            at,
            typed: MINUTE,
        }
    }

    fn direction(at: i64) -> (Uuid, i64, i64, String) {
        (A, at - MINUTE, at, Reason::HumanPromptCompose.code().into())
    }

    fn run() -> Run {
        Run {
            project: A,
            device: A,
            run: "r".into(),
            task: "task".into(),
            harness: "test".into(),
            model: None,
            active: vec![Span::new(MINUTE, 4 * MINUTE)],
            activity: vec![
                Span::new(MINUTE, MINUTE),
                Span::new(2 * MINUTE, 2 * MINUTE),
                Span::new(3 * MINUTE, 3 * MINUTE),
            ],
            ended: true,
            uncertain_tail: false,
            progress: true,
            repeated: vec![],
        }
    }

    #[test]
    fn directed_unattended_earns_less_and_only_matching_review_raises_it() {
        let rows = [
            direction(MINUTE),
            (A, 4 * MINUTE, 5 * MINUTE, "BOUNDED_READ".into()),
            direction(6 * MINUTE),
        ];
        let score = |p| estimate(&[prompt(MINUTE), p], &rows, &[], &[run()], A, ALL);
        assert_eq!(score(prompt(6 * MINUTE)), (accrued(2 * MINUTE, 30), 0));
        let base = (accrued(2 * MINUTE, 10), 1);
        assert_eq!(
            score(Prompt {
                task: "other".into(),
                ..prompt(6 * MINUTE)
            }),
            base
        );
        assert_eq!(
            score(Prompt {
                device: B,
                ..prompt(6 * MINUTE)
            }),
            base
        );
        assert_eq!(
            estimate(&[prompt(MINUTE)], &rows, &[], &[run()], A, ALL),
            base
        );
        assert_eq!(
            estimate(
                &[prompt(MINUTE), prompt(6 * MINUTE)],
                &[direction(MINUTE), direction(6 * MINUTE)],
                &[],
                &[run()],
                A,
                ALL
            ),
            base
        );
    }

    #[test]
    fn rejects_unsubstantiated_duplicate_and_mismatched_evidence() {
        let score = |p: &[Prompt], r: Run| estimate(p, &[direction(MINUTE)], &[], &[r], A, ALL).0;
        assert_eq!(score(&[], run()), 0);
        assert_eq!(score(&[prompt(MINUTE), prompt(MINUTE)], run()), 0);
        for p in [
            Prompt {
                typed: 4999,
                ..prompt(MINUTE)
            },
            Prompt {
                device: B,
                ..prompt(MINUTE)
            },
            Prompt {
                project: B,
                ..prompt(MINUTE)
            },
            Prompt {
                task: "other".into(),
                ..prompt(MINUTE)
            },
        ] {
            assert_eq!(score(&[p], run()), 0);
        }
        for r in [
            Run {
                ended: false,
                ..run()
            },
            Run {
                uncertain_tail: true,
                ..run()
            },
            Run {
                progress: false,
                ..run()
            },
            Run {
                repeated: vec![ALL],
                ..run()
            },
            Run {
                active: vec![Span::new(MINUTE, 2 * MINUTE)],
                ..run()
            },
        ] {
            assert_eq!(score(&[prompt(MINUTE)], r), 0);
        }
    }

    #[test]
    fn a_single_long_operation_stops_and_no_time_is_sold_twice() {
        let mut r = run();
        r.activity.truncate(1);
        r.activity.push(Span::new(2 * MINUTE, HOUR));
        r.active = vec![Span::new(MINUTE, HOUR)];
        let prompts = [prompt(MINUTE)];
        let rows = [
            direction(MINUTE),
            (B, 2 * MINUTE, 2 * MINUTE + 10_000, "HUMAN_EDIT".into()),
        ];
        let conflicts = [Conflict {
            span: Span::new(2 * MINUTE + 10_000, 2 * MINUTE + 20_000),
            projects: vec![A, B],
        }];
        assert_eq!(
            estimate(&prompts, &rows, &conflicts, &[r.clone(), r], A, ALL).0,
            accrued(40_000, 10)
        );
    }

    #[test]
    fn parallel_projects_share_one_curve_and_windows_cannot_restart_it() {
        let prompts = [
            prompt(MINUTE),
            Prompt {
                project: B,
                ..prompt(2 * MINUTE)
            },
        ];
        let rows = [
            direction(MINUTE),
            (B, MINUTE, 2 * MINUTE, "HUMAN_PROMPT_COMPOSE".into()),
        ];
        let mut other = run();
        other.project = B;
        other.activity = vec![
            Span::new(2 * MINUTE, 2 * MINUTE),
            Span::new(3 * MINUTE, 3 * MINUTE),
            Span::new(4 * MINUTE, 4 * MINUTE),
        ];
        other.active = vec![Span::new(2 * MINUTE, 5 * MINUTE)];
        let mut runs = [other, run()];
        for _ in 0..2 {
            let score = |project, w| estimate(&prompts, &rows, &[], &runs, project, w).0;
            let a = score(A, ALL);
            let b = score(B, ALL);
            assert_eq!(a, accrued(2 * MINUTE, 10));
            assert_eq!(a + b, accrued(3 * MINUTE, 10));
            assert!(b < accrued(MINUTE, 10));
            assert_eq!(
                b,
                score(B, Span::new(0, 255555)) + score(B, Span::new(255555, ALL.end))
            );
            runs.reverse();
        }
    }

    #[test]
    fn rate_recovers_only_after_six_hours_without_eligible_work() {
        let first = run();
        for gap in [6 * HOUR - 1, 6 * HOUR] {
            let at = 4 * MINUTE + gap;
            let later = Run {
                run: "later".into(),
                active: vec![Span::new(at, at + MINUTE)],
                activity: vec![Span::new(at, at), Span::new(at, at + MINUTE)],
                ..run()
            };
            let (n, _) = estimate(
                &[prompt(MINUTE), prompt(at)],
                &[direction(MINUTE), direction(at)],
                &[],
                &[first.clone(), later],
                A,
                Span::new(at, at + MINUTE),
            );
            let expected = if gap == 6 * HOUR {
                accrued(MINUTE, 10)
            } else {
                accrued(3 * MINUTE, 10) - accrued(2 * MINUTE, 10)
            };
            assert_eq!(n, expected);
        }
    }

    #[test]
    fn short_direction_caps_long_streams_even_when_split() {
        let score = |w| {
            estimate(
                &[Prompt {
                    typed: 5000,
                    ..prompt(MINUTE)
                }],
                &[direction(MINUTE)],
                &[],
                &[run()],
                A,
                w,
            )
            .0
        };
        assert_eq!(score(ALL), 10000);
        assert_eq!(
            score(Span::new(0, 199999)) + score(Span::new(199999, ALL.end)),
            10000
        );
        assert_eq!(accrued(HOUR, 10), 180000);
        assert_eq!(accrued(2 * HOUR, 10) - accrued(HOUR, 10), 60000);
    }
}
