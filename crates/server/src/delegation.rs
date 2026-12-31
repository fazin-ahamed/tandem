// SPDX-License-Identifier: AGPL-3.0-only
//! Owner-only estimate. Never used to publish, rank or pin human time.
use crate::{
    error::Result,
    time::{Current, Proposal, credit},
};
use std::collections::{BTreeMap, BTreeSet};
use tandem_engine::{Conflict, Reason, Run, Span, Status, span::subtract, union};
use uuid::Uuid;

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;

#[derive(sqlx::FromRow, Clone)]
struct Prompt {
    device: Uuid,
    project: Uuid,
    task: String,
    at: i64,
    typed: Option<i64>,
    next_run: Option<String>,
    source_id: String,
}

pub(super) async fn proposal(
    mut tx: sqlx::Transaction<'_, sqlx::Postgres>,
    user: Uuid,
    ledger: &Current,
    runs: &[Run],
    project: Uuid,
    window: Span,
) -> Result<Proposal> {
    let human: i64 = credit(&mut tx, user, ledger, Some(&[project]), window)
        .await?
        .values()
        .sum();
    let inputs = load(&mut tx, user, ledger).await?;
    tx.commit().await?;
    let amounts = inputs.amounts(ledger, runs, &[window]);
    let extra = amounts.get(&(0, project)).copied().unwrap_or_default();
    Ok(Proposal {
        policy_id: "delegated-v5".into(),
        approval: "shadow".into(),
        total_seconds: (human + extra) / 1000,
        delegated_seconds: extra / 1000,
        pending_runs: 0,
    })
}

type Amounts = BTreeMap<(usize, Uuid), i64>;

/// No project- or time-only return. Require an observed action explicitly
/// naming its native run, with matching credited extent and source lineage.
#[derive(sqlx::FromRow)]
struct Return {
    project: Uuid,
    device: Uuid,
    source: String,
    task: String,
    run: String,
    at: i64,
    duration: i64,
    activity: String,
}

#[derive(Default)]
pub(super) struct Inputs {
    prompts: Vec<Prompt>,
    rows: Vec<(Uuid, i64, i64, String)>,
    returns: Vec<Return>,
}

impl Inputs {
    pub(super) fn amounts(&self, ledger: &Current, runs: &[Run], windows: &[Span]) -> Amounts {
        let window = Span::new(windows[0].start, windows.last().unwrap().end);
        if self.prompts.is_empty()
            || !runs
                .iter()
                .any(|r| r.ended && r.progress && r.active.iter().any(|a| a.clip(window).is_some()))
        {
            return Amounts::new();
        }
        let conflicts: Vec<Conflict> =
            serde::Deserialize::deserialize(&ledger.detail["conflicts"]).unwrap_or_default();
        allocate(
            &self.prompts,
            &self.rows,
            &conflicts,
            runs,
            windows,
            ledger.policy_id == "strict-v5",
            &self.returns,
        )
    }
}

pub(super) async fn load(
    db: &mut sqlx::PgConnection,
    user: Uuid,
    ledger: &Current,
) -> Result<Inputs> {
    let mut prompts: Vec<Prompt> = sqlx::query_as(
        "WITH turns AS (
             SELECT device_id AS device, project_id AS project, source_id, envelope->>'root_task_id' AS task,
                    occurred_at_ms AS at, event_type, envelope, disputed,
                    lead(coalesce(envelope->>'run_id',envelope->>'session_id')) OVER w AS next_id,
                    lead(CASE WHEN NOT disputed THEN event_type END) OVER w AS next_type
             FROM tandem_event_status WHERE user_id=$1 AND event_type IN ('human.prompt.submit','agent.run.start')
               AND project_id IS NOT NULL AND envelope->>'root_task_id' IS NOT NULL
               AND envelope->>'parent_run_id' IS NULL AND received_at <= $2 AND occurred_at_ms <= $3
             WINDOW w AS (PARTITION BY device_id,project_id,source_id,envelope->>'root_task_id'
                          ORDER BY occurred_at_ms,(envelope->>'sequence')::numeric,event_id)
         )
         SELECT device,project,source_id,task,at,
                CASE WHEN NOT disputed AND envelope->>'actor'='human' THEN coalesce((envelope #>> '{payload,typed_ms}')::bigint,
                (envelope #>> '{payload,composition_ms}')::bigint) END AS typed,
                CASE WHEN next_type='agent.run.start' THEN next_id END AS next_run
         FROM turns WHERE event_type='human.prompt.submit'
         ORDER BY at",
    )
    .bind(user)
    .bind(ledger.as_of)
    .bind(ledger.input_cutoff_ms)
    .fetch_all(&mut *db)
    .await?;
    let mut consistent = BTreeMap::new();
    prompts.retain(|p| {
        *consistent
            .entry(p.project)
            .or_insert_with(|| ledger.evidence(p.project).0 != Status::Inconsistent)
    });
    let Some(first) = prompts.first() else {
        return Ok(Inputs::default());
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
    .fetch_all(&mut *db)
    .await?;
    let returns = if rows.iter().any(|(_, a, b, r)| {
        b - a >= 5000 && (r == Reason::HumanEdit.code() || r == Reason::HumanTest.code())
    }) {
        sqlx::query_as(
            "SELECT project_id AS project,device_id AS device,source_id AS source,
                 envelope->>'root_task_id' AS task,envelope->>'run_id' AS run,
                 occurred_at_ms AS at,(envelope->>'duration_ms')::bigint AS duration,
                 envelope #>> '{payload,activity}' AS activity
             FROM tandem_uncontested_events WHERE user_id=$1 AND received_at <= $2 AND occurred_at_ms <= $3
               AND event_type='human.activity.span' AND project_id IS NOT NULL
               AND envelope->>'actor'='human' AND envelope->>'actor_basis'='observed_interaction'
               AND envelope->>'root_task_id' IS NOT NULL AND envelope->>'run_id' IS NOT NULL
               AND envelope #>> '{payload,activity}' IN ('edit','test')",
        )
        .bind(user)
        .bind(ledger.as_of)
        .bind(ledger.input_cutoff_ms)
        .fetch_all(&mut *db)
        .await?
    } else {
        vec![]
    };
    Ok(Inputs {
        prompts,
        rows,
        returns,
    })
}

struct Budget {
    directed: i64,
    support: i64,
    used: i64,
    project: Uuid,
}

// A second on a shared clock grows less valuable as the session gets longer.
// This is the integral of 1/(1 + elapsed/hour)^2, in milliseconds.
fn exposure(elapsed: i64) -> i64 {
    (i128::from(HOUR) * i128::from(elapsed) / i128::from(HOUR + elapsed)) as i64
}

// Saturate smoothly below the evidence budget. Splitting a span cannot earn
// extra rounding because the allocator always differences cumulative values.
fn value(support: i64, used: i64) -> i64 {
    support * used / (2 * support + 2 * MINUTE + used)
}

#[derive(Clone, Copy)]
struct Direction<'a> {
    next_run: Option<&'a str>,
    start: i64,
    effort: i64,
    read_from: Option<i64>,
}

fn allocate(
    prompts: &[Prompt],
    rows: &[(Uuid, i64, i64, String)],
    conflicts: &[Conflict],
    runs: &[Run],
    windows: &[Span],
    adaptive: bool,
    returns: &[Return],
) -> Amounts {
    let mut composed = BTreeMap::new();
    let mut reads = BTreeMap::new();
    let mut reflection = BTreeMap::new();

    let mut credited = BTreeSet::new();
    for (id, a, b, reason) in rows {
        let key = (*id, *b);
        if reason == Reason::HumanPromptCompose.code() {
            composed.insert(key, *a);
        } else if reason == Reason::TaskReflection.code() || reason == Reason::CheckIteration.code()
        {
            reflection.insert(key, *a);
            reads.insert(key, *a);
        } else if reason == Reason::BoundedRead.code() {
            // A V5 review may lead directly into reading. Join only a
            // contiguous pair and retain the same cap per direction.
            reads.insert(key, reflection.get(&(*id, *a)).copied().unwrap_or(*a));
        } else if (reason == Reason::HumanTest.code() || reason == Reason::HumanEdit.code())
            && b - a >= 5000
        {
            credited.insert((*id, *a, b - a, reason == Reason::HumanTest.code()));
        }
    }
    let mut actions = BTreeMap::new();
    let mut unique = BTreeMap::new();
    for r in returns {
        let extent = (r.project, r.at, r.duration);
        if credited.contains(&(r.project, r.at, r.duration, r.activity == "test")) {
            let key = (
                r.project,
                r.device,
                r.source.as_str(),
                r.task.as_str(),
                r.run.as_str(),
            );
            let claim = unique.entry(extent).or_insert(Some(key));
            if *claim != Some(key) {
                *claim = None;
            }
        }
    }
    for ((_, at, ms), claim) in unique {
        if let Some(key) = claim {
            actions
                .entry(key)
                .or_insert_with(BTreeMap::new)
                .insert(at, ms);
        }
    }
    // Ambiguous submissions cannot support a run on any device.
    let mut seen = BTreeSet::new();
    for p in prompts {
        if !seen.insert((p.project, p.at)) {
            composed.remove(&(p.project, p.at));
        }
    }
    // Keep even unsupported submissions in sequence. A later good prompt
    // must never jump over another turn to corroborate an older result.
    let mut directions = BTreeMap::new();
    for p in prompts {
        let start = composed.get(&(p.project, p.at)).copied().unwrap_or(p.at);
        let effort = p.typed.unwrap_or(0).min(p.at - start).min(MINUTE);
        directions
            .entry((p.device, p.project, p.source_id.as_str(), p.task.as_str()))
            .or_insert_with(BTreeMap::new)
            .insert(
                p.at,
                Direction {
                    next_run: p.next_run.as_deref(),
                    start,
                    effort,
                    read_from: reads.get(&(p.project, start)).copied(),
                },
            );
    }
    // A project-level read has no run id. It can only support the most
    // recent, unambiguous reply, never a neighbouring agent's result.
    let mut replies = BTreeMap::new();
    for run in runs.iter().filter(|r| r.ended) {
        if let Some(last) = run.active.last() {
            *replies.entry((run.project, last.end)).or_insert(0) += 1;
        }
    }
    let occupied = union(
        rows.iter()
            .map(|(_, a, b, _)| Span::new(*a, *b))
            .chain(conflicts.iter().map(|c| c.span)),
    );
    let mut pieces = Vec::new();
    let mut budgets = Vec::new();
    let mut directions_used = Vec::new();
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
        let Some(task) = directions.get_mut(&(
            run.device,
            run.project,
            run.source.as_str(),
            run.task.as_str(),
        )) else {
            continue;
        };
        let start = run.activity[0].start;
        let end = run.active.last().unwrap().end;
        let Some((&at, &direction)) = task.range(..=start).next_back() else {
            continue;
        };
        if direction.effort < 5000
            || at < start - 30_000
            || direction.next_run != Some(run.run.as_str())
        {
            continue;
        }
        // Never fall back to a second, older direction for another copy of this run.
        while task.first_key_value().is_some_and(|(&t, _)| t <= start) {
            task.pop_first();
        }
        // A prompt alone earns nothing. Require a measured follow-up
        // immediately after reading this reply, or an explicit run-linked
        // edit/test. Bound support by the shorter side of the exchange.
        let d = direction.effort;
        let mut support = task
            .first_key_value()
            .and_then(|(_, next)| {
                let from = next.read_from?;
                if from < end
                    || next.start > end + 5 * MINUTE
                    || replies
                        .range((run.project, end)..=(run.project, next.start))
                        .next_back()
                        != Some((&(run.project, end), &1))
                {
                    return None;
                }
                Some(d.min(next.effort).min(next.start - from))
            })
            .unwrap_or(0);
        let key = (
            run.project,
            run.device,
            run.source.as_str(),
            run.task.as_str(),
            run.run.as_str(),
        );
        if let Some(actions) = actions.get_mut(&key)
            && let Some((&t, &ms)) = actions.range(end..=end + 90_000).next()
        {
            support = support.max(d.min(ms));
            actions.remove(&t);
        }
        if support < 5000 {
            continue;
        }
        let i = budgets.len();
        let before = pieces.len();
        budgets.push(Budget {
            directed: at,
            project: run.project,
            support,
            used: 0,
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
        // A newly directed run can restore at most one second of the
        // shared clock for each second actually spent directing it.
        if adaptive && pieces.len() > before {
            directions_used.push((at, support));
        }
    }
    directions_used.sort_unstable();
    let mut recovery = directions_used.into_iter().peekable();
    // Earlier work owns overlap. For simultaneous work prefer an earlier
    // direction, then stronger support and longer coverage. If no observable
    // fact distinguishes two claims, leave the shared portion unallocated.
    // Even a capped piece advances the shared clock, so spawning another agent
    // cannot evade the decay. Clip the requested view only after allocation.
    pieces.sort_unstable_by_key(|&(start, i, end)| {
        (
            start,
            budgets[i].directed,
            std::cmp::Reverse(budgets[i].support),
            std::cmp::Reverse(end),
        )
    });
    let (mut cursor, mut elapsed) = (i64::MIN, 0);
    let mut last_work = i64::MIN;
    let mut totals = Amounts::new();
    for (idx, &(start, i, end)) in pieces.iter().enumerate() {
        let ambiguous = pieces.get(idx + 1).is_some_and(|&(s, j, e)| {
            (start, end, budgets[i].directed, budgets[i].support)
                == (s, e, budgets[j].directed, budgets[j].support)
        });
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
            // Composition is occupied, so it cannot end inside this part.
            // Consume even when already fresh. There is no banked recovery.
            while let Some((_, ms)) = recovery.next_if(|(at, _)| *at <= part.start) {
                elapsed = (elapsed - ms).max(0);
            }
            last_work = part.end;
            if ambiguous {
                elapsed += part.len();
                continue;
            }
            let offset = |d| exposure(elapsed + d) - exposure(elapsed);
            let amount = |at| value(budget.support, budget.used + offset(at - part.start));
            let first = windows.partition_point(|w| w.end <= part.start);
            for (j, w) in windows
                .iter()
                .enumerate()
                .skip(first)
                .take_while(|(_, w)| w.start < part.end)
            {
                if let Some(hit) = part.clip(*w) {
                    *totals.entry((j, budget.project)).or_default() +=
                        amount(hit.end) - amount(hit.start);
                }
            }
            budget.used += offset(part.len());
            elapsed += part.len();
        }
    }
    totals
}

#[cfg(test)]
mod tests {
    use super::*;

    fn estimate(
        prompts: &[Prompt],
        rows: &[(Uuid, i64, i64, String)],
        conflicts: &[Conflict],
        runs: &[Run],
        project: Uuid,
        window: Span,
    ) -> i64 {
        allocate(prompts, rows, conflicts, runs, &[window], false, &[])
            .get(&(0, project))
            .copied()
            .unwrap_or_default()
    }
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
            typed: Some(MINUTE),
            next_run: Some("r".into()),
            source_id: "codex".into(),
        }
    }

    fn direction(at: i64) -> (Uuid, i64, i64, String) {
        (A, at - MINUTE, at, Reason::HumanPromptCompose.code().into())
    }

    fn run() -> Run {
        Run {
            project: A,
            device: A,
            source: "codex".into(),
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
    fn unattended_or_unrelated_returns_earn_nothing() {
        let rows = [
            direction(MINUTE),
            (A, 4 * MINUTE, 5 * MINUTE, "BOUNDED_READ".into()),
            direction(6 * MINUTE),
        ];
        let score = |p| estimate(&[prompt(MINUTE), p], &rows, &[], &[run()], A, ALL);
        let returning = score(prompt(6 * MINUTE));
        let base = 0;
        assert!(returning > base);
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
            score(Prompt {
                source_id: "other".into(),
                ..prompt(6 * MINUTE)
            }),
            base
        );
        let prompt_only = estimate(
            &[prompt(MINUTE), prompt(6 * MINUTE)],
            &[direction(MINUTE), direction(6 * MINUTE)],
            &[],
            &[run()],
            A,
            ALL,
        );
        assert_eq!(prompt_only, 0);
    }

    #[test]
    fn linked_reflection_counts_once_and_only_when_adjacent() {
        let score = |end| {
            estimate(
                &[prompt(MINUTE), prompt(6 * MINUTE)],
                &[
                    direction(MINUTE),
                    (A, 4 * MINUTE, end, "CHECK_ITERATION".into()),
                    (A, 5 * MINUTE - 5000, 5 * MINUTE, "BOUNDED_READ".into()),
                    direction(6 * MINUTE),
                ],
                &[],
                &[run()],
                A,
                ALL,
            )
        };
        let full = score(5 * MINUTE - 5000);
        assert!(full > score(5 * MINUTE - 5001));
        assert_eq!(full, value(MINUTE, exposure(2 * MINUTE)));
    }

    #[test]
    fn rejects_unsubstantiated_duplicate_and_mismatched_evidence() {
        let rows = [
            direction(MINUTE),
            (A, 4 * MINUTE, 5 * MINUTE, "BOUNDED_READ".into()),
            direction(6 * MINUTE),
        ];
        let score = |p: &[Prompt], r: Run| {
            let mut prompts = p.to_vec();
            prompts.push(prompt(6 * MINUTE));
            estimate(&prompts, &rows, &[], &[r], A, ALL)
        };
        assert!(score(&[prompt(MINUTE)], run()) > 0);
        assert_eq!(
            score(
                &[
                    prompt(MINUTE),
                    Prompt {
                        typed: None,
                        ..prompt(4 * MINUTE)
                    }
                ],
                run()
            ),
            0
        );
        for end in [4 * MINUTE, 4 * MINUTE + 1] {
            let other = Run {
                device: B,
                active: vec![Span::new(MINUTE, end)],
                ..run()
            };
            assert_eq!(
                estimate(
                    &[prompt(MINUTE), prompt(6 * MINUTE)],
                    &rows,
                    &[],
                    &[run(), other],
                    A,
                    ALL
                ),
                0
            );
        }
        assert_eq!(score(&[], run()), 0);
        assert_eq!(score(&[prompt(MINUTE), prompt(MINUTE)], run()), 0);
        for p in [
            Prompt {
                next_run: Some("another-run".into()),
                ..prompt(MINUTE)
            },
            Prompt {
                next_run: None,
                ..prompt(MINUTE)
            },
            Prompt {
                typed: Some(4999),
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
                source: "other".into(),
                ..run()
            },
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
    fn old_estimates_cannot_substitute_for_measured_direction() {
        let legacy = |at| Prompt {
            typed: None,
            ..prompt(at)
        };
        let old = |a, b| (A, a, b, Reason::PriorEstimate.code().into());
        let rows = [
            old(MINUTE, MINUTE + 15_000),
            old(4 * MINUTE, 5 * MINUTE),
            old(5 * MINUTE, 5 * MINUTE + 15_000),
        ];
        let score = |ps: &[Prompt]| estimate(ps, &rows, &[], &[run()], A, ALL);
        assert_eq!(score(&[legacy(MINUTE)]), 0);
        assert_eq!(
            score(&[
                Prompt {
                    typed: Some(0),
                    ..legacy(MINUTE)
                },
                legacy(5 * MINUTE)
            ]),
            0
        );
        assert_eq!(
            score(&[
                legacy(MINUTE),
                Prompt {
                    task: "unrelated".into(),
                    ..legacy(5 * MINUTE)
                }
            ]),
            0
        );
        assert_eq!(score(&[legacy(MINUTE), legacy(5 * MINUTE)]), 0);
    }

    #[test]
    fn a_sustained_linked_edit_or_test_corroborates_the_result_automatically() {
        let score = |id, kind: Reason, at| {
            let action = Return {
                project: id,
                device: A,
                source: "codex".into(),
                task: "task".into(),
                run: "r".into(),
                at,
                duration: 10_000,
                activity: if kind == Reason::HumanTest {
                    "test"
                } else {
                    "edit"
                }
                .into(),
            };
            allocate(
                &[prompt(MINUTE)],
                &[direction(MINUTE), (id, at, at + 10_000, kind.code().into())],
                &[],
                &[run()],
                &[ALL],
                false,
                &[action],
            )
            .get(&(0, A))
            .copied()
            .unwrap_or_default()
        };
        let base = score(B, Reason::HumanEdit, 4 * MINUTE);
        assert_eq!(base, score(A, Reason::HumanTest, 6 * MINUTE));
        assert!(score(A, Reason::HumanTest, 4 * MINUTE) > base);
        assert_eq!(
            score(A, Reason::HumanEdit, 4 * MINUTE),
            score(A, Reason::HumanEdit, 5 * MINUTE)
        );
    }

    #[test]
    fn a_single_long_operation_stops_and_no_time_is_sold_twice() {
        let mut r = run();
        r.activity.truncate(1);
        r.activity.push(Span::new(2 * MINUTE, HOUR));
        r.active = vec![Span::new(MINUTE, HOUR)];
        let prompts = [prompt(MINUTE), prompt(HOUR + 2 * MINUTE)];
        let rows = [
            direction(MINUTE),
            (A, HOUR, HOUR + MINUTE, "BOUNDED_READ".into()),
            direction(HOUR + 2 * MINUTE),
            (B, 2 * MINUTE, 2 * MINUTE + 10_000, "HUMAN_EDIT".into()),
        ];
        let conflicts = [Conflict {
            span: Span::new(2 * MINUTE + 10_000, 2 * MINUTE + 20_000),
            projects: vec![A, B],
        }];
        assert_eq!(
            estimate(&prompts, &rows, &conflicts, &[r], A, ALL),
            value(MINUTE, exposure(40_000))
        );
    }

    #[test]
    fn simultaneous_claims_cannot_win_by_id_order() {
        let mut other = run();
        other.project = B;
        let rows = [
            direction(MINUTE),
            (B, 0, MINUTE, Reason::HumanPromptCompose.code().into()),
            (A, 4 * MINUTE, 5 * MINUTE, "BOUNDED_READ".into()),
            direction(6 * MINUTE),
            (B, 6 * MINUTE, 7 * MINUTE, "BOUNDED_READ".into()),
            (B, 7 * MINUTE, 8 * MINUTE, "HUMAN_PROMPT_COMPOSE".into()),
        ];
        let prompts = [
            prompt(MINUTE),
            prompt(6 * MINUTE),
            Prompt {
                project: B,
                ..prompt(8 * MINUTE)
            },
            Prompt {
                project: B,
                ..prompt(MINUTE)
            },
        ];
        for pair in [[run(), other.clone()], [other, run()]] {
            for project in [A, B] {
                assert_eq!(estimate(&prompts, &rows, &[], &pair, project, ALL), 0);
            }
        }
    }

    #[test]
    fn parallel_projects_share_one_curve_and_windows_cannot_restart_it() {
        let prompts = [
            prompt(MINUTE),
            prompt(7 * MINUTE),
            Prompt {
                project: B,
                ..prompt(9 * MINUTE)
            },
            Prompt {
                project: B,
                ..prompt(2 * MINUTE)
            },
        ];
        let rows = [
            direction(MINUTE),
            (B, MINUTE, 2 * MINUTE, "HUMAN_PROMPT_COMPOSE".into()),
            (A, 5 * MINUTE, 6 * MINUTE, "BOUNDED_READ".into()),
            direction(7 * MINUTE),
            (B, 7 * MINUTE, 8 * MINUTE, "BOUNDED_READ".into()),
            (B, 8 * MINUTE, 9 * MINUTE, "HUMAN_PROMPT_COMPOSE".into()),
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
            let score = |project, w| estimate(&prompts, &rows, &[], &runs, project, w);
            let a = score(A, ALL);
            let b = score(B, ALL);
            assert_eq!(a, value(MINUTE, exposure(2 * MINUTE)));
            assert_eq!(
                b,
                value(MINUTE, exposure(3 * MINUTE) - exposure(2 * MINUTE))
            );
            assert!(b < value(MINUTE, exposure(MINUTE)));
            assert_eq!(
                b,
                score(B, Span::new(0, 255555)) + score(B, Span::new(255555, ALL.end))
            );
            runs.reverse();
        }
    }

    #[test]
    fn without_fresh_direction_the_clock_resets_only_after_six_hours() {
        let first = run();
        for gap in [6 * HOUR - 1, 6 * HOUR] {
            let at = 4 * MINUTE + gap;
            let later = Run {
                run: "later".into(),
                active: vec![Span::new(at, at + MINUTE)],
                activity: vec![Span::new(at, at), Span::new(at, at + MINUTE)],
                ..run()
            };
            let n = estimate(
                &[
                    prompt(MINUTE),
                    prompt(6 * MINUTE),
                    prompt(at + 3 * MINUTE),
                    Prompt {
                        next_run: Some("later".into()),
                        ..prompt(at)
                    },
                ],
                &[
                    direction(MINUTE),
                    (A, 4 * MINUTE, 5 * MINUTE, "BOUNDED_READ".into()),
                    direction(6 * MINUTE),
                    direction(at),
                    (A, at + MINUTE, at + 2 * MINUTE, "BOUNDED_READ".into()),
                    direction(at + 3 * MINUTE),
                ],
                &[],
                &[first.clone(), later],
                A,
                Span::new(at, at + MINUTE),
            );
            let expected = if gap == 6 * HOUR {
                value(MINUTE, exposure(MINUTE))
            } else {
                value(MINUTE, exposure(3 * MINUTE) - exposure(2 * MINUTE))
            };
            assert_eq!(n, expected);
        }
    }

    #[test]
    fn fresh_direction_restores_only_its_measured_duration_once() {
        let at = 6 * MINUTE;
        let later = Run {
            run: "later".into(),
            active: vec![Span::new(at, at + MINUTE)],
            activity: vec![Span::new(at, at), Span::new(at, at + MINUTE)],
            ..run()
        };
        let prompts = [
            prompt(MINUTE),
            prompt(at + 3 * MINUTE),
            Prompt {
                next_run: Some("later".into()),
                ..prompt(at)
            },
        ];
        let rows = [
            direction(MINUTE),
            (A, 4 * MINUTE, 5 * MINUTE, "BOUNDED_READ".into()),
            direction(at),
            (A, at + MINUTE, at + 2 * MINUTE, "BOUNDED_READ".into()),
            direction(at + 3 * MINUTE),
        ];
        let runs = [run(), later];
        let amounts = |windows: &[Span]| {
            allocate(&prompts, &rows, &[], &runs, windows, true, &[])
                .values()
                .sum::<i64>()
        };
        let value_after = amounts(&[Span::new(at, at + MINUTE)]);
        assert_eq!(
            value_after,
            value(MINUTE, exposure(2 * MINUTE) - exposure(MINUTE))
        );
        assert_eq!(
            value_after,
            amounts(&[
                Span::new(at, at + 12345),
                Span::new(at + 12345, at + MINUTE)
            ])
        );
        assert!(value_after < value(MINUTE, exposure(MINUTE)));
    }

    #[test]
    fn short_direction_caps_long_streams_even_when_split() {
        let score = |w| {
            estimate(
                &[
                    Prompt {
                        typed: Some(5000),
                        ..prompt(MINUTE)
                    },
                    prompt(6 * MINUTE),
                ],
                &[
                    direction(MINUTE),
                    (A, 4 * MINUTE, 5 * MINUTE, "BOUNDED_READ".into()),
                    direction(6 * MINUTE),
                ],
                &[],
                &[run()],
                A,
                w,
            )
        };
        assert!((1..5000).contains(&score(ALL)));
        assert_eq!(
            score(Span::new(0, 199999)) + score(Span::new(199999, ALL.end)),
            score(ALL)
        );
        assert_eq!(exposure(HOUR), HOUR / 2);
        assert_eq!(exposure(2 * HOUR) - exposure(HOUR), HOUR / 6);
    }

    #[test]
    fn another_project_cannot_hide_or_supply_a_linked_return() {
        let t = 4 * MINUTE;
        let rows = [
            direction(MINUTE),
            (B, t, t + 5000, "HUMAN_EDIT".into()),
            (A, t + 6000, t + 16000, "HUMAN_TEST".into()),
        ];
        let score = |links: &[Return]| {
            allocate(&[prompt(MINUTE)], &rows, &[], &[run()], &[ALL], true, links)
                .get(&(0, A))
                .copied()
                .unwrap_or_default()
        };
        let link = |run: &str| Return {
            project: A,
            device: A,
            task: "task".into(),
            source: "codex".into(),
            run: run.into(),
            at: t + 6000,
            duration: 10000,
            activity: "test".into(),
        };
        let baseline = score(&[]);
        assert!(score(&[link("r")]) > baseline);
        assert_eq!(score(&[link("other")]), baseline);
        assert_eq!(score(&[link("r"), link("other")]), baseline);
        assert_eq!(
            score(&[Return {
                device: B,
                ..link("r")
            }]),
            baseline
        );
    }
}
