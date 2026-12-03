// SPDX-License-Identifier: AGPL-3.0-only
//! Where the member's counted time and agent runtime went, by editor, language, operating system, and agent harness and
//! model (PRD P09). Signed-in members only. Each counted dimension adds up to the range's counted time, and agent
//! runtime sits beside it, never added to it.
//!
//! Rules, so every part can be traced:
//! - Counted time is the published policy's credit, as `GET /api/v1/time` sums it. Shadow policies never appear here.
//! - A counted moment takes the value its project's editor heartbeat last reported inside the same credited span. Until
//!   the first such heartbeat, and after one that reports no value for that dimension, the moment is `not_reported`.
//! - Two devices that report different values at the same instant cancel out: that moment is `not_reported`.
//! - Raw events before the frozen boundary are deleted by retention, while their credit is kept. Those moments are
//!   `detail_expired`, never guessed. The boundary is the ledger's `frozen_before_ms`.
//! - The operating system is the one a device reported when it was paired, such as `linux` from `linux-x86_64`. Editor
//!   keys report none, so their time is `not_reported`.
//! - Agent runtime moments go to one run: the one that started first, ties broken by device and run ID. Overlapping runs
//!   count once, as the project analytics count them. Editors and languages aren't sent for agent runs, so they aren't
//!   broken down.

use crate::AppState;
use crate::auth::Caller;
use crate::error::Result;
use crate::time::{self, Window};
use axum::Json;
use axum::extract::{Query, State};
use serde::Serialize;
use sqlx::Row;
use std::collections::{BTreeMap, HashMap};
use tandem_engine::span::subtract;
use tandem_engine::{Run, Span, union};
use utoipa::ToSchema;
use uuid::Uuid;

/// What a part of time is attributed to.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Reported(String),
    NotReported,
    DetailExpired,
}

type Sums = BTreeMap<Key, i64>;

#[derive(Serialize, ToSchema, Clone, Debug, PartialEq, Eq)]
pub struct Part {
    /// `reported`, `not_reported` or `detail_expired`.
    pub state: String,
    /// The reported value. Null unless `state` is `reported`.
    pub value: Option<String>,
    pub seconds: i64,
}

#[derive(Serialize, ToSchema, Clone, Debug, PartialEq, Eq)]
pub struct Dimension {
    /// editor, language, os, harness or model.
    pub name: String,
    /// Largest first. Reported values come before not reported, which come before detail expired.
    pub parts: Vec<Part>,
}

#[derive(Serialize, ToSchema)]
pub struct Agent {
    /// Agent runtime, overlapping runs counted once. It overlaps your counted time, so never add the two.
    pub total_seconds: i64,
    /// harness, model and os. Each adds up to `total_seconds`.
    pub dimensions: Vec<Dimension>,
}

#[derive(Serialize, ToSchema)]
pub struct Breakdown {
    pub from: String,
    pub to: String,
    pub policy_id: String,
    pub revision: String,
    /// Counted time in the range, the figure `GET /api/v1/time` gives. Null when there are no usable records.
    pub total_seconds: Option<i64>,
    /// editor, language and os. Each adds up to `total_seconds`, and is empty when that is null.
    pub counted: Vec<Dimension>,
    pub agent: Agent,
}

/// One editor heartbeat's values, in the order `DIMENSIONS` lists them.
struct Beat {
    at: i64,
    values: [Option<String>; 3],
}

const COUNTED: [&str; 3] = ["editor", "language", "os"];
const AGENT: [&str; 3] = ["harness", "model", "os"];

/// The system family a device reported when it was paired: `linux` from `linux-x86_64`. Editor keys are paired with the
/// platform `wakatime`, which says nothing about the system, so they have none.
pub(crate) fn os_family(platform: Option<&str>) -> Option<String> {
    let platform = platform.filter(|p| *p != "wakatime")?;
    let family = platform.split('-').next()?;
    (!family.is_empty()).then(|| family.to_owned())
}

/// Splits `ms` into whole seconds that add up to the floor of their sum, so parts agree with the total exactly.
fn apportion(ms: &[i64]) -> Vec<i64> {
    let mut seconds: Vec<i64> = ms.iter().map(|m| m / 1000).collect();
    let mut owed = ms.iter().sum::<i64>() / 1000 - seconds.iter().sum::<i64>();
    // Each part's remainder is under a second and they add up to whole seconds, so the seconds owed are fewer than the
    // parts that have a remainder, and handing one to each of the largest remainders is always enough.
    let mut by_remainder: Vec<usize> = (0..ms.len()).collect();
    by_remainder.sort_by_key(|&i| std::cmp::Reverse(ms[i] % 1000));
    for i in by_remainder {
        if owed == 0 {
            break;
        }
        seconds[i] += 1;
        owed -= 1;
    }
    seconds
}

fn add(sums: &mut Sums, key: Key, ms: i64) {
    if ms > 0 {
        *sums.entry(key).or_default() += ms;
    }
}

fn key(value: &Option<String>) -> Key {
    match value {
        Some(value) => Key::Reported(value.clone()),
        None => Key::NotReported,
    }
}

/// The part of `from..to` inside `window`, in milliseconds.
fn inside(from: i64, to: i64, window: Span) -> i64 {
    Span::new(from, to)
        .clip(window)
        .map_or(0, |part| part.len())
}

/// Attributes a credited span's live part, from the editor heartbeats of its project inside that span. The whole span is
/// walked, so a moment gets the same value whatever range it's asked for; only the part inside `window` is counted.
fn attribute(beats: &[Beat], span: Span, window: Span, sums: &mut [Sums; 3]) {
    let from = beats.partition_point(|b| b.at < span.start);
    let to = beats.partition_point(|b| b.at < span.end);
    let mut at = span.start;
    let mut held: [Option<String>; 3] = [None, None, None];
    for instant in beats[from..to].chunk_by(|a, b| a.at == b.at) {
        for (d, sum) in sums.iter_mut().enumerate() {
            add(sum, key(&held[d]), inside(at, instant[0].at, window));
            // Heartbeats at one instant that disagree cancel out for that dimension.
            held[d] = if instant.iter().all(|b| b.values[d] == instant[0].values[d]) {
                instant[0].values[d].clone()
            } else {
                None
            };
        }
        at = instant[0].at;
    }
    for (d, sum) in sums.iter_mut().enumerate() {
        add(sum, key(&held[d]), inside(at, span.end, window));
    }
}

fn dimension(name: &str, sums: &Sums) -> Dimension {
    let rank = |key: &Key| match key {
        Key::Reported(_) => 0,
        Key::NotReported => 1,
        Key::DetailExpired => 2,
    };
    let mut rows: Vec<(&Key, i64)> = sums.iter().map(|(k, ms)| (k, *ms)).collect();
    rows.sort_by(|a, b| {
        rank(a.0)
            .cmp(&rank(b.0))
            .then(b.1.cmp(&a.1))
            .then(a.0.cmp(b.0))
    });
    let ms: Vec<i64> = rows.iter().map(|r| r.1).collect();
    let parts = rows
        .iter()
        .zip(apportion(&ms))
        .map(|((k, _), seconds)| {
            let (state, value) = match k {
                Key::Reported(value) => ("reported", Some(value.clone())),
                Key::NotReported => ("not_reported", None),
                Key::DetailExpired => ("detail_expired", None),
            };
            Part {
                state: state.to_owned(),
                value,
                seconds,
            }
        })
        .collect();
    Dimension {
        name: name.to_owned(),
        parts,
    }
}

#[utoipa::path(get, path = "/api/v1/breakdown", tag = "hours", params(Window),
    responses((status = 200, body = Breakdown)), security(("session" = [])))]
pub async fn breakdown(
    State(state): State<AppState>,
    caller: Caller,
    Query(window): Query<Window>,
) -> Result<Json<Breakdown>> {
    let user = caller.member()?;
    let span = window.span()?;
    let visible = time::visible_projects(&state, &caller, user).await?;
    let ledger = time::current(&state, user, &state.config.policy.id, None).await?;
    let total = time::time_result(&state, user, None, &visible, span, &ledger).await?;
    let frozen = ledger.detail["frozen_before_ms"].as_i64().unwrap_or(0);

    let mut platforms: HashMap<Uuid, Option<String>> = HashMap::new();
    for row in sqlx::query("SELECT id, platform FROM devices WHERE user_id = $1")
        .bind(user)
        .fetch_all(&state.db)
        .await?
    {
        platforms.insert(
            row.get("id"),
            os_family(row.get::<Option<String>, _>("platform").as_deref()),
        );
    }

    let mut counted: Vec<Dimension> = Vec::new();
    if total.total_seconds.is_some() {
        // Whole credited spans that overlap the range, so a span is attributed the same way for any range around it.
        let credits: Vec<(Uuid, Span)> = sqlx::query(
            "SELECT project_id, lower(span) AS a, upper(span) AS b FROM credit_spans
             WHERE user_id = $1 AND policy_id = $2 AND revision = $3 AND project_id = ANY($4) AND span && int8range($5, $6)",
        )
        .bind(user)
        .bind(&ledger.policy_id)
        .bind(ledger.revision)
        .bind(&visible)
        .bind(span.start)
        .bind(span.end)
        .fetch_all(&state.db)
        .await?
        .iter()
        .map(|row| (row.get("project_id"), Span::new(row.get("a"), row.get("b"))))
        .collect();
        let mut beats: BTreeMap<Uuid, Vec<Beat>> = BTreeMap::new();
        if let (Some(first), Some(last)) = (
            credits.iter().map(|(_, s)| s.start).min(),
            credits.iter().map(|(_, s)| s.end).max(),
        ) {
            for row in sqlx::query(
                "SELECT e.project_id, e.occurred_at_ms, e.device_id,
                        e.envelope->'payload'->>'editor' AS editor, e.envelope->'payload'->>'language' AS language
                 FROM events e
                 WHERE e.user_id = $1 AND e.event_type = 'editor.heartbeat' AND e.project_id = ANY($2)
                   AND e.occurred_at_ms >= $3 AND e.occurred_at_ms < $4
                 ORDER BY e.project_id, e.occurred_at_ms",
            )
            .bind(user)
            .bind(&visible)
            .bind(first)
            .bind(last)
            .fetch_all(&state.db)
            .await?
            {
                let device: Uuid = row.get("device_id");
                let os = platforms.get(&device).cloned().flatten();
                beats.entry(row.get("project_id")).or_default().push(Beat {
                    at: row.get("occurred_at_ms"),
                    values: [row.get("editor"), row.get("language"), os],
                });
            }
        }
        let mut sums: [Sums; 3] = Default::default();
        for (project, credited) in credits {
            let project_beats = beats.get(&project).map_or(&[][..], Vec::as_slice);
            // Moments before the frozen boundary lost their raw events, so they're never attributed.
            for sum in &mut sums {
                add(
                    sum,
                    Key::DetailExpired,
                    inside(credited.start, credited.end.min(frozen), span),
                );
            }
            let live = Span::new(credited.start.max(frozen), credited.end);
            if !live.is_empty() {
                attribute(project_beats, live, span, &mut sums);
            }
        }
        counted = COUNTED
            .iter()
            .zip(&sums)
            .map(|(name, sum)| dimension(name, sum))
            .collect();
    }

    // Agent runtime: each moment of a project's agent wall goes to the run that started first there.
    let mut agent: [Sums; 3] = Default::default();
    let mut by_project: BTreeMap<Uuid, Vec<(Span, Uuid, String, &Run)>> = BTreeMap::new();
    let runs: Vec<Run> = ledger.runs();
    for run in &runs {
        for active in &run.active {
            if let Some(part) = active.clip(span) {
                by_project.entry(run.project).or_default().push((
                    part,
                    run.device,
                    run.run.clone(),
                    run,
                ));
            }
        }
    }
    for items in by_project.values_mut() {
        items.sort_by(|a, b| (a.0.start, a.1, &a.2).cmp(&(b.0.start, b.1, &b.2)));
        let mut claimed: Vec<Span> = Vec::new();
        for (part, device, _, run) in items.iter() {
            let values = [
                Some(run.harness.clone()),
                run.model.clone(),
                platforms.get(device).cloned().flatten(),
            ];
            for piece in subtract(*part, &claimed) {
                for (d, sum) in agent.iter_mut().enumerate() {
                    add(sum, key(&values[d]), piece.len());
                }
            }
            claimed = union(claimed.into_iter().chain([*part]));
        }
    }
    let agent_total: i64 = agent[0].values().sum();
    let agent_dimensions = AGENT
        .iter()
        .zip(&agent)
        .map(|(name, sum)| dimension(name, sum))
        .collect();

    Ok(Json(Breakdown {
        from: total.from,
        to: total.to,
        policy_id: ledger.policy_id.clone(),
        revision: total.revision,
        total_seconds: total.total_seconds,
        counted,
        agent: Agent {
            total_seconds: agent_total / 1000,
            dimensions: agent_dimensions,
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_add_up_to_the_floored_total() {
        assert_eq!(apportion(&[1500, 1500, 500]), vec![2, 1, 0]);
        assert_eq!(apportion(&[999, 999, 999]), vec![1, 1, 0]);
        assert_eq!(apportion(&[]), Vec::<i64>::new());
        for case in [[1, 2, 3], [4_999, 4_999, 4_999], [1_000, 0, 1_000]] {
            let total: i64 = case.iter().sum();
            assert_eq!(
                apportion(&case).iter().sum::<i64>(),
                total / 1000,
                "{case:?}"
            );
        }
    }

    #[test]
    fn the_system_family_is_the_platform_without_its_architecture() {
        assert_eq!(os_family(Some("linux-x86_64")).as_deref(), Some("linux"));
        assert_eq!(os_family(Some("linux")).as_deref(), Some("linux"));
        assert_eq!(os_family(Some("wakatime")), None);
        assert_eq!(os_family(Some("-x")), None);
        assert_eq!(os_family(None), None);
    }

    #[test]
    fn disagreeing_heartbeats_at_one_instant_leave_that_moment_unreported() {
        let beat = |at: i64, editor: &str| Beat {
            at,
            values: [Some(editor.to_owned()), None, None],
        };
        let beats = [
            beat(10, "vim"),
            beat(20, "vim"),
            beat(20, "code"),
            beat(30, "code"),
        ];
        let mut sums: [Sums; 3] = Default::default();
        attribute(&beats, Span::new(0, 40), Span::new(0, 40), &mut sums);
        let editor = &sums[0];
        // 0-10 before the first heartbeat and 20-30, where the two editors disagree.
        assert_eq!(editor.get(&Key::NotReported), Some(&20));
        assert_eq!(editor.get(&Key::Reported("vim".into())), Some(&10));
        assert_eq!(editor.get(&Key::Reported("code".into())), Some(&10));
        assert_eq!(editor.values().sum::<i64>(), 40);
    }
}
