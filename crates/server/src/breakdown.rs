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
//! - The counted `harness` is the agent tool a counted moment sits with: the one whose run is going, else the one whose
//!   run last ran inside the same credited span, until an editor heartbeat outside any run takes over. Up to two
//!   minutes before a span's first run go to that run too, as the typing of its prompt. A span with no run is
//!   `not_reported`.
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
use tandem_engine::{Run, Span, share_ms};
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

/// What agents produced and used, as their hooks reported it. A figure nothing reported is null, which is not zero.
/// Counts only, and none of it earns time.
#[derive(Serialize, ToSchema)]
pub struct Produced {
    pub agent_lines_added: Option<i64>,
    pub agent_lines_removed: Option<i64>,
    /// Model tokens read, cache reads left out.
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    /// Agent runs that ended in the range, and how many of them reported tokens.
    pub runs_ended: i64,
    pub runs_with_tokens: i64,
    /// Part of the range is older than the detailed records, so these sums may be missing some of it.
    pub detail_expired: bool,
}

async fn produced(
    state: &AppState,
    user: Uuid,
    projects: &[Uuid],
    window: Span,
    frozen: i64,
) -> Result<Produced> {
    // A conflicting copy of an event is counted once, as first received. One report can't overflow the sum.
    // `least` skips nulls, so each sum filters to the reports that carried the figure.
    let row = sqlx::query(
        "SELECT sum(least((p->>'lines_added')::numeric, 1e9)) FILTER (WHERE agent AND p->>'lines_added' IS NOT NULL)::bigint AS added,
                sum(least((p->>'lines_removed')::numeric, 1e9)) FILTER (WHERE agent AND p->>'lines_removed' IS NOT NULL)::bigint AS removed,
                sum(least((p->>'input_tokens')::numeric, 1e12)) FILTER (WHERE p->>'input_tokens' IS NOT NULL)::bigint AS input,
                sum(least((p->>'output_tokens')::numeric, 1e12)) FILTER (WHERE p->>'output_tokens' IS NOT NULL)::bigint AS output,
                count(*) FILTER (WHERE event_type = 'agent.run.end') AS runs,
                count(*) FILTER (WHERE event_type = 'agent.run.end' AND p->>'input_tokens' IS NOT NULL) AS counted
         FROM (
             SELECT DISTINCT ON (device_id, event_id)
                    event_type, envelope->'payload' AS p, envelope->>'actor' = 'agent' AS agent
             FROM tandem_uncontested_events
             WHERE user_id = $1 AND project_id = ANY($2) AND occurred_at_ms >= $3 AND occurred_at_ms < $4
               AND event_type IN ('artifact.change', 'agent.run.end')
             ORDER BY device_id, event_id, received_at
         ) e",
    )
    .bind(user)
    .bind(projects)
    .bind(window.start)
    .bind(window.end)
    .fetch_one(&state.db)
    .await?;
    Ok(Produced {
        agent_lines_added: row.get("added"),
        agent_lines_removed: row.get("removed"),
        input_tokens: row.get("input"),
        output_tokens: row.get("output"),
        runs_ended: row.get("runs"),
        runs_with_tokens: row.get("counted"),
        detail_expired: window.start < frozen,
    })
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
    pub produced: Produced,
}

/// One editor heartbeat's values, in the order `DIMENSIONS` lists them.
struct Beat<const N: usize = 3> {
    at: i64,
    values: [Option<String>; N],
}

/// The counted dimensions that editor heartbeats report. `harness` comes from agent runs and leads them.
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

/// Attributes a credited span's live part, from the reports of its project inside that span. The whole span is
/// walked, so a moment gets the same value whatever range it's asked for; only the part inside `window` is counted.
/// `(whole, weight)` is the credited span the live part belongs to, so partial credit is shared out by the same
/// running total every other figure uses.
fn attribute<const N: usize>(
    beats: &[Beat<N>],
    span: Span,
    (whole, weight): (Span, u32),
    window: Span,
    sums: &mut [Sums; N],
) {
    let from = beats.partition_point(|b| b.at < span.start);
    let to = beats.partition_point(|b| b.at < span.end);
    let mut at = span.start;
    let mut held: [Option<String>; N] = std::array::from_fn(|_| None);
    for instant in beats[from..to].chunk_by(|a, b| a.at == b.at) {
        for (d, sum) in sums.iter_mut().enumerate() {
            let part = Span::new(at, instant[0].at).clip(window);
            add(
                sum,
                key(&held[d]),
                part.map_or(0, |part| share_ms(whole, weight, part)),
            );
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
        let part = Span::new(at, span.end).clip(window);
        add(
            sum,
            key(&held[d]),
            part.map_or(0, |part| share_ms(whole, weight, part)),
        );
    }
}

/// How much time before a span's first run is taken to be the typing of its prompt.
const LEAD_IN_MS: i64 = 120_000;

/// Which tool's run owns each moment of one project, by the same rule as agent runtime: the run that started first.
/// The result is disjoint and in time order.
fn owners(mut runs: Vec<(Span, Uuid, &str, &str)>) -> Vec<(Span, String)> {
    runs.sort_by(|a, b| (a.0.start, a.1, a.2).cmp(&(b.0.start, b.1, b.2)));
    let mut claimed: Vec<Span> = Vec::new();
    let mut owned: Vec<(Span, String)> = Vec::new();
    for (part, _, _, harness) in runs {
        for piece in subtract(part, &claimed) {
            owned.push((piece, harness.to_owned()));
        }
        claim(&mut claimed, part);
    }
    owned.sort_by_key(|(span, _)| span.start);
    owned
}

/// The tool changes inside one credited span: each run that is going there, and each editor heartbeat outside every
/// run, which says the work moved on without one.
fn harness_beats(owned: &[(Span, String)], editor: &[i64], span: Span) -> Vec<Beat<1>> {
    let first = owned.partition_point(|(run, _)| run.end <= span.start);
    let mut beats: Vec<Beat<1>> = owned[first..]
        .iter()
        .take_while(|(run, _)| run.start < span.end)
        .map(|(run, harness)| Beat {
            at: run.start.max(span.start),
            values: [Some(harness.clone())],
        })
        .collect();
    let from = editor.partition_point(|&at| at < span.start);
    for &at in editor[from..].iter().take_while(|&&at| at < span.end) {
        let after = owned.partition_point(|(run, _)| run.end <= at);
        if owned.get(after).is_none_or(|(run, _)| run.start > at) {
            beats.push(Beat { at, values: [None] });
        }
    }
    beats.sort_by_key(|b| b.at);
    // Before the first run you were writing its prompt.
    if let Some(Beat {
        values: [Some(harness)],
        at,
    }) = beats.first()
    {
        let (harness, at) = (harness.clone(), (at - LEAD_IN_MS).max(span.start));
        beats.insert(
            0,
            Beat {
                at,
                values: [Some(harness)],
            },
        );
    }
    beats.dedup_by(|b, a| a.at == b.at && a.values == b.values);
    beats
}

/// Adds one heartbeat row to its project's beats. The main fetch arrives in time order per project; the straddling
/// lookup below arrives earlier than those, and the caller sorts it back into place.
fn push_beat(
    beats: &mut BTreeMap<Uuid, Vec<Beat>>,
    heartbeats: &mut BTreeMap<Uuid, Vec<i64>>,
    row: &sqlx::postgres::PgRow,
    platforms: &HashMap<Uuid, Option<String>>,
) {
    // Editor spans add language evidence without changing which agent owns a minute.
    if row.get::<bool, _>("heartbeat") {
        heartbeats
            .entry(row.get("project_id"))
            .or_default()
            .push(row.get("occurred_at_ms"));
    }
    let device: Uuid = row.get("device_id");
    let os = platforms.get(&device).cloned().flatten();
    beats.entry(row.get("project_id")).or_default().push(Beat {
        at: row.get("occurred_at_ms"),
        values: [row.get("editor"), row.get("language"), os],
    });
}

/// Attributes agent runtime spans, already sorted so the earliest run wins each moment. `claimed` holds the union
/// of spans seen so far; each item claims only its unclaimed pieces, then merges itself in. Merging in place keeps
/// this at one insertion per span instead of rebuilding the whole union after every span.
fn attribute_agent(items: &[(Span, [Option<String>; 3])], sums: &mut [Sums; 3]) {
    let mut claimed: Vec<Span> = Vec::new();
    for (part, values) in items {
        for piece in subtract(*part, &claimed) {
            for (d, sum) in sums.iter_mut().enumerate() {
                add(sum, key(&values[d]), piece.len());
            }
        }
        claim(&mut claimed, *part);
    }
}

/// Merges `part` into `claimed`, which stays sorted, disjoint and touching-joined, as `union` would leave it.
fn claim(claimed: &mut Vec<Span>, part: Span) {
    if part.is_empty() {
        return;
    }
    let first = claimed.partition_point(|s| s.end < part.start);
    let mut start = part.start;
    let mut end = part.end;
    let mut last = first;
    while last < claimed.len() && claimed[last].start <= end {
        start = start.min(claimed[last].start);
        end = end.max(claimed[last].end);
        last += 1;
    }
    claimed.splice(first..last, [Span::new(start, end)]);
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
    let (mut tx, ledger) = time::snapshot(&state, user).await?;
    let total = time::time_result(&mut tx, user, None, &visible, span, &ledger).await?;
    let frozen = ledger.detail["frozen_before_ms"].as_i64().unwrap_or(0);

    let credits: Vec<(Uuid, Span, u32)> = if total.total_seconds.is_some() {
        // Whole credited spans that overlap the range, so a span is attributed the same way for any range around it.
        sqlx::query(
            "SELECT project_id, lower(span) AS a, upper(span) AS b, weight_ppm FROM credit_spans
             WHERE user_id = $1 AND policy_id = $2 AND revision = $3 AND project_id = ANY($4) AND span && int8range($5, $6)",
        )
        .bind(user)
        .bind(&ledger.policy_id)
        .bind(ledger.revision)
        .bind(&visible)
        .bind(span.start)
        .bind(span.end)
        .fetch_all(&mut *tx)
        .await?
        .iter()
        .map(|row| {
            (
                row.get("project_id"),
                Span::new(row.get("a"), row.get("b")),
                row.get::<i32, _>("weight_ppm") as u32,
            )
        })
        .collect()
    } else {
        Vec::new()
    };
    tx.commit().await?;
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

    let ran: Vec<Run> = ledger.runs();
    let mut counted: Vec<Dimension> = Vec::new();
    if total.total_seconds.is_some() {
        let mut beats: BTreeMap<Uuid, Vec<Beat>> = BTreeMap::new();
        let mut heartbeats = BTreeMap::new();
        // Only heartbeats inside the requested range can change a counted moment, plus the last one before the
        // range inside a credited span that straddles its start (below): heartbeats after the range end never
        // count, and neither do heartbeats in gaps between credited spans, because `attribute` only walks beats
        // inside each span.
        for row in sqlx::query(
            "SELECT e.project_id, e.occurred_at_ms, e.device_id, e.event_type='editor.heartbeat' AS heartbeat,
                    CASE WHEN e.event_type='human.activity.span' THEN 'vscode' ELSE e.envelope->'payload'->>'editor' END AS editor, e.envelope->'payload'->>'language' AS language
             FROM tandem_uncontested_events e
             WHERE e.user_id = $1 AND (e.event_type = 'editor.heartbeat' OR (e.event_type='human.activity.span' AND e.source_id='vscode')) AND e.project_id = ANY($2)
               AND e.occurred_at_ms >= $3 AND e.occurred_at_ms < $4
             ORDER BY e.project_id, e.occurred_at_ms",
        )
        .bind(user)
        .bind(&visible)
        .bind(span.start)
        .bind(span.end)
        .fetch_all(&state.db)
        .await?
        {
            push_beat(&mut beats, &mut heartbeats, &row, &platforms);
        }
        // A credited span that starts before the range but ends inside it keeps the value its last heartbeat
        // before the range reported, so fetch just that instant per such project rather than every heartbeat
        // since the span began. Credited spans never overlap, so at most one span per project straddles the
        // range start.
        let mut straddling: Vec<(Uuid, i64)> = Vec::new();
        for (project, credited, _) in &credits {
            if credited.start < span.start
                && credited.end > span.start
                && !straddling.iter().any(|(p, _)| p == project)
            {
                straddling.push((*project, credited.start));
            }
        }
        for (project, since) in straddling {
            let rows = sqlx::query(
                "SELECT e.project_id, e.occurred_at_ms, e.device_id, e.event_type='editor.heartbeat' AS heartbeat,
                        CASE WHEN e.event_type='human.activity.span' THEN 'vscode' ELSE e.envelope->'payload'->>'editor' END AS editor, e.envelope->'payload'->>'language' AS language
                 FROM tandem_uncontested_events e
                 WHERE e.user_id = $1 AND (e.event_type = 'editor.heartbeat' OR (e.event_type='human.activity.span' AND e.source_id='vscode')) AND e.project_id = $2
                   AND e.occurred_at_ms >= $3 AND e.occurred_at_ms < $4
                   AND e.occurred_at_ms = (
                     SELECT max(e2.occurred_at_ms) FROM tandem_uncontested_events e2
                     WHERE e2.user_id = $1 AND e2.event_type=e.event_type AND (e2.event_type='editor.heartbeat' OR e2.source_id='vscode') AND e2.project_id = $2
                       AND e2.occurred_at_ms >= $3 AND e2.occurred_at_ms < $4
                   )
                 ORDER BY e.occurred_at_ms",
            )
            .bind(user)
            .bind(project)
            .bind(since)
            .bind(span.start)
            .fetch_all(&state.db)
            .await?;
            for row in &rows {
                push_beat(&mut beats, &mut heartbeats, row, &platforms);
            }
            if let Some(list) = heartbeats.get_mut(&project) {
                list.sort_unstable();
            }
            if let Some(list) = beats.get_mut(&project) {
                list.sort_by_key(|b| b.at);
            }
        }
        let mut runs: HashMap<Uuid, Vec<(Span, Uuid, &str, &str)>> = HashMap::new();
        for run in &ran {
            for active in &run.active {
                runs.entry(run.project).or_default().push((
                    *active,
                    run.device,
                    run.run.as_str(),
                    run.harness.as_str(),
                ));
            }
        }
        let runs: HashMap<Uuid, Vec<(Span, String)>> = runs
            .into_iter()
            .map(|(project, runs)| (project, owners(runs)))
            .collect();
        let mut sums: [Sums; 3] = Default::default();
        let mut harness: [Sums; 1] = Default::default();
        for (project, credited, weight) in credits {
            let project_beats = beats.get(&project).map_or(&[][..], Vec::as_slice);
            // Moments before the frozen boundary lost their raw events, so they're never attributed.
            for sum in &mut sums {
                add(
                    sum,
                    Key::DetailExpired,
                    Span::new(credited.start, credited.end.min(frozen))
                        .clip(span)
                        .map_or(0, |part| share_ms(credited, weight, part)),
                );
            }
            add(
                &mut harness[0],
                Key::DetailExpired,
                Span::new(credited.start, credited.end.min(frozen))
                    .clip(span)
                    .map_or(0, |part| share_ms(credited, weight, part)),
            );
            let live = Span::new(credited.start.max(frozen), credited.end);
            if !live.is_empty() {
                attribute(project_beats, live, (credited, weight), span, &mut sums);
                let owned = runs.get(&project).map_or(&[][..], Vec::as_slice);
                let changes = harness_beats(
                    owned,
                    heartbeats.get(&project).map_or(&[], Vec::as_slice),
                    live,
                );
                attribute(&changes, live, (credited, weight), span, &mut harness);
            }
        }
        counted = std::iter::once(dimension("harness", &harness[0]))
            .chain(
                COUNTED
                    .iter()
                    .zip(&sums)
                    .map(|(name, sum)| dimension(name, sum)),
            )
            .collect();
    }

    // Agent runtime: each moment of a project's agent wall goes to the run that started first there.
    let mut agent: [Sums; 3] = Default::default();
    let mut by_project: BTreeMap<Uuid, Vec<(Span, Uuid, String, &Run)>> = BTreeMap::new();
    for run in &ran {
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
        let ordered: Vec<(Span, [Option<String>; 3])> = items
            .iter()
            .map(|(part, device, _, run)| {
                (
                    *part,
                    [
                        Some(run.harness.clone()),
                        run.model.clone(),
                        platforms.get(device).cloned().flatten(),
                    ],
                )
            })
            .collect();
        attribute_agent(&ordered, &mut agent);
    }
    let agent_total: i64 = agent[0].values().sum();
    let agent_dimensions = AGENT
        .iter()
        .zip(&agent)
        .map(|(name, sum)| dimension(name, sum))
        .collect();

    let produced = produced(&state, user, &visible, span, frozen).await?;
    Ok(Json(Breakdown {
        produced,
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
    fn counted_time_sits_with_the_run_in_its_span_until_the_editor_takes_over() {
        let device = Uuid::nil();
        let owned = owners(vec![
            (Span::new(10, 20), device, "a", "claude"),
            (Span::new(15, 30), device, "b", "codex"),
        ]);
        let editor = [15, 40];
        let all = Span::new(0, 50);
        let mut sums: [Sums; 1] = Default::default();
        let beats = harness_beats(&owned, &editor, all);
        attribute(&beats, all, (all, 1_000_000), all, &mut sums);
        // The lead-in and 10-20 are the first run's, 20-40 the second's, then an editor report with no run going.
        assert_eq!(sums[0].get(&Key::Reported("claude".into())), Some(&20));
        assert_eq!(sums[0].get(&Key::Reported("codex".into())), Some(&20));
        assert_eq!(sums[0].get(&Key::NotReported), Some(&10));
        assert!(harness_beats(&owned, &editor, Span::new(32, 40)).is_empty());
        // Only so much before a run is its prompt.
        let late = harness_beats(
            &[(Span::new(600_000, 700_000), "fx".into())],
            &[],
            Span::new(0, 700_000),
        );
        assert_eq!(late[0].at, 600_000 - LEAD_IN_MS);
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
        let all = Span::new(0, 40);
        attribute(&beats, all, (all, 1_000_000), all, &mut sums);
        let editor = &sums[0];
        // 0-10 before the first heartbeat and 20-30, where the two editors disagree.
        assert_eq!(editor.get(&Key::NotReported), Some(&20));
        assert_eq!(editor.get(&Key::Reported("vim".into())), Some(&10));
        assert_eq!(editor.get(&Key::Reported("code".into())), Some(&10));
        assert_eq!(editor.values().sum::<i64>(), 40);
    }

    /// A tiny deterministic generator, so the property tests below cover many shapes without a random dependency.
    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            self.0 >> 11
        }
    }

    #[test]
    fn claiming_one_span_at_a_time_matches_union() {
        let mut rng = Lcg(0x9e3779b97f4a7c15);
        for _ in 0..500 {
            let mut spans = Vec::new();
            let mut claimed: Vec<Span> = Vec::new();
            for _ in 0..rng.next() % 12 {
                let start = (rng.next() % 100) as i64;
                // Lengths include zero, so empty spans and touching spans occur.
                let span = Span::new(start, start + (rng.next() % 20) as i64);
                spans.push(span);
                claim(&mut claimed, span);
            }
            assert_eq!(claimed, tandem_engine::union(spans), "{claimed:?}");
        }
    }

    /// The old loop, kept as the reference: rebuild the whole union after every span.
    fn naive_agent(items: &[(Span, [Option<String>; 3])]) -> [Sums; 3] {
        let mut sums: [Sums; 3] = Default::default();
        let mut claimed: Vec<Span> = Vec::new();
        for (part, values) in items {
            for piece in subtract(*part, &claimed) {
                for (d, sum) in sums.iter_mut().enumerate() {
                    add(sum, key(&values[d]), piece.len());
                }
            }
            claimed = tandem_engine::union(claimed.into_iter().chain([*part]));
        }
        sums
    }

    #[test]
    fn agent_attribution_matches_rebuilding_the_union() {
        let values = [
            [
                Some("claude".to_owned()),
                Some("opus".to_owned()),
                Some("linux".to_owned()),
            ],
            [Some("codex".to_owned()), None, Some("macos".to_owned())],
            [Some("claude".to_owned()), None, None],
        ];
        let mut rng = Lcg(0xd1b54a32d192ed03);
        for _ in 0..300 {
            let mut items: Vec<(Span, [Option<String>; 3])> = Vec::new();
            for _ in 0..rng.next() % 14 {
                let start = (rng.next() % 100) as i64;
                let span = Span::new(start, start + (rng.next() % 25) as i64);
                items.push((span, values[(rng.next() % 3) as usize].clone()));
            }
            // The handler sorts by span start before attributing; do the same here.
            items.sort_by_key(|(span, _)| span.start);
            let mut sums: [Sums; 3] = Default::default();
            attribute_agent(&items, &mut sums);
            assert_eq!(sums, naive_agent(&items), "{items:?}");
        }
    }

    #[test]
    fn the_first_run_wins_overlapping_moments() {
        let items = [
            (Span::new(0, 100), [Some("first".to_owned()), None, None]),
            (Span::new(50, 150), [Some("second".to_owned()), None, None]),
            (Span::new(150, 200), [Some("second".to_owned()), None, None]),
        ];
        let mut sums: [Sums; 3] = Default::default();
        attribute_agent(&items, &mut sums);
        assert_eq!(sums[0].get(&Key::Reported("first".into())), Some(&100));
        assert_eq!(sums[0].get(&Key::Reported("second".into())), Some(&100));
        assert_eq!(sums[0].values().sum::<i64>(), 200);
    }
}
