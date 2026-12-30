// SPDX-License-Identifier: AGPL-3.0-only
//! The member's week at a glance, for the dashboard. Signed-in members only: it shows agent time beside counted
//! time, which apps read only through their own scopes.

use crate::AppState;
use crate::auth::Caller;
use crate::error::{Problem, Result};
use crate::time::{Current, snapshot};
use axum::Json;
use axum::extract::{Query, State};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::Row;
use std::collections::BTreeMap;
use tandem_engine::span::{measure, subtract};
use tandem_engine::{Span, share_ms, union};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

const MAX_BUCKETS: usize = 62;

#[derive(Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct Edges {
    /// Instants in milliseconds, ascending, one more than the number of days: your local midnights, so each day is
    /// your own day, including 23 and 25 hour ones.
    pub edges: String,
}

pub(crate) fn buckets(edges: &str) -> Result<Vec<Span>> {
    let invalid = || {
        Problem::bad_request(
            "Give 2 to 63 ascending times in milliseconds, each day at most 26 hours.",
        )
    };
    let times: Vec<i64> = edges
        .split(',')
        .map(|e| e.trim().parse().map_err(|_| invalid()))
        .collect::<Result<_>>()?;
    if times.len() < 2 || times.len() > MAX_BUCKETS + 1 {
        return Err(invalid());
    }
    times
        .windows(2)
        .map(|w| {
            w[1].checked_sub(w[0])
                .filter(|d| (1..=26 * 3_600_000).contains(d))
                .map(|_| Span::new(w[0], w[1]))
                .ok_or_else(invalid)
        })
        .collect()
}

#[derive(Serialize, ToSchema)]
pub struct ProjectDay {
    /// Index into the requested days.
    pub day: usize,
    pub project_id: Uuid,
    /// Counted time before rounding each project and day to seconds.
    #[schema(required = false)]
    pub counted_ms: i64,
    /// Counted time.
    pub seconds: i64,
    /// Counted from your own input.
    pub direct_seconds: i64,
    #[schema(required = false)]
    pub direct_ms: i64,
    /// Counted from short, bounded estimates.
    pub inferred_seconds: i64,
    /// Counted time while your agent was also running on this project. Part of `seconds`.
    pub with_agent_seconds: i64,
    /// Same-project overlap before rounding to seconds.
    #[schema(required = false)]
    pub with_agent_ms: i64,
    #[schema(required = false)]
    pub inferred_ms: i64,
    /// Agent runtime outside credited intervals on this project. Can overlap other projects.
    pub agent_alone_seconds: i64,
    /// Relative to this project only. Never add across projects.
    pub agent_alone_ms: Option<i64>,
    pub agent_wall_ms: Option<i64>,
    /// Private estimate for delegated work, separate from every published total.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delegated_ms: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct Source {
    pub source_id: String,
    pub last_at: String,
}

#[derive(Serialize, ToSchema)]
pub struct Overview {
    #[schema(required = false)]
    pub basis: ClockBasis,
    pub policy_id: String,
    pub revision: String,
    pub as_of: String,
    pub provisional: bool,
    pub days: Vec<ProjectDay>,
    /// One account-wide clock per requested day, including empty days, in order.
    #[schema(required = false)]
    pub activity: Vec<DayActivity>,
    /// What reported during these days, newest first.
    pub sources: Vec<Source>,
    pub first_activity_at: Option<String>,
    /// The newest activity ever received, if any.
    pub last_activity_at: Option<String>,
}

/// Identity of the account ledger behind both views. This binds the exact
/// bucket edges, not the timezone inferred from a display date. Sources and
/// private delegation estimates are live diagnostics outside this identity.
#[derive(Serialize, ToSchema)]
pub struct ClockBasis {
    pub version: u8,
    pub scope: String,
    pub edges_ms: Vec<i64>,
    pub policy_digest: String,
    pub estimator_version: String,
    pub metric_definition: Option<String>,
    pub input_cutoff_ms: Option<i64>,
    /// Opaque equality key for this member, immutable ledger and partition.
    /// Absent for pending or incomplete identities. Does not attest coverage.
    pub snapshot_id: Option<String>,
}

fn basis(
    user: Uuid,
    ledger: &Current,
    days: &[Span],
    provisional: bool,
    has_wall: bool,
) -> ClockBasis {
    let mut edges_ms: Vec<_> = days.iter().map(|day| day.start).collect();
    if let Some(last) = days.last() {
        edges_ms.push(last.end);
    }
    let metric = ledger.detail["metric_definition"]
        .as_str()
        .filter(|m| !m.is_empty());
    let input = ledger.input_digest.as_deref().filter(|id| !id.is_empty());
    let snapshot_id = input.zip(metric).and_then(|(input, metric)| {
        if provisional
            || ledger.policy_id.is_empty()
            || ledger.policy_digest.is_empty()
            || ledger.estimator_version.is_empty()
            || !has_wall
        {
            return None;
        }
        // Domain-separated, ordered fields with unambiguous boundaries.
        let bytes = serde_json::to_vec(&(
            "tandem.account-clock.v1",
            user,
            &edges_ms,
            metric,
            &ledger.policy_id,
            &ledger.policy_digest,
            &ledger.estimator_version,
            ledger.revision,
            ledger.input_cutoff_ms,
            input,
        ))
        .ok()?;
        Some(format!("{:x}", Sha256::digest(bytes)))
    });
    ClockBasis {
        version: 1,
        scope: "account".into(),
        edges_ms,
        policy_digest: ledger.policy_digest.clone(),
        estimator_version: ledger.estimator_version.clone(),
        metric_definition: metric.map(str::to_owned),
        input_cutoff_ms: input.map(|_| ledger.input_cutoff_ms),
        snapshot_id,
    }
}

/// Disjoint wall components on one account clock. The first four fields
/// describe weighted policy credit and are never added to the wall components.
#[derive(Serialize, ToSchema, Default, Debug, PartialEq)]
pub struct ClockPartition {
    pub credited_ms: i64,
    pub direct_ms: i64,
    pub inferred_ms: i64,
    /// Policy allowances, if any. They carry no assertion of human presence.
    pub other_credit_ms: i64,
    pub human_only_ms: i64,
    pub agent_only_ms: i64,
    /// Any simultaneous machine activity on the human interval's project.
    pub same_project_overlap_ms: i64,
    /// Simultaneous machine activity exclusively on other projects.
    pub cross_project_only_ms: i64,
}

/// Observed intervals and a separate breakdown of policy credit.
#[derive(Serialize, ToSchema, Default, Debug, PartialEq)]
pub struct DayActivity {
    pub human_supported_ms: i64,
    pub agent_wall_ms: i64,
    /// Simultaneous human and agent activity, even on different projects.
    pub overlap_ms: i64,
    /// Elapsed time with either kind of activity. Never add this to credited time.
    pub combined_activity_ms: i64,
    /// Credited milliseconds by ledger reason. Adds up to counted time.
    #[schema(required = false)]
    pub credit_by_reason_ms: BTreeMap<String, i64>,
    /// Unavailable if this historical ledger did not preserve machine spans.
    pub partition: Option<ClockPartition>,
}

fn activity(human: Vec<Span>, agent: Vec<Span>) -> DayActivity {
    let human = union(human);
    let agent = union(agent);
    let human_supported_ms = measure(&human);
    let agent_wall_ms = measure(&agent);
    let overlap_ms = intersection_ms(&human, &agent);
    DayActivity {
        human_supported_ms,
        agent_wall_ms,
        overlap_ms,
        combined_activity_ms: human_supported_ms + agent_wall_ms - overlap_ms,
        credit_by_reason_ms: BTreeMap::new(),
        partition: None,
    }
}

// Both inputs are sorted disjoint unions. No per-intersection allocations.
fn intersection_ms(left: &[Span], right: &[Span]) -> i64 {
    let (mut i, mut j, mut ms) = (0, 0, 0);
    while let (Some(a), Some(b)) = (left.get(i), right.get(j)) {
        if let Some(part) = a.clip(*b) {
            ms += part.len();
        }
        if a.end <= b.end {
            i += 1;
        } else {
            j += 1;
        }
    }
    ms
}

struct Credit {
    span: Span,
    weight: u32,
    kind: String,
    reason: String,
}

type Credits = BTreeMap<Uuid, Vec<Credit>>;

/// Candidate spans from a sorted, disjoint list (agent union or ledger credits).
fn overlapping<T>(ordered: &[T], query: Span, span: impl Fn(&T) -> Span) -> &[T] {
    if query.is_empty() {
        return &[];
    }
    let first = ordered.partition_point(|s| span(s).end <= query.start);
    let rest = &ordered[first..];
    &rest[..rest.partition_point(|s| span(s).start < query.end)]
}

type AgentWall = BTreeMap<Uuid, Vec<Span>>;

fn rows_for(
    wall: Option<AgentWall>,
    credit: &Credits,
    days: &[Span],
) -> (Vec<ProjectDay>, Vec<DayActivity>) {
    let has_wall = wall.is_some();
    let wall = wall.unwrap_or_default();
    let projects: std::collections::BTreeSet<Uuid> =
        credit.keys().chain(wall.keys()).copied().collect();
    let mut clocks = Vec::with_capacity(days.len());
    let mut out = Vec::new();
    for (day, window) in days.iter().enumerate() {
        let mut human_day = Vec::new();
        let mut agent_day = Vec::new();
        let mut reasons: BTreeMap<&str, i64> = BTreeMap::new();
        let mut partition = ClockPartition::default();
        for project in &projects {
            let counted = overlapping(
                credit.get(project).map_or(&[][..], Vec::as_slice),
                *window,
                |c| c.span,
            );
            let agent: Vec<Span> = overlapping(
                wall.get(project).map_or(&[][..], Vec::as_slice),
                *window,
                |s| *s,
            )
            .iter()
            .filter_map(|s| s.clip(*window))
            .collect();
            if counted.is_empty() && agent.is_empty() {
                continue;
            }
            let mut total = 0;
            let mut direct_ms = 0;
            let mut inferred_ms = 0;
            let mut with_agent = 0;
            let mut shared_extent = 0;
            for c in counted {
                let Some(part) = c.span.clip(*window) else {
                    continue;
                };
                let is_human = matches!(c.kind.as_str(), "direct" | "inferred");
                if is_human {
                    human_day.push(part);
                }
                // Use the original span as the rounding origin even across midnight.
                let ms = share_ms(c.span, c.weight, part);
                total += ms;
                *reasons.entry(&c.reason).or_default() += ms;
                match c.kind.as_str() {
                    "direct" => direct_ms += ms,
                    "inferred" => inferred_ms += ms,
                    _ => {}
                }
                for a in overlapping(&agent, part, |s| *s) {
                    if let Some(shared) = part.clip(*a) {
                        shared_extent += shared.len();
                        // Credit spans are exclusive account-wide. Each
                        // project wall is already a union, so this counts
                        // the instant once even with concurrent agents.
                        if is_human {
                            partition.same_project_overlap_ms += shared.len();
                        }
                        with_agent += share_ms(c.span, c.weight, shared);
                    }
                }
            }
            partition.credited_ms += total;
            partition.direct_ms += direct_ms;
            partition.inferred_ms += inferred_ms;
            partition.other_credit_ms += total - direct_ms - inferred_ms;
            let agent_ms = measure(&agent);
            let alone = agent_ms - shared_extent;
            agent_day.extend(agent);
            out.push(ProjectDay {
                day,
                project_id: *project,
                counted_ms: total,
                seconds: total / 1000,
                direct_seconds: direct_ms / 1000,
                direct_ms,
                inferred_seconds: inferred_ms / 1000,
                inferred_ms,
                with_agent_ms: with_agent,
                with_agent_seconds: with_agent / 1000,
                agent_alone_seconds: alone / 1000,
                agent_alone_ms: has_wall.then_some(alone),
                agent_wall_ms: has_wall.then_some(agent_ms),
                delegated_ms: None,
            });
        }
        let mut clock = activity(human_day, agent_day);
        partition.human_only_ms = clock.human_supported_ms - clock.overlap_ms;
        partition.agent_only_ms = clock.agent_wall_ms - clock.overlap_ms;
        partition.cross_project_only_ms = clock.overlap_ms - partition.same_project_overlap_ms;
        clock.partition = has_wall.then_some(partition);
        clock.credit_by_reason_ms = reasons
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect();
        clocks.push(clock);
    }
    (out, clocks)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SegmentKind {
    /// Counted, with no agent running on the project.
    You,
    /// Counted while your agent was running on the project.
    WithAgent,
    /// Agent runtime with nothing counted. Not counted.
    AgentAlone,
}

#[derive(Serialize, ToSchema)]
pub struct Segment {
    /// Policy reason and classification belong to the original credit.
    /// Uncredited agent runtime has neither.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credit_kind: Option<String>,
    pub project_id: Uuid,
    pub kind: SegmentKind,
    pub start_ms: i64,
    pub end_ms: i64,
    /// Milliseconds of the segment that count: all of it unless only part of an interval does. For agent-alone
    /// segments it is the runtime, none of which counts.
    pub counted_ms: i64,
    /// Policy credit after weighting. Always zero for machine-only segments.
    /// Older servers omit this field. Their counted_ms includes machine runtime.
    #[schema(required = false)]
    pub credited_ms: i64,
}

#[derive(Serialize, ToSchema)]
pub struct Timeline {
    #[schema(required = false)]
    pub basis: ClockBasis,
    #[schema(required = false)]
    pub policy_id: String,
    #[schema(required = false)]
    pub cutoff_ms: i64,
    pub revision: String,
    pub provisional: bool,
    /// Oldest first. Counted segments never overlap; agent-alone segments of different projects can.
    pub segments: Vec<Segment>,
}

/// One project's clipped credit and agent runtime, split into the three kinds, with touching pieces joined.
fn split(counted: &[Span], agent: &[Span]) -> [(SegmentKind, Vec<Span>); 3] {
    let covered = union(counted.iter().copied());
    let mut you = Vec::new();
    let mut with_agent = Vec::new();
    for span in &covered {
        let own = subtract(*span, agent);
        with_agent.extend(subtract(*span, &own));
        you.extend(own);
    }
    let alone = agent.iter().flat_map(|a| subtract(*a, &covered)).collect();
    [
        (SegmentKind::You, you),
        (SegmentKind::WithAgent, with_agent),
        (SegmentKind::AgentAlone, alone),
    ]
}

fn segments_for(wall: Option<AgentWall>, credit: &Credits, window: Span) -> Vec<Segment> {
    let wall = wall.unwrap_or_default();
    let projects: std::collections::BTreeSet<Uuid> =
        credit.keys().chain(wall.keys()).copied().collect();
    let mut out = Vec::new();
    for project in projects {
        let counted: Vec<Span> = credit
            .get(&project)
            .into_iter()
            .flatten()
            .filter_map(|c| c.span.clip(window))
            .collect();
        let spans_of = credit.get(&project).map_or(&[][..], Vec::as_slice);
        let agent = union(
            wall.get(&project)
                .into_iter()
                .flatten()
                .filter_map(|s| s.clip(window)),
        );
        for (kind, spans) in split(&counted, &agent) {
            for s in spans {
                if matches!(kind, SegmentKind::AgentAlone) {
                    out.push(Segment {
                        project_id: project,
                        kind,
                        start_ms: s.start,
                        end_ms: s.end,
                        counted_ms: s.len(),
                        credited_ms: 0,
                        reason: None,
                        credit_kind: None,
                    });
                    continue;
                }
                // Split at a policy reason boundary even if the visual lane
                // continues. Keep the original weight origin for every cut.
                for c in overlapping(spans_of, s, |c| c.span) {
                    if let Some(part) = c.span.clip(s) {
                        let credited_ms = share_ms(c.span, c.weight, part);
                        out.push(Segment {
                            project_id: project,
                            kind,
                            start_ms: part.start,
                            end_ms: part.end,
                            counted_ms: credited_ms,
                            credited_ms,
                            reason: Some(c.reason.clone()),
                            credit_kind: Some(c.kind.clone()),
                        });
                    }
                }
            }
        }
    }
    out.sort_by_key(|s| (s.start_ms, s.kind, s.project_id));
    out
}

fn agent_wall(ledger: &Current) -> Option<AgentWall> {
    let mut wall = BTreeMap::<Uuid, Vec<Span>>::deserialize(&ledger.detail["agent_wall"]).ok()?;
    // Computed ledgers already contain sorted unions. Normalize older records once.
    for spans in wall.values_mut() {
        if spans.iter().any(Span::is_empty) {
            return None;
        }
        if spans.windows(2).any(|w| w[0].end >= w[1].start) {
            *spans = union(std::mem::take(spans));
        }
    }
    Some(wall)
}

async fn credit_in(
    db: &mut sqlx::PgConnection,
    user: Uuid,
    ledger: &Current,
    window: Span,
    project: Option<Uuid>,
) -> Result<Credits> {
    let rows = sqlx::query(
        "SELECT project_id, lower(span) AS a, upper(span) AS b, weight_ppm, kind, reason FROM credit_spans
         WHERE user_id = $1 AND policy_id = $2 AND revision = $3 AND span && int8range($4, $5)
           AND ($6::uuid IS NULL OR project_id = $6) ORDER BY lower(span)",
    )
    .bind(user)
    .bind(&ledger.policy_id)
    .bind(ledger.revision)
    .bind(window.start)
    .bind(window.end)
    .bind(project)
    .fetch_all(db)
    .await?;
    let mut credit = Credits::new();
    for row in &rows {
        credit
            .entry(row.get("project_id"))
            .or_default()
            .push(Credit {
                span: Span::new(row.get("a"), row.get("b")),
                weight: row.get::<i32, _>("weight_ppm") as u32,
                kind: row.get("kind"),
                reason: row.get("reason"),
            });
    }
    Ok(credit)
}

/// One project's days, split the way the dashboard shows them. For the copy a program keeps.
pub(crate) async fn project_rows(
    db: &mut sqlx::PgConnection,
    user: Uuid,
    ledger: &Current,
    project: Uuid,
    days: &[Span],
) -> Result<Vec<ProjectDay>> {
    let (Some(first), Some(last)) = (days.first(), days.last()) else {
        return Ok(Vec::new());
    };
    let credit = credit_in(
        db,
        user,
        ledger,
        Span::new(first.start, last.end),
        Some(project),
    )
    .await?;
    let mut wall = agent_wall(ledger).unwrap_or_default();
    wall.retain(|id, _| *id == project);
    Ok(rows_for(Some(wall), &credit, days).0)
}

async fn is_provisional(db: &mut sqlx::PgConnection, user: Uuid) -> Result<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM dirty_users WHERE user_id = $1)")
            .bind(user)
            .fetch_one(db)
            .await?,
    )
}

#[utoipa::path(get, path = "/api/v1/timeline", tag = "account", params(Edges),
    responses((status = 200, body = Timeline)), security(("session" = [])))]
pub async fn timeline(
    State(state): State<AppState>,
    caller: Caller,
    Query(query): Query<Edges>,
) -> Result<Json<Timeline>> {
    let user = caller.member()?;
    let days = buckets(&query.edges)?;
    let [window] = days[..] else {
        return Err(Problem::bad_request(
            "Give one day: its start and end in milliseconds.",
        ));
    };
    let (mut tx, ledger) = snapshot(&state, user).await?;
    crate::time::check_boundary(&mut *tx, &ledger.policy_id, window).await?;
    let credit = credit_in(&mut tx, user, &ledger, window, None).await?;
    let provisional = is_provisional(&mut tx, user).await?;
    tx.commit().await?;
    let wall = agent_wall(&ledger);
    Ok(Json(Timeline {
        basis: basis(user, &ledger, &days, provisional, wall.is_some()),
        policy_id: ledger.policy_id.clone(),
        cutoff_ms: ledger.input_cutoff_ms,
        revision: format!("rev_{}", ledger.revision),
        provisional,
        segments: segments_for(wall, &credit, window),
    }))
}

fn iso(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

#[derive(Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in=Query)]
pub struct OverviewQuery {
    /// Ordered local day boundaries in epoch milliseconds.
    pub edges: String,
    /// Set false to skip the optional private historical replay. Defaults to true for older clients.
    pub include_delegated: Option<bool>,
}

#[utoipa::path(get, path = "/api/v1/overview", tag = "account", params(OverviewQuery),
    responses((status = 200, body = Overview)), security(("session" = [])))]
pub async fn overview(
    State(state): State<AppState>,
    caller: Caller,
    Query(query): Query<OverviewQuery>,
) -> Result<Json<Overview>> {
    let user = caller.member()?;
    let days = buckets(&query.edges)?;
    let window = Span::new(days[0].start, days[days.len() - 1].end);
    let (mut tx, ledger) = snapshot(&state, user).await?;
    crate::time::check_boundary(&mut *tx, &ledger.policy_id, window).await?;
    let credit = credit_in(&mut tx, user, &ledger, window, None).await?;
    let provisional = is_provisional(&mut tx, user).await?;
    let sources = sqlx::query(
        "SELECT source_id, max(occurred_at_ms) AS last FROM tandem_uncontested_events
         WHERE user_id = $1 AND occurred_at_ms >= $2 AND occurred_at_ms < $3 GROUP BY source_id ORDER BY last DESC",
    )
    .bind(user)
    .bind(window.start)
    .bind(window.end)
    .fetch_all(&mut *tx)
    .await?
    .iter()
    .filter_map(|r| {
        let last = DateTime::from_timestamp_millis(r.get("last"))?;
        Some(Source {
            source_id: r.get("source_id"),
            last_at: iso(last),
        })
    })
    .collect();
    let (first, last): (Option<i64>, Option<i64>) = sqlx::query_as(
        "SELECT least(min(occurred_at_ms), (
             SELECT lower(s.span) FROM credit_chunks c JOIN credit_chunk_spans s
             USING (user_id,policy_id,day,from_revision)
             WHERE c.user_id=$1 AND c.policy_id=$2 AND c.from_revision <= $3
             AND (c.to_revision IS NULL OR c.to_revision > $3)
             ORDER BY c.day,lower(s.span) LIMIT 1
         )), max(occurred_at_ms) FROM tandem_uncontested_events WHERE user_id = $1",
    )
    .bind(user)
    .bind(&ledger.policy_id)
    .bind(ledger.revision)
    .fetch_one(&mut *tx)
    .await?;
    let inputs = if query.include_delegated.unwrap_or(true)
        && matches!(ledger.policy_id.as_str(), "strict-v4" | "strict-v5")
    {
        Some(crate::delegation::load(&mut tx, user, &ledger).await?)
    } else {
        None
    };
    tx.commit().await?;
    let wall = agent_wall(&ledger);
    let basis = basis(user, &ledger, &days, provisional, wall.is_some());
    let (mut rows, activity) = rows_for(wall, &credit, &days);
    if let Some(inputs) = inputs
        && !rows.is_empty()
    {
        let amounts = inputs.amounts(&ledger, &ledger.runs(), &days);
        for row in &mut rows {
            row.delegated_ms = amounts.get(&(row.day, row.project_id)).copied();
        }
    }
    Ok(Json(Overview {
        basis,
        policy_id: ledger.policy_id.clone(),
        revision: format!("rev_{}", ledger.revision),
        as_of: iso(ledger.as_of),
        provisional,
        days: rows,
        activity,
        sources,
        first_activity_at: first.and_then(DateTime::from_timestamp_millis).map(iso),
        last_activity_at: last.and_then(DateTime::from_timestamp_millis).map(iso),
    }))
}

#[cfg(test)]
mod indexed_overlap_tests {
    use super::*;

    use crate::MIGRATOR;

    #[sqlx::test(migrator = "MIGRATOR")]
    async fn publication_and_pruning_between_pointer_and_span_reads(db: sqlx::PgPool) {
        let user = Uuid::new_v4();
        let project = Uuid::new_v4();
        sqlx::query("INSERT INTO users(id,handle) VALUES ($1,'snapshot-test')")
            .bind(user)
            .execute(&db)
            .await
            .unwrap();
        let policy = tandem_engine::Policy::strict_v5();
        let state = AppState::new(
            db.clone(),
            crate::Config::new("https://example.org", policy).unwrap(),
        );
        for revision in [1_i64, 2] {
            sqlx::query("INSERT INTO ledgers(user_id,policy_id,revision,policy_digest,engine_version,content_digest,ledger_digest,cutoff_ms,detail)
                VALUES($1,'strict-v5',$2,'test','test',$3,'test',2000,'{}')")
                .bind(user).bind(revision).bind(vec![0u8;32]).execute(&db).await.unwrap();
        }
        sqlx::query(
            "INSERT INTO current_ledgers(user_id,policy_id,revision) VALUES($1,'strict-v5',1)",
        )
        .bind(user)
        .execute(&db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO credit_chunks(user_id,policy_id,day,from_revision,digest) VALUES($1,'strict-v5',0,1,$2)")
            .bind(user).bind(vec![0u8;32]).execute(&db).await.unwrap();
        sqlx::query("INSERT INTO credit_chunk_spans(user_id,policy_id,day,from_revision,project_id,span,kind,reason,weight_ppm)
            VALUES($1,'strict-v5',0,1,$2,int8range(0,1001),'direct','HUMAN_EDIT',500000)")
            .bind(user).bind(project).execute(&db).await.unwrap();
        let (mut tx, pin) = snapshot(&state, user).await.unwrap();
        assert_eq!(pin.revision, 1);
        let mut publish = db.begin().await.unwrap();
        for sql in [
            "UPDATE current_ledgers SET revision=2 WHERE user_id=$1",
            "DELETE FROM credit_chunks WHERE user_id=$1",
            "DELETE FROM ledgers WHERE user_id=$1 AND revision=1",
        ] {
            sqlx::query(sql)
                .bind(user)
                .execute(&mut *publish)
                .await
                .unwrap();
        }
        publish.commit().await.unwrap();
        let day = Span::new(0, 2000);
        let old = credit_in(&mut tx, user, &pin, day, None).await.unwrap();
        tx.commit().await.unwrap();
        assert_eq!(
            rows_for(agent_wall(&pin), &old, &[day]).0[0].counted_ms,
            500
        );
        let (mut tx, new) = snapshot(&state, user).await.unwrap();
        assert_eq!(new.revision, 2);
        assert!(
            credit_in(&mut tx, user, &new, day, None)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn one_account_clock_survives_parallel_projects_rounding_and_midnight() {
        let a = Uuid::from_u128(1);
        let b = Uuid::from_u128(2);
        let ledger = Current {
            policy_id: "strict-v5".into(),
            policy_digest: String::new(),
            revision: 1,
            estimator_version: String::new(),
            input_digest: None,
            input_cutoff_ms: 0,
            as_of: Utc::now(),
            detail: serde_json::json!({"agent_wall": {
                a.to_string(): [Span::new(8,22), Span::new(4,12)],
                b.to_string(): [Span::new(4,22)],
            }}),
        };
        let credit = Credits::from([(
            a,
            vec![Credit {
                span: Span::new(0, 10),
                weight: 500_000,
                kind: "inferred".into(),
                reason: "BOUNDED_READ".into(),
            }],
        )]);
        let days = [Span::new(-1, 7), Span::new(7, 24), Span::new(24, 30)];
        let (rows, clock) = rows_for(agent_wall(&ledger), &credit, &days);
        assert_eq!(
            clock,
            [
                DayActivity {
                    human_supported_ms: 7,
                    agent_wall_ms: 3,
                    overlap_ms: 3,
                    combined_activity_ms: 7,
                    partition: Some(ClockPartition {
                        credited_ms: 3,
                        inferred_ms: 3,
                        human_only_ms: 4,
                        same_project_overlap_ms: 3,
                        ..Default::default()
                    }),
                    credit_by_reason_ms: BTreeMap::from([("BOUNDED_READ".into(), 3)])
                },
                DayActivity {
                    human_supported_ms: 3,
                    agent_wall_ms: 15,
                    overlap_ms: 3,
                    combined_activity_ms: 15,
                    partition: Some(ClockPartition {
                        credited_ms: 2,
                        inferred_ms: 2,
                        agent_only_ms: 12,
                        same_project_overlap_ms: 3,
                        ..Default::default()
                    }),
                    credit_by_reason_ms: BTreeMap::from([("BOUNDED_READ".into(), 2)])
                },
                DayActivity {
                    partition: Some(ClockPartition::default()),
                    ..Default::default()
                }
            ]
        );
        assert_eq!(rows.iter().map(|r| r.counted_ms).sum::<i64>(), 5);
        assert_eq!(rows.iter().map(|r| r.with_agent_ms).sum::<i64>(), 3);
        let segments = segments_for(agent_wall(&ledger), &credit, Span::new(0, 24));
        assert_eq!(segments.iter().map(|s| s.credited_ms).sum::<i64>(), 5);
        assert!(
            segments.iter().any(|s| s.kind == SegmentKind::AgentAlone
                && s.credited_ms == 0
                && s.counted_ms > 0)
        );
        assert_eq!(
            segments
                .iter()
                .filter(|s| s.kind != SegmentKind::AgentAlone)
                .map(|s| s.counted_ms)
                .sum::<i64>(),
            5
        );
        let mut malformed = ledger;
        for end in [0, -1] {
            malformed.detail["agent_wall"][a.to_string()] =
                serde_json::json!([{"start":0,"end":end}]);
            assert!(agent_wall(&malformed).is_none());
            assert!(
                rows_for(agent_wall(&malformed), &credit, &days).1[0]
                    .partition
                    .is_none()
            );
        }
        assert_eq!(
            activity(vec![Span::new(0, 10)], vec![Span::new(0, 10)]).overlap_ms,
            10
        );
    }

    #[test]
    fn account_clock_matches_a_millisecond_oracle() {
        let mut seed = 31u64;
        for _ in 0..500 {
            let mut lane = || {
                (0..12)
                    .map(|_| {
                        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                        let at = (seed >> 32) as i64 % 100;
                        Span::new(at, at + (seed % 12) as i64)
                    })
                    .collect::<Vec<_>>()
            };
            let (h, a) = (lane(), lane());
            let mut expected = DayActivity::default();
            for ms in 0..112 {
                let human = h.iter().any(|s| s.contains(ms));
                let agent = a.iter().any(|s| s.contains(ms));
                expected.human_supported_ms += i64::from(human);
                expected.agent_wall_ms += i64::from(agent);
                expected.overlap_ms += i64::from(human && agent);
                expected.combined_activity_ms += i64::from(human || agent);
            }
            assert_eq!(activity(h, a), expected);
        }
    }

    #[test]
    fn simultaneous_agent_on_both_projects_has_priority_over_cross_project_only() {
        let a = Uuid::from_u128(1);
        let b = Uuid::from_u128(2);
        let at = |start, end, kind: &str| Credit {
            span: Span::new(start, end),
            weight: 500_000,
            kind: kind.into(),
            reason: "fixture".into(),
        };
        let credit = Credits::from([(
            a,
            vec![at(0, 10, "direct"), at(10, 18, "waiting_allowance")],
        )]);
        let wall = BTreeMap::from([(a, vec![Span::new(3, 6)]), (b, vec![Span::new(2, 18)])]);
        let (projects, clock) = rows_for(Some(wall), &credit, &[Span::new(0, 20)]);
        let c = &clock[0];
        let q = c.partition.as_ref().unwrap();
        assert_eq!(
            (
                c.agent_wall_ms,
                c.overlap_ms,
                c.human_supported_ms,
                c.combined_activity_ms
            ),
            (16, 8, 10, 18)
        );
        assert_eq!((q.credited_ms, q.direct_ms, q.other_credit_ms), (9, 5, 4));
        assert_eq!(
            (
                q.human_only_ms,
                q.agent_only_ms,
                q.same_project_overlap_ms,
                q.cross_project_only_ms
            ),
            (2, 8, 3, 5)
        );
        assert_eq!(
            projects
                .iter()
                .map(|p| p.agent_wall_ms.unwrap())
                .sum::<i64>(),
            19
        );
        let (projects, clock) = rows_for(None, &credit, &[Span::new(0, 20)]);
        assert!(clock[0].partition.is_none() && projects[0].agent_alone_ms.is_none());
        assert!(buckets("-9223372036854775808,9223372036854775807").is_err());
    }

    #[test]
    fn snapshot_identity_binds_the_member_exact_edges_and_immutable_inputs() {
        let mut ledger = Current {
            policy_id: "strict-v5".into(),
            policy_digest: "policy".into(),
            revision: 8,
            estimator_version: "worker".into(),
            input_digest: Some("fixture".into()),
            input_cutoff_ms: 148,
            as_of: Utc::now(),
            detail: serde_json::json!({"metric_definition":"human_productive_time_estimate"}),
        };
        let member = Uuid::from_u128(1);
        let days = [Span::new(1, 99)];
        let id = basis(member, &ledger, &days, false, true)
            .snapshot_id
            .unwrap();
        assert_ne!(
            basis(Uuid::from_u128(2), &ledger, &days, false, true)
                .snapshot_id
                .unwrap(),
            id
        );
        assert_ne!(
            basis(member, &ledger, &[Span::new(1, 98)], false, true)
                .snapshot_id
                .unwrap(),
            id
        );
        assert!(
            basis(member, &ledger, &days, true, true)
                .snapshot_id
                .is_none()
        );
        assert!(
            basis(member, &ledger, &days, false, false)
                .snapshot_id
                .is_none()
        );
        ledger.input_cutoff_ms += 1;
        assert_ne!(
            basis(member, &ledger, &days, false, true)
                .snapshot_id
                .unwrap(),
            id
        );
        ledger.input_digest = None;
        assert!(
            basis(member, &ledger, &days, false, true)
                .snapshot_id
                .is_none()
        );
    }

    #[test]
    fn only_overlapping_union_members_are_visited() {
        let spans: Vec<_> = (0..512).map(|i| Span::new(i * 10, i * 10 + 4)).collect();
        assert_eq!(
            overlapping(&spans, Span::new(1001, 1003), |s| *s),
            &spans[100..101]
        );
        assert!(overlapping(&spans, Span::new(4, 10), |s| *s).is_empty());
        assert!(overlapping(&spans, Span::new(-10, 0), |s| *s).is_empty());
        assert!(overlapping(&spans, Span::new(5120, 5130), |s| *s).is_empty());
    }

    #[test]
    fn indexed_intersection_preserves_weighted_rounding_on_randomized_cases() {
        let mut seed: u64 = 20261225;
        let mut rand = |limit: u64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            ((seed >> 32) % limit) as i64
        };
        for _ in 0..1500 {
            let start = rand(300) - 150;
            let window = Span::new(start, start + rand(250) + 1);
            let agent = union((0..20).filter_map(|_| {
                let at = rand(400) - 200;
                let span = Span::new(at, at + rand(20));
                span.clip(window)
            }));
            for _ in 0..20 {
                let at = rand(400) - 200;
                let whole = Span::new(at, at + rand(70));
                let Some(part) = whole.clip(window) else {
                    continue;
                };
                let weight = rand(1_000_001) as u32;
                let reference: i64 = agent
                    .iter()
                    .filter_map(|a| part.clip(*a))
                    .map(|span| share_ms(whole, weight, span))
                    .sum();
                let candidate: i64 = overlapping(&agent, part, |s| *s)
                    .iter()
                    .filter_map(|a| part.clip(*a))
                    .map(|span| share_ms(whole, weight, span))
                    .sum();
                assert_eq!(reference, candidate);
            }
        }
    }

    #[test]
    #[ignore = "isolated intersection microbenchmark"]
    fn compare_indexed_and_nested_intersections() {
        use std::{hint::black_box, time::Instant};
        let agent: Vec<_> = (0..512)
            .map(|i| Span::new(i * 10 + 2, i * 10 + 6))
            .collect();
        let credit: Vec<_> = (0..512).map(|i| Span::new(i * 10, i * 10 + 8)).collect();
        let mut old = Vec::new();
        let mut new = Vec::new();
        for _ in 0..7 {
            let start = Instant::now();
            let mut sum = 0;
            for _ in 0..100 {
                for span in black_box(&credit) {
                    for a in black_box(&agent) {
                        if let Some(part) = span.clip(*a) {
                            sum += share_ms(*span, 500_000, part);
                        }
                    }
                }
            }
            old.push(start.elapsed().as_nanos());
            assert_eq!(sum, 102_400);

            let start = Instant::now();
            let mut sum = 0;
            for _ in 0..100 {
                for span in black_box(&credit) {
                    for a in overlapping(black_box(&agent), *span, |s| *s) {
                        if let Some(part) = span.clip(*a) {
                            sum += share_ms(*span, 500_000, part);
                        }
                    }
                }
            }
            new.push(start.elapsed().as_nanos());
            assert_eq!(sum, 102_400);
        }
        old.sort_unstable();
        new.sort_unstable();
        println!(
            "512 credit and 512 agent spans, 100 repetitions: nested_median_ns={} indexed_median_ns={}",
            old[3], new[3]
        );
        println!("nested_samples_ns={old:?}; indexed_samples_ns={new:?}");
    }
}
