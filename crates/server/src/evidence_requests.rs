// SPDX-License-Identifier: AGPL-3.0-only
//! Auditor evidence requests (PRD §14.3, addendum §5.3 and §8.1). A program reads one number and a status by
//! default. When it wants more, it asks about a pin it made itself, and the intervals it is shown are chosen by the
//! server from a seed drawn after that pin existed. The commitment to the seed is published when the request is
//! made and the seed itself only comes with the result, so a program cannot pick which stretch of time it is shown
//! and can still prove later that the sample was not swapped.
//!
//! What is beyond a summary (every interval, which devices reported, the ledger's findings) needs the member to
//! approve the request, and an approval runs out. Every read is logged, and a revoked grant or an expired pin stops
//! the read even when it began before the revocation.

use crate::AppState;
use crate::auth::Caller;
use crate::error::{Problem, Result};
use crate::time::{self, Interval};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::Row;
use sqlx::{Postgres, Transaction};
use std::collections::BTreeSet;
use tandem_engine::{Finding, Reason, Span};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

/// How many intervals the random part of a sample holds.
const SAMPLE: usize = 12;
/// How many intervals are read for the reason they look unlike the rest.
const RISK: usize = 3;
/// How long an approval lasts unless the member picks another window.
const APPROVAL_DAYS: i64 = 7;
const MAX_DAYS: i64 = 30;
/// Requests one program may hold open on one pin.
const MAX_PER_PIN: i64 = 20;

const PURPOSES: &[&str] = &["verification", "dispute", "audit"];
const EXTRA: &[&str] = &["devices", "findings", "intervals"];

/// Said with every result, because it is true of every sample.
const NOTE: &str = "A sample shows only the intervals it holds. Sampling can miss problems and says nothing about \
the intervals left out. A risk-selected interval was picked for looking unlike the rest, which is a reason to read \
it, not a finding about you.";

/// The reason codes that mean weaker evidence, so these intervals are read even when chance does not pick them.
const RISK_REASONS: &[&str] = &[
    "LEGACY_HEARTBEAT",
    "TWO_SIDED_BRIDGE",
    "BOUNDED_READ",
    "UNKNOWN_ACTOR",
    "MISSING_FOCUS",
    "CLOCK_CONFLICT",
    "CONFLICTING_EVENT_PAYLOAD",
];

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewEvidenceRequest {
    /// The program's own key, 1 to 200 characters. The same key for the same app and pin gives back the request
    /// that was made first instead of making a second one.
    pub request_key: String,
    /// Why the program is asking: `verification`, `dispute` or `audit`.
    pub purpose: String,
    /// What is asked for beyond the summary and the representative sample: `intervals`, `devices` or `findings`.
    /// Each needs the owner's approval. A request that asks for none is answered as it arrives.
    #[serde(default)]
    pub extra: Vec<String>,
    /// For a dispute requesting only intervals. Inclusive UTC millisecond start within the pin.
    pub interval_from_ms: Option<i64>,
    /// Exclusive UTC millisecond end. Both bounds are required together.
    pub interval_to_ms: Option<i64>,
    /// One positive, fixed direct-credit requirement. Use only with verification and extra ["answer"].
    pub required_direct_ms: Option<i64>,
}

/// The default answer: one number and its status, exactly as pinned.
#[derive(Serialize, ToSchema, Clone)]
pub struct Summary {
    pub total_seconds: Option<i64>,
    /// `supported`, `limited`, `inconsistent` or `unavailable`.
    pub status: String,
    pub revision: String,
    pub policy_id: String,
    pub from: String,
    pub to: String,
    pub as_of: String,
    /// A newer revision of the ledger exists. The pinned figure never changes.
    pub superseded: bool,
}

/// One sampled interval, and why it is in the sample.
#[derive(Serialize, ToSchema, Clone)]
pub struct Sampled {
    #[serde(flatten)]
    pub interval: Interval,
    /// `random` from the seed, `risk` from a reason or finding, or `longest`
    /// to preserve an existing routine sample. Selection alone proves no violation.
    pub selection: String,
    /// What the reason code means, in one sentence.
    pub explanation: String,
}

#[derive(Serialize, ToSchema, Clone)]
pub struct Coverage {
    pub intervals_total: usize,
    /// How the seeded portion was selected. Older requests retain their original rule.
    pub sampling_basis: String,
    /// The intervals handed over, of both kinds.
    pub intervals_sampled: usize,
    pub random: usize,
    pub risk: usize,
    /// Routine longest-interval fallback, only when outside the seeded sample.
    #[schema(required = false)]
    pub longest: usize,
    /// The pinned range's own figure, in seconds. Null when unavailable.
    pub seconds_total: Option<i64>,
    pub seconds_sampled: i64,
    /// Exact sum over the distinct sampled intervals.
    pub credited_ms_sampled: i64,
}

#[derive(Serialize, ToSchema, Clone)]
pub struct DeviceActivity {
    pub device_id: Uuid,
    /// Which sources reported from it. Never what they reported.
    pub sources: Vec<String>,
    pub events: i64,
}

#[derive(Serialize, ToSchema, Clone)]
pub struct FindingView {
    pub reason: String,
    pub explanation: String,
    /// RFC 3339, when the finding covers a stretch of time.
    pub start: Option<String>,
    pub end: Option<String>,
    pub count: u32,
}

/// The evidence that needs the owner's approval. Each part is present only when it was asked for and approved.
#[derive(Serialize, ToSchema, Clone, Default)]
pub struct Details {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub intervals: Option<Vec<Interval>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Reports still retained at read time. An empty list cannot establish historical inactivity.
    pub devices: Option<Vec<DeviceActivity>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub findings: Option<Vec<FindingView>>,
}

#[derive(Serialize, ToSchema)]
pub struct EvidenceRequest {
    pub id: Uuid,
    pub measurement_id: Uuid,
    pub project_id: Uuid,
    pub request_key: String,
    pub purpose: String,
    /// What still needs approval. Empty means the request was answered as it arrived.
    pub extra: Vec<String>,
    /// A scoped dispute releases only this half-open window after owner approval.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interval_from_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interval_to_ms: Option<i64>,
    /// The single question shown to the owner before approval.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub required_direct_ms: Option<i64>,
    /// For an approved answer request only. Either established or unresolved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    /// `ready`, `awaiting_owner`, `denied` or `expired`.
    pub status: String,
    pub created_at: String,
    /// hex sha256(seed), published at request time. The seed itself comes with the result.
    pub seed_commitment: String,
    pub summary: Summary,
    pub note: String,
    /// The app's name. Only the owner's list and the owner's decision reply carry it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<String>,
    /// Until when the extra evidence may be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approved_until: Option<String>,
    /// hex of the seed. Revealed with the result, and it hashes to `seed_commitment`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sample: Option<Vec<Sampled>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coverage: Option<Coverage>,
    /// The pinned revision's evidence summary, in the shape `GET /api/v1/measurements/{id}/evidence` returns.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evidence: Option<time::Evidence>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Details>,
}

#[derive(Serialize, ToSchema)]
pub struct EvidenceRequestPage {
    pub requests: Vec<EvidenceRequest>,
    pub next: Option<Uuid>,
}

#[derive(Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct Page {
    /// Show only requests awaiting your decision on this particular grant.
    pub pending_for: Option<Uuid>,
    /// The `next` of the previous page. Leave out for the newest requests.
    pub before: Option<Uuid>,
    /// 1 to 100. Defaults to 50.
    pub limit: Option<i64>,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct EvidenceDecision {
    /// `approve` or `deny`.
    pub decision: String,
    /// How long an approval lasts, 1 to 30 days. Defaults to 7. A denial ignores it.
    #[serde(default)]
    pub days: Option<i64>,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn iso(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// splitmix64, so one seed and one revision always give one sample.
fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Where interval `index` lands in the order this seed draws. The lowest ranks are sampled.
fn rank(seed: &[u8], index: usize) -> u64 {
    let start: [u8; 8] = seed[..8].try_into().expect("a seed holds 32 bytes");
    mix(u64::from_le_bytes(start)
        .wrapping_add((index as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15)))
}

fn status_of(
    decision: Option<&str>,
    until: Option<DateTime<Utc>>,
    extra: &[String],
) -> &'static str {
    match decision {
        Some("denied") => "denied",
        Some("approved") => match until {
            Some(until) if until > Utc::now() => "ready",
            _ => "expired",
        },
        _ if extra.is_empty() => "ready",
        _ => "awaiting_owner",
    }
}

fn summary_of(response: &Value, superseded: bool) -> Result<Summary> {
    let result: time::TimeResult = serde_json::from_value(response.clone()).map_err(|error| {
        tracing::error!(%error, "stored pin unreadable");
        Problem::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "unavailable",
            "Try again shortly.",
        )
    })?;
    Ok(Summary {
        total_seconds: result.total_seconds,
        status: result.status,
        revision: result.revision,
        policy_id: result.policy_id,
        from: result.from,
        to: result.to,
        as_of: result.as_of,
        superseded,
    })
}

/// The lowest ranks the seed draws.
fn random_sample(seed: &[u8], len: usize) -> BTreeSet<usize> {
    let mut order: Vec<(u64, usize)> = (0..len).map(|i| (rank(seed, i), i)).collect();
    if len > SAMPLE {
        order.select_nth_unstable(SAMPLE);
        order.truncate(SAMPLE);
    }
    order.into_iter().map(|(_, i)| i).collect()
}

// Systematic sampling on cumulative integer credit, without floating
// point or a bias toward producers that split work into many reports.
// A row hit more than once is disclosed only once.
fn sample_time(seed: &[u8], intervals: &[Interval]) -> BTreeSet<usize> {
    let total: u64 = intervals.iter().map(|r| r.credited_ms.max(0) as u64).sum();
    if total == 0 {
        return BTreeSet::new();
    }
    let n = total.min(SAMPLE as u64);
    let offset = (0..)
        .map(|i| rank(seed, i))
        .find(|&x| x >= total.wrapping_neg() % total)
        .unwrap()
        % total;
    let mut selected = BTreeSet::new();
    let (mut end, mut hit) = (0u64, 0u64);
    for (i, row) in intervals.iter().enumerate() {
        end += row.credited_ms.max(0) as u64;
        while hit < n && (offset + hit * total) / n < end {
            selected.insert(i);
            hit += 1;
        }
    }
    selected
}

fn overlaps(finding: &FindingView, interval: &Interval) -> bool {
    let (Some(start), Some(end)) = (finding.start.as_ref(), finding.end.as_ref()) else {
        return false;
    };
    let (Ok(start), Ok(end)) = (start.parse::<DateTime<Utc>>(), end.parse::<DateTime<Utc>>())
    else {
        return false;
    };
    let (Ok(a), Ok(b)) = (
        interval.start.parse::<DateTime<Utc>>(),
        interval.end.parse::<DateTime<Utc>>(),
    ) else {
        return false;
    };
    a.timestamp_millis() < end.timestamp_millis() && b.timestamp_millis() > start.timestamp_millis()
}

/// Only select intervals with a matching reason or finding. The seeded sample
/// already covers routine review when the pin has no such intervals.
fn risk_sample(intervals: &[Interval], findings: &[FindingView]) -> BTreeSet<usize> {
    // Keep the cheap early exit for three immediate matches. Index once
    // after a bounded number of comparisons instead of reparsing both
    // timestamps in every pair of a large disjoint product.
    let mut comparisons = 0;
    let mut index: Option<Vec<Span>> = None;
    let mut out = BTreeSet::new();
    let parse = |s: &str| {
        s.parse::<DateTime<Utc>>()
            .ok()
            .map(|v| v.timestamp_millis())
    };
    for (i, row) in intervals.iter().enumerate() {
        let hit = if RISK_REASONS.contains(&row.reason.as_str()) {
            true
        } else if comparisons < 64 {
            findings.iter().any(|f| {
                comparisons += 1;
                overlaps(f, row)
            })
        } else {
            let spans = index.get_or_insert_with(|| {
                // Prefix maxima answer the original strict inequalities exactly,
                // including findings which round to a single millisecond point.
                let mut entries: Vec<_> = findings
                    .iter()
                    .filter_map(|f| {
                        Some(Span::new(
                            parse(f.start.as_ref()?)?,
                            parse(f.end.as_ref()?)?,
                        ))
                    })
                    .collect();
                entries.sort_unstable_by_key(|s| s.start);
                let mut max_end = i64::MIN;
                for item in &mut entries {
                    max_end = max_end.max(item.end);
                    item.end = max_end;
                }
                entries
            });
            let (Some(a), Some(b)) = (parse(&row.start), parse(&row.end)) else {
                continue;
            };
            let j = spans.partition_point(|s| s.start < b);
            j > 0 && spans[j - 1].end > a
        };
        if hit {
            out.insert(i);
        }
        if out.len() == RISK {
            break;
        }
    }
    out
}

/// Keep the historical sample membership and tie break, including when
/// the largest interval fell outside the seeded draw. Its duration alone
/// carries no adverse signal. A seeded pick keeps its random label.
fn routine_longest(
    intervals: &[Interval],
    random: &BTreeSet<usize>,
    risk: &BTreeSet<usize>,
    precise: bool,
) -> Option<usize> {
    if !risk.is_empty() {
        return None;
    }
    intervals
        .iter()
        .enumerate()
        .max_by_key(|(_, i)| {
            (
                if precise { i.credited_ms } else { i.seconds },
                std::cmp::Reverse(i.project_id),
            )
        })
        .map(|(i, _)| i)
        .filter(|i| !random.contains(i))
}

fn explanation(reason: &str) -> String {
    serde_json::from_value::<Reason>(Value::String(reason.to_owned()))
        .map(|r| r.explain().to_owned())
        .unwrap_or_default()
}

/// Records that a program read evidence, in the transaction that hands it over.
async fn log_read(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    grant: Uuid,
    action: &str,
    project: Uuid,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO access_log (user_id, grant_id, app_name, action, project_id)
         SELECT $1, $2, a.name, $3, $4 FROM grants g JOIN oauth_apps a ON a.id = g.app_id WHERE g.id = $2",
    )
    .bind(user)
    .bind(grant)
    .bind(action)
    .bind(project)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// The request, its grant and its pin, shared-locked until `tx` ends. A revocation or an expiry committed before
/// the lock is taken stops the read; one attempted after it waits for the read to finish and be logged.
async fn locked(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    grant: Option<Uuid>,
    app_read: bool,
) -> Result<sqlx::postgres::PgRow> {
    Ok(sqlx::query(
        "SELECT r.id, r.user_id, r.measurement_id, r.project_id, r.request_key, r.purpose, r.extra, r.required_direct_ms, r.interval_from_ms, r.interval_to_ms, r.seed,
                r.seed_commitment, r.precise_sampling, r.time_sampling, m.supported_direct_ms, r.decision, r.decided_at, r.approved_until, r.created_at,
                m.response, m.policy_id, m.revision, m.from_ms, m.to_ms,
                coalesce(a.name, 'an app') AS app_name,
                coalesce(m.revision < (SELECT revision FROM current_ledgers c
                    WHERE c.user_id = m.user_id AND c.policy_id = m.policy_id), false) AS superseded
         FROM evidence_requests r
         JOIN grants g ON g.id = r.grant_id AND g.revoked_at IS NULL
         JOIN measurements m ON m.id = r.measurement_id AND m.expires_at > now()
         LEFT JOIN oauth_apps a ON a.id = g.app_id
         WHERE r.id = $1 AND ($2::uuid IS NULL OR r.grant_id = $2)
           AND ($3::boolean IS NOT TRUE OR g.project_ids IS NULL OR r.project_id = ANY (g.project_ids))
         FOR SHARE OF r, g, m",
    )
    .bind(id)
    .bind(grant)
    .bind(app_read)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(Problem::not_found)?)
}

/// What the program is told before the result is on the wire: the commitment, and one number.
fn view(row: &sqlx::postgres::PgRow, for_owner: bool) -> Result<EvidenceRequest> {
    let extra: Vec<String> = row.get("extra");
    let decision: Option<String> = row.get("decision");
    let until: Option<DateTime<Utc>> = row.get("approved_until");
    let commitment: Vec<u8> = row.get("seed_commitment");
    let response: Value = row.get("response");
    let mut summary = summary_of(
        &response,
        row.try_get::<Option<bool>, _>("superseded")
            .ok()
            .flatten()
            .unwrap_or(false),
    )?;
    // Older frozen responses formatted timestamps to whole seconds. The pin
    // itself has the exact half-open bounds the app will be able to read.
    let instant = |ms| {
        DateTime::from_timestamp_millis(ms).map(|t| t.to_rfc3339_opts(SecondsFormat::AutoSi, true))
    };
    if let (Some(from), Some(to)) = (instant(row.get("from_ms")), instant(row.get("to_ms"))) {
        summary.from = from;
        summary.to = to;
    }
    let requirement: Option<i64> = row.get("required_direct_ms");
    if requirement.is_some() && !for_owner {
        summary.total_seconds = None;
        summary.status = "unavailable".into();
    }
    Ok(EvidenceRequest {
        required_direct_ms: requirement,
        answer: None,
        status: status_of(decision.as_deref(), until, &extra).to_owned(),
        id: row.get("id"),
        measurement_id: row.get("measurement_id"),
        project_id: row.get("project_id"),
        request_key: row.get("request_key"),
        purpose: row.get("purpose"),
        interval_from_ms: row.get("interval_from_ms"),
        interval_to_ms: row.get("interval_to_ms"),
        extra,
        created_at: iso(row.get::<DateTime<Utc>, _>("created_at")),
        seed_commitment: hex(&commitment),
        summary,
        note: if requirement.is_some() {
            "Only supported, final direct credit counts toward this requirement. Unresolved or declined implies no finding.".to_owned()
        } else if row.get::<Option<i64>, _>("interval_from_ms").is_some() {
            "Only the approved interval window can be shared through this request. Declining says nothing about the work.".to_owned()
        } else {
            NOTE.to_owned()
        },
        app_name: for_owner.then(|| row.get::<String, _>("app_name")),
        decision,
        decided_at: row.get::<Option<DateTime<Utc>>, _>("decided_at").map(iso),
        approved_until: until.map(iso),
        seed: None,
        sample: None,
        coverage: None,
        evidence: None,
        details: None,
    })
}

/// The program asks for targeted evidence on one of its own pins: that project, that range, no wider.
#[utoipa::path(post, path = "/api/v1/measurements/{id}/evidence-requests", tag = "evidence",
    params(("id" = Uuid, Path)), request_body = NewEvidenceRequest,
    responses((status = 201, body = EvidenceRequest),
        (status = 403, description = "The app wasn't given the evidence scope."),
        (status = 404, description = "No pin of yours, or it is gone."),
        (status = 409, description = "That key was used for a different request, or too many are open.")),
    security(("oauth" = ["evidence:read"])))]
pub async fn create_evidence_request(
    State(state): State<AppState>,
    caller: Caller,
    Path(measurement): Path<Uuid>,
    Json(request): Json<NewEvidenceRequest>,
) -> Result<(StatusCode, Json<EvidenceRequest>)> {
    let user = caller.reader("evidence:read")?;
    let grant = caller
        .grant()
        .ok_or_else(|| Problem::forbidden("This is for a program's own pin."))?;
    if !PURPOSES.contains(&request.purpose.as_str()) {
        return Err(Problem::bad_request(format!(
            "`purpose` is one of: {}.",
            PURPOSES.join(", ")
        )));
    }
    if let Some(ms) = request.required_direct_ms {
        if ms <= 0
            || request.purpose != "verification"
            || request.extra != ["answer"]
            || request.interval_from_ms.is_some()
            || request.interval_to_ms.is_some()
        {
            return Err(Problem::bad_request(
                "Ask one positive direct-time requirement with verification and answer alone.",
            ));
        }
    } else if request.extra.len() > EXTRA.len()
        || request.extra.iter().any(|e| !EXTRA.contains(&e.as_str()))
    {
        return Err(Problem::bad_request(format!(
            "`extra` holds up to {} of: {}.",
            EXTRA.len(),
            EXTRA.join(", ")
        )));
    }
    if request.request_key.is_empty() || request.request_key.chars().count() > 200 {
        return Err(Problem::bad_request(
            "`request_key` needs 1 to 200 characters.",
        ));
    }
    let mut extra = request.extra.clone();
    extra.sort();
    extra.dedup();
    // Preserve the original idempotency identity for already-pinned requests.
    let identity = match (request.interval_from_ms, request.interval_to_ms) {
        (None, None) if request.required_direct_ms.is_some() => json!([
            measurement,
            request.purpose,
            extra,
            user,
            request.required_direct_ms
        ]),
        (None, None) => json!([measurement, request.purpose, extra, user]),
        (Some(start), Some(end))
            if start < end && request.purpose == "dispute" && extra == ["intervals"] =>
        {
            json!([measurement, request.purpose, extra, user, start, end])
        }
        _ => {
            return Err(Problem::bad_request(
                "Use both ordered interval bounds with a dispute requesting only intervals.",
            ));
        }
    };
    let digest = Sha256::digest(identity.to_string()).to_vec();

    let mut tx = state.db.begin().await?;
    // The pin is read under a lock this transaction holds to its end, so it cannot expire or lose its grant
    // between the check here and the request being written.
    let pin = sqlx::query(
        "SELECT m.user_id, m.project_id, m.grant_id, m.from_ms, m.to_ms, g.project_ids
         FROM measurements m JOIN grants g ON g.id = m.grant_id
         WHERE m.id = $1 AND m.expires_at > now() AND g.revoked_at IS NULL FOR SHARE OF m, g",
    )
    .bind(measurement)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(pin) = pin else {
        return Err(Problem::not_found());
    };
    let project: Uuid = pin.get("project_id");
    let creator: Option<Uuid> = pin.get("grant_id");
    let allowed: Option<Vec<Uuid>> = pin.get("project_ids");
    if pin.get::<Uuid, _>("user_id") != user
        || creator != Some(grant)
        || !caller.sees(project)
        || allowed.as_ref().is_some_and(|a| !a.contains(&project))
    {
        return Err(Problem::not_found());
    }

    if let Some(required) = request.required_direct_ms {
        if required > pin.get::<i64, _>("to_ms") - pin.get::<i64, _>("from_ms") {
            return Err(Problem::bad_request(
                "The requirement exceeds the pinned period.",
            ));
        }
        // Serialize competing keys, including across duplicate pins of the same period.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(format!("requirement:{grant}:{project}"))
            .execute(&mut *tx)
            .await?;
    }
    if let (Some(start), Some(end)) = (request.interval_from_ms, request.interval_to_ms) {
        if start < pin.get::<i64, _>("from_ms") || end > pin.get::<i64, _>("to_ms") {
            return Err(Problem::bad_request(
                "The requested interval must be within the pinned window.",
            ));
        }
    }
    let id = match pin_or_request(&mut tx, grant, measurement, &request.request_key).await? {
        Some(row) => {
            if row.get::<Vec<u8>, _>("request_digest") != digest {
                return Err(Problem::conflict(
                    "idempotency_mismatch",
                    "That request key was used for a different request.",
                ));
            }
            row.get("id")
        }
        None => {
            if request.required_direct_ms.is_some() {
                let used: bool = sqlx::query_scalar(
                    "SELECT EXISTS (
                   SELECT 1 FROM evidence_requests r JOIN measurements m ON m.id=r.measurement_id
                   WHERE r.grant_id=$1 AND r.project_id=$2 AND r.required_direct_ms IS NOT NULL
                   AND m.expires_at > now() AND m.from_ms < $4 AND m.to_ms > $3)",
                )
                .bind(grant)
                .bind(project)
                .bind(pin.get::<i64, _>("from_ms"))
                .bind(pin.get::<i64, _>("to_ms"))
                .fetch_one(&mut *tx)
                .await?;
                if used {
                    return Err(Problem::conflict(
                        "requirement_already_requested",
                        "This grant already asked about an overlapping period for this project.",
                    ));
                }
            }
            let open: Option<i64> = sqlx::query_scalar(
                "SELECT count(*) FROM evidence_requests
                 WHERE grant_id = $1 AND measurement_id = $2 AND decision IS NULL",
            )
            .bind(grant)
            .bind(measurement)
            .fetch_optional(&mut *tx)
            .await?;
            if open.unwrap_or_default() >= MAX_PER_PIN {
                return Err(Problem::conflict(
                    "request_limit",
                    format!("This pin already has {MAX_PER_PIN} requests waiting for its owner."),
                ));
            }
            let id = Uuid::new_v4();
            // Drawn now, after the pin existed, and hashed before anything is shown.
            let seed: [u8; 32] = rand::random();
            let commitment = Sha256::digest(seed).to_vec();
            let inserted = sqlx::query(
                "INSERT INTO evidence_requests (id, user_id, grant_id, measurement_id, project_id, request_key,
                    request_digest, purpose, extra, seed, seed_commitment, precise_sampling, time_sampling, interval_from_ms, interval_to_ms, required_direct_ms)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, true, $15, $12, $13, $14)
                 ON CONFLICT (grant_id,measurement_id) WHERE interval_from_ms IS NOT NULL DO NOTHING",
            )
            .bind(id)
            .bind(user)
            .bind(grant)
            .bind(measurement)
            .bind(project)
            .bind(&request.request_key)
            .bind(&digest)
            .bind(&request.purpose)
            .bind(&extra)
            .bind(seed.to_vec())
            .bind(commitment)
            .bind(request.interval_from_ms)
            .bind(request.interval_to_ms)
            .bind(request.required_direct_ms)
            .bind(state.config.scoped_review_pilot)
            .execute(&mut *tx)
            .await?;
            if inserted.rows_affected() == 0 {
                return Err(Problem::conflict(
                    "dispute_already_requested",
                    "This pin already has a scoped dispute. Use the original request.",
                ));
            }
            id
        }
    };
    let row = locked(&mut tx, id, Some(grant), true).await?;
    log_read(&mut tx, user, grant, "evidence.request", project).await?;
    let reply = view(&row, false)?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(reply)))
}

async fn pin_or_request(
    tx: &mut Transaction<'_, Postgres>,
    grant: Uuid,
    measurement: Uuid,
    key: &str,
) -> Result<Option<sqlx::postgres::PgRow>> {
    Ok(sqlx::query(
        "SELECT id, request_digest FROM evidence_requests
         WHERE grant_id = $1 AND measurement_id = $2 AND request_key = $3",
    )
    .bind(grant)
    .bind(measurement)
    .bind(key)
    .fetch_optional(&mut **tx)
    .await?)
}

/// The owner's list, newest first: which app asked, about which pin, and what is still waiting.
#[utoipa::path(get, path = "/api/v1/evidence-requests", tag = "account", params(Page),
    responses((status = 200, body = EvidenceRequestPage)), security(("session" = [])))]
pub async fn list_evidence_requests(
    State(state): State<AppState>,
    caller: Caller,
    Query(page): Query<Page>,
) -> Result<Json<EvidenceRequestPage>> {
    let user = caller.member()?;
    let limit = page.limit.unwrap_or(50);
    if !(1..=100).contains(&limit) {
        return Err(Problem::bad_request("limit is 1 to 100."));
    }
    let before: Option<DateTime<Utc>> = match page.before {
        Some(id) => Some(
            sqlx::query_scalar(
                "SELECT created_at FROM evidence_requests WHERE id = $1 AND user_id = $2 AND ($3::uuid IS NULL OR grant_id = $3)",
            )
            .bind(id)
            .bind(user)
            .bind(page.pending_for)
            .fetch_optional(&state.db)
            .await?
            .ok_or_else(Problem::not_found)?,
        ),
        None => None,
    };
    let mut rows = sqlx::query(
        "SELECT r.id, r.measurement_id, r.project_id, r.request_key, r.purpose, r.extra, r.required_direct_ms, r.interval_from_ms, r.interval_to_ms, r.seed_commitment,
                r.decision, r.decided_at, r.approved_until, r.created_at, m.response, m.policy_id, m.from_ms, m.to_ms,
                a.name AS app_name,
                coalesce(m.revision < (SELECT revision FROM current_ledgers c
                    WHERE c.user_id = m.user_id AND c.policy_id = m.policy_id), false) AS superseded
         FROM evidence_requests r
         JOIN grants g ON g.id = r.grant_id AND g.revoked_at IS NULL
         JOIN measurements m ON m.id = r.measurement_id AND m.expires_at > now()
         JOIN oauth_apps a ON a.id = g.app_id
         WHERE r.user_id = $1 AND ($2::timestamptz IS NULL OR (r.created_at, r.id) < ($2, $3::uuid))
           AND ($5::uuid IS NULL OR (r.grant_id = $5 AND r.decision IS NULL AND cardinality(r.extra)>0))
         ORDER BY r.created_at DESC, r.id DESC LIMIT $4",
    )
    .bind(user)
    .bind(before)
    .bind(page.before)
    .bind(limit + 1)
    .bind(page.pending_for)
    .fetch_all(&state.db)
    .await?;
    let more = rows.len() > limit as usize;
    rows.truncate(limit as usize);
    let next = more.then(|| rows.last().expect("a page has a last row").get("id"));
    let requests = rows
        .iter()
        .map(|r| view(r, true))
        .collect::<Result<Vec<_>>>()?;
    Ok(Json(EvidenceRequestPage { requests, next }))
}

/// The owner answers a request. An approval covers the listed evidence only, and it runs out.
#[utoipa::path(post, path = "/api/v1/evidence-requests/{id}/decision", tag = "account",
    params(("id" = Uuid, Path)), request_body = EvidenceDecision,
    responses((status = 200, body = EvidenceRequest),
        (status = 404, description = "Not one of your requests.")),
    security(("session" = [])))]
pub async fn decide_evidence_request(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
    Json(body): Json<EvidenceDecision>,
) -> Result<Json<EvidenceRequest>> {
    let user = caller.member()?;
    if !matches!(body.decision.as_str(), "approve" | "deny") {
        return Err(Problem::bad_request("`decision` is approve or deny."));
    }
    let days = body.days.unwrap_or(APPROVAL_DAYS);
    if !(1..=MAX_DAYS).contains(&days) {
        return Err(Problem::bad_request(format!(
            "`days` is 1 to {MAX_DAYS}. Defaults to {APPROVAL_DAYS}."
        )));
    }
    let mut tx = state.db.begin().await?;
    let existing = locked(&mut tx, id, None, false).await?;
    if existing.get::<Uuid, _>("user_id") != user {
        return Err(Problem::not_found());
    }
    let approved = body.decision == "approve";
    if approved && existing.get::<Vec<String>, _>("extra").is_empty() {
        return Err(Problem::bad_request(
            "This request asks for nothing beyond the summary, which needs no approval.",
        ));
    }
    sqlx::query(
        "UPDATE evidence_requests SET decision = $2, decided_at = now(), approved_until = $3 WHERE id = $1",
    )
    .bind(id)
    .bind(if approved { "approved" } else { "denied" })
    .bind(approved.then(|| Utc::now() + Duration::days(days)))
    .execute(&mut *tx)
    .await?;
    let row = locked(&mut tx, id, None, false).await?;
    let reply = view(&row, true)?;
    tx.commit().await?;
    Ok(Json(reply))
}

/// The program reads its result: the seed, the sample it drew, and whatever the owner approved.
#[utoipa::path(get, path = "/api/v1/evidence-requests/{id}", tag = "evidence", params(("id" = Uuid, Path)),
    responses((status = 200, body = EvidenceRequest),
        (status = 403, description = "The app wasn't given the evidence scope."),
        (status = 404, description = "Not your request, its pin expired, or its grant was revoked.")),
    security(("oauth" = ["evidence:read"])))]
pub async fn read_evidence_request(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
) -> Result<Json<EvidenceRequest>> {
    let user = caller.reader("evidence:read")?;
    let grant = caller
        .grant()
        .ok_or_else(|| Problem::forbidden("This is for the program that made the request."))?;
    let mut tx = state.db.begin().await?;
    let row = locked(&mut tx, id, Some(grant), true).await?;
    let project: Uuid = row.get("project_id");
    let policy_id: String = row.get("policy_id");
    let revision: i64 = row.get("revision");
    let seed: Vec<u8> = row.get("seed");
    let decision: Option<String> = row.get("decision");
    let mut reply = view(&row, false)?;
    if let Some(required) = reply.required_direct_ms {
        if reply.status == "ready" && decision.as_deref() == Some("approved") {
            let frozen: Value = row.get("response");
            let established = if let Some(supported) =
                row.get::<Option<i64>, _>("supported_direct_ms")
            {
                // The proof is computed only once, atomically with this pin.
                // A later incident or deletion cannot change its scope.
                frozen["provisional"] == false
                    && matches!(frozen["status"].as_str(), Some("supported" | "limited"))
                    && frozen["total_milliseconds"]
                        .as_i64()
                        .is_some_and(|n| n >= supported)
                    && supported >= required
            } else if frozen["status"] == "supported"
                && frozen["provisional"] == false
                && frozen["total_seconds"].is_i64()
                && frozen["total_milliseconds"]
                    .as_i64()
                    .is_some_and(|n| n >= required)
            {
                let ledger = time::read_ledger(&mut *tx, user, &policy_id, Some(revision)).await?;
                let window = Span::new(row.get("from_ms"), row.get("to_ms"));
                let credit = time::credit(&mut tx, user, &ledger, Some(&[project]), window).await?;
                credit.get("direct").is_some_and(|ms| *ms >= required)
            } else {
                false
            };
            reply.answer = Some(
                if established {
                    "established"
                } else {
                    "unresolved"
                }
                .into(),
            );
        }
    } else if let (Some(start), Some(end)) = (reply.interval_from_ms, reply.interval_to_ms) {
        // No seed, sample, findings or evidence across the rest of the pin.
        if reply.status == "ready" && decision.as_deref() == Some("approved") {
            let ledger = time::read_ledger(&mut *tx, user, &policy_id, Some(revision)).await?;
            let intervals = time::intervals(
                &mut *tx,
                user,
                &ledger,
                Some(project),
                Span::new(start, end),
                true,
            )
            .await?;
            reply.details = Some(Details {
                intervals: Some(intervals),
                ..Details::default()
            });
        }
    } else if decision.as_deref() != Some("denied") {
        reply.seed = Some(hex(&seed));
        let window = Span::new(row.get("from_ms"), row.get("to_ms"));
        let ledger = time::read_ledger(&mut *tx, user, &policy_id, Some(revision)).await?;
        let precise = row.get("precise_sampling");
        let intervals =
            time::intervals(&mut *tx, user, &ledger, Some(project), window, precise).await?;
        let found = findings(&ledger, project, window, precise);
        let by_time: bool = row.get("time_sampling");
        let random = if by_time {
            sample_time(&seed, &intervals)
        } else {
            random_sample(&seed, intervals.len())
        };
        let risk = risk_sample(&intervals, &found);
        let longest = routine_longest(&intervals, &random, &risk, precise);
        let sampled: Vec<Sampled> = intervals
            .iter()
            .enumerate()
            .filter(|(i, _)| random.contains(i) || risk.contains(i) || longest == Some(*i))
            .map(|(i, interval)| Sampled {
                selection: if risk.contains(&i) {
                    "risk"
                } else if longest == Some(i) {
                    "longest"
                } else {
                    "random"
                }
                .to_owned(),
                explanation: explanation(&interval.reason),
                interval: interval.clone(),
            })
            .collect();
        let credited_ms_sampled: i64 = sampled.iter().map(|s| s.interval.credited_ms).sum();
        reply.coverage = Some(Coverage {
            intervals_total: intervals.len(),
            sampling_basis: if by_time { "credited_ms_v1" } else { "rows_v1" }.into(),
            intervals_sampled: sampled.len(),
            random: sampled.iter().filter(|s| s.selection == "random").count(),
            risk: sampled.iter().filter(|s| s.selection == "risk").count(),
            longest: usize::from(longest.is_some()),
            seconds_total: reply.summary.total_seconds,
            seconds_sampled: credited_ms_sampled / 1000,
            credited_ms_sampled,
        });
        reply.sample = Some(sampled);
        reply.evidence = Some(time::evidence_for(&mut tx, user, &ledger, project, window).await?);
        if reply.status == "ready" && !reply.extra.is_empty() {
            let mut details = Details::default();
            for want in &reply.extra {
                match want.as_str() {
                    "intervals" => details.intervals = Some(intervals.clone()),
                    "devices" => {
                        details.devices = Some(devices(&mut tx, user, project, window).await?)
                    }
                    "findings" => details.findings = Some(found.clone()),
                    _ => {}
                }
            }
            reply.details = Some(details);
        }
    }
    // Written while the locks are held, so an allowed read is in the member's log by the time the program has the
    // answer.
    log_read(&mut tx, user, grant, "evidence.read", project).await?;
    tx.commit().await?;
    Ok(Json(reply))
}

/// The findings of the pinned revision that reach into the pinned range. Reason codes and spans, never content.
fn findings(
    ledger: &time::Current,
    project: Uuid,
    window: Span,
    precise: bool,
) -> Vec<FindingView> {
    let all: Vec<Finding> =
        serde_json::from_value(ledger.detail["findings"].clone()).unwrap_or_default();
    all.into_iter()
        .filter(|f| f.project == Some(project))
        .filter_map(|f| {
            let span = f.span.and_then(|s| s.clip(window))?;
            Some(FindingView {
                reason: f.reason.code().to_owned(),
                explanation: f.reason.explain().to_owned(),
                start: Some(time::interval_time(span.start, precise)),
                end: Some(time::interval_time(span.end, precise)),
                count: f.count,
            })
        })
        .collect()
}

/// Which devices reported in the range. Empty once retention removes the raw events, which is why it is approved
/// evidence and not part of the summary.
async fn devices(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    project: Uuid,
    window: Span,
) -> Result<Vec<DeviceActivity>> {
    let rows = sqlx::query(
        "SELECT device_id, count(*) AS events, array_agg(DISTINCT source_id) AS sources
         FROM tandem_uncontested_events WHERE user_id = $1 AND project_id = $2 AND occurred_at_ms >= $3 AND occurred_at_ms < $4
         GROUP BY device_id ORDER BY device_id",
    )
    .bind(user)
    .bind(project)
    .bind(window.start)
    .bind(window.end)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows
        .iter()
        .map(|r| DeviceActivity {
            device_id: r.get("device_id"),
            sources: r.get("sources"),
            events: r.get("events"),
        })
        .collect())
}

#[cfg(test)]
mod review_sampling_tests {
    use super::*;

    fn interval(index: usize, questioned: bool) -> Interval {
        Interval {
            project_id: Uuid::nil(),
            start: "2026-10-01T00:00:00Z".into(),
            end: "2026-10-01T00:01:00Z".into(),
            kind: "direct".into(),
            reason: (if questioned { "UNKNOWN_ACTOR" } else { "EDIT" }).into(),
            seconds: index as i64 % 4,
            credited_ms: (index as i64 % 4) * 1000,
            weight_ppm: 1_000_000,
        }
    }

    #[test]
    fn indexed_selection_keeps_point_findings_and_disclosure_order() {
        let rows = vec![interval(1, false); 80];
        let mut findings = vec![
            FindingView {
                reason: "test".into(),
                explanation: String::new(),
                start: None,
                end: None,
                count: 1
            };
            64
        ];
        let point = Some("2026-10-01T00:00:15Z".to_string());
        findings.push(FindingView {
            start: point.clone(),
            end: point,
            ..findings[0].clone()
        });
        let expected = rows
            .iter()
            .enumerate()
            .filter(|(_, r)| findings.iter().any(|f| overlaps(f, r)))
            .take(RISK)
            .map(|(i, _)| i)
            .collect::<BTreeSet<_>>();
        assert_eq!(risk_sample(&rows, &findings), expected);
        assert_eq!(expected.len(), RISK);
    }

    #[test]
    fn equal_mass_is_not_biased_by_row_count() {
        let mut rows = vec![interval(1, false); 61];
        rows[0].credited_ms = 60_000;
        for n in 0..100u8 {
            let picked = sample_time(&[n; 32], &rows);
            assert!(picked.contains(&0));
            assert_eq!(picked.len(), 7);
        }
        assert!(sample_time(&[1; 32], &[interval(0, false)]).is_empty());
    }
    #[test]
    fn routine_fallback_keeps_membership_but_never_supplies_a_risk_label() {
        let rows: Vec<_> = (0..16).map(|i| interval(i, false)).collect();
        let risk = risk_sample(&rows, &[]);
        assert!(risk.is_empty());
        assert_eq!(
            routine_longest(&rows, &(0..12).collect(), &risk, false),
            Some(15)
        );
        assert_eq!(
            routine_longest(&rows, &(4..16).collect(), &risk, false),
            None
        );
        assert_eq!(
            routine_longest(&rows, &BTreeSet::new(), &BTreeSet::from([1]), false),
            None
        );
    }

    #[test]
    fn exact_selection_preserves_older_subsecond_ties() {
        let mut rows = [interval(0, false), interval(0, false)];
        rows[0].credited_ms = 975;
        rows[1].credited_ms = 250;
        let empty = BTreeSet::new();
        assert_eq!(routine_longest(&rows, &empty, &empty, false), Some(1));
        assert_eq!(routine_longest(&rows, &empty, &empty, true), Some(0));
        assert_eq!(time::interval_time(975, true), "1970-01-01T00:00:00.975Z");
        assert_eq!(time::interval_time(975, false), "1970-01-01T00:00:00Z");
    }

    #[test]
    fn partial_selection_keeps_the_same_seeded_sample() {
        for n in [0, 1, SAMPLE, SAMPLE + 1, 5_000] {
            let mut order = (0..n).map(|i| (rank(&[42; 32], i), i)).collect::<Vec<_>>();
            order.sort_unstable();
            let expected = order.into_iter().take(SAMPLE).map(|(_, i)| i).collect();
            assert_eq!(random_sample(&[42; 32], n), expected);
        }
    }

    #[test]
    fn selected_review_indices_match_full_scan_including_ties_and_no_match() {
        for mask in 0..256_u16 {
            let intervals: Vec<_> = (0..8)
                .map(|i| interval(i, mask & (1_u16 << i) != 0))
                .collect();
            let expected: BTreeSet<_> = (0..8)
                .filter(|i| mask & (1_u16 << *i) != 0)
                .take(3)
                .collect();
            assert_eq!(risk_sample(&intervals, &[]), expected);
        }
        assert!(risk_sample(&[], &[]).is_empty());
    }
}
