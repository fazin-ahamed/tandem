// SPDX-License-Identifier: AGPL-3.0-only
//! The shadow weighted ledger (PRD v4 7.1 to 7.3, 13.2, 13.3; acceptance M22, M34, M36, M42).
//!
//! One reconciliation pass already computes the published strict ledger. This module runs a second ledger beside
//! it, under an owner-only policy, from the feature segments, the evidence graph and a frozen inference release.
//! Its output reaches only the `shadow_*`, `weighted_credit_spans`, `daily_weighted_totals` and `objective_*`
//! tables, and only its owner can read it (7.1, M47). A failure here never delays or fails the published
//! ledger: [`record`] is called after it and its error is dropped (13.3).
//!
//! ## What decides the numbers today
//!
//! Only one inference release exists in this repository: [`tandem_inference::BaselineModel`], the approved
//! fallback. No model has been trained on a real builder's data and no signed release pointer exists, so
//! [`select_release`] returns the baseline for every pass and `fallback_used` is true in every stored revision.
//! Under the baseline's strict table the shadow figure equals the published one *by construction* for the same
//! events. That is a property of the fallback, not evidence that a learned model would agree: the mechanism is
//! real and the learning is absent.
//!
//! ## Order independence
//!
//! Determinism comes from three places, each pinned by a test: [`tandem_features::segment_finalized`] sorts
//! observations into canonical order before it cuts, [`tandem_engine::allocate`] sorts claims and folds exact
//! duplicates, and [`tandem_engine::WeightedLedger`] orders and folds its spans. Nothing here reads a clock or
//! iterates a hash map, so one event set at one cutoff gives the same spans and the same content digest however
//! the events arrived (M34).

use crate::AppState;
use axum::Json;
use axum::extract::{Query, State};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Postgres, Row, Transaction};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use tandem_engine::weighted::{
    Allocation, EstimateSegment, HardGate, LaneMass, LanePolicy, WeightedLedger, WeightedSpan,
    WeightedTotals,
};
use tandem_engine::{DAY_MS, Reason, Span, allocate};
use tandem_events::Event;
use tandem_features::{Boundary, Graph, GraphOptions, ObsKind, SegmentOptions, Trace};
use tandem_inference::segment::{
    FeatureSchema, FeatureValue, MAX_SEGMENT_MS, MissingReason, SourceCoverage,
};
use tandem_inference::{
    BaselineModel, Coverage, EstimateStatus, Estimator, EstimatorConfig, Feature, HardGates,
    InferenceModel, PolicyMode, ReleaseId, SegmentInput, SourceKind,
};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

/// The owner-only shadow policy. It is deliberately not `strict-v1`, and `Config::new` refuses a shadow policy
/// as the published one, so a misconfiguration cannot make it the canonical figure (7.1).
pub const POLICY_ID: &str = "learned-human-v1";

/// The metric name a shadow figure carries. Not `human_directed_development_time_estimate`, which 7.1 reserves
/// for a delegation policy an organizer approved, and not the published definition's own name: an experimental
/// figure has to be recognizable as one wherever it appears.
pub const METRIC_DEFINITION: &str = "experimental_learned_human_time_estimate";

/// The release id the approved fallback decides under, recorded on every shadow revision today. Pinned as a
/// constant rather than recomputed so that a change to the baseline's decision table or feature schema lands as
/// a different release id instead of shifting every shadow figure quietly.
pub const BASELINE_RELEASE: &str =
    "d73d448c46eb0e24bbe2c64b64222c36e2f0a06f4085868519d57aa56c97d8ed";

/// Why the fallback decided instead of a model, from a closed vocabulary. This becomes the `fallback_reason`
/// column, and it is the only place a shadow reader learns that no model ran (M42).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FallbackReason {
    /// No signed release pointer exists yet. This is the state of the repository today.
    NoRelease,
    /// A pointer exists but one of the five release parts is missing, so it cannot decide anything.
    IncompleteRelease,
    /// The model does not belong to the pinned release, or was built against another feature schema.
    IncompatibleSchema,
    /// The model was reachable but never answered for this pass.
    ModelError,
}

impl FallbackReason {
    pub fn as_str(self) -> &'static str {
        match self {
            FallbackReason::NoRelease => "no_release",
            FallbackReason::IncompleteRelease => "incomplete_release",
            FallbackReason::IncompatibleSchema => "incompatible_schema",
            FallbackReason::ModelError => "model_error",
        }
    }
}

/// What a later stream hands back from the signed release registry: enough to decide compatibility without
/// loading artifact bytes, which stay the signing stream's business.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinnedRelease {
    /// The release the manifest names, all five parts.
    pub release: ReleaseId,
    /// The release the loaded model itself claims. A disagreement means the model was not the frozen one.
    pub model_release: ReleaseId,
    /// The feature schema version the model was trained against.
    pub feature_schema_version: u32,
    /// Whether a model runtime answered for this pass at all.
    pub model_present: bool,
    /// Whether the model produced usable masses rather than failing or being rejected.
    pub model_answered: bool,
}

/// Where a signed release pointer will come from. It answers `None` because no model has been trained on real
/// builder data, signed and approved, and because the `model_releases` registry belongs to the research signing
/// stream rather than to this one.
///
/// Everything downstream already handles `Some`: fill in this one function and a shadow pass starts recording a
/// real release with `fallback_used = false`. Nothing else changes, and no published figure is affected.
pub fn signed_release(_state: &AppState, _user: Uuid) -> Option<PinnedRelease> {
    None
}

/// Which release decides one pass, and why the fallback decides when it does (7.4, M42). Each refusal is
/// explicit: an incomplete, mis-pinned or schema-mismatched release changes no number, only the status.
pub fn select_release(
    pinned: Option<&PinnedRelease>,
    baseline: &ReleaseId,
    schema: &FeatureSchema,
) -> (ReleaseId, Option<FallbackReason>) {
    let Some(release) = pinned else {
        return (*baseline, Some(FallbackReason::NoRelease));
    };
    if !release.release.is_complete() {
        return (*baseline, Some(FallbackReason::IncompleteRelease));
    }
    if release.model_release != release.release || release.feature_schema_version != schema.version
    {
        return (*baseline, Some(FallbackReason::IncompatibleSchema));
    }
    if !release.model_present || !release.model_answered {
        return (*baseline, Some(FallbackReason::ModelError));
    }
    (release.release, None)
}

/// One weighted span as it is stored, ready to rebuild a [`WeightedLedger`] from.
#[derive(Clone, Debug, PartialEq, Eq, sqlx::FromRow)]
pub struct StoredSpan {
    pub project: Uuid,
    pub start_ms: i64,
    pub end_ms: i64,
    pub weight_ppm: i32,
    pub human_ppm: i32,
    pub delegated_ppm: i32,
    pub reason: String,
    pub release_digest: Option<String>,
}

/// Rebuilds the ledger from its stored rows, so a range read takes credit from the same prefix integral the
/// totals came from rather than from a second arithmetic. The engine revalidates weights, lanes and
/// disjointness here, which makes a corrupt row an error instead of a wrong figure.
pub fn ledger_from_rows(
    user: Uuid,
    cutoff_ms: i64,
    rows: Vec<StoredSpan>,
) -> anyhow::Result<WeightedLedger> {
    let mut spans = Vec::with_capacity(rows.len());
    for row in rows {
        let reason: Reason = serde_json::from_value(serde_json::Value::String(row.reason))
            .map_err(|e| anyhow::anyhow!("stored reason rejected: {e}"))?;
        let weight = u32::try_from(row.weight_ppm)
            .map_err(|_| anyhow::anyhow!("stored weight_ppm is negative"))?;
        let human = u32::try_from(row.human_ppm)
            .map_err(|_| anyhow::anyhow!("stored human_ppm is negative"))?;
        let delegated = u32::try_from(row.delegated_ppm)
            .map_err(|_| anyhow::anyhow!("stored delegated_ppm is negative"))?;
        let lane = if human + delegated == weight {
            if delegated == 0 {
                LaneMass::Human
            } else if human == 0 {
                LaneMass::Delegated
            } else {
                LaneMass::Split {
                    human_ppm: human,
                    delegated_ppm: delegated,
                }
            }
        } else {
            // The column CHECK ties the three together, so a disagreement means a hand-edited row.
            return Err(anyhow::anyhow!(
                "stored lanes do not add up to the segment weight"
            ));
        };
        let span = WeightedSpan::new(row.start_ms, row.end_ms, row.project, weight, lane, reason)?
            .with_release(row.release_digest)?;
        spans.push(span);
    }
    Ok(WeightedLedger::new(user, cutoff_ms, spans)?)
}

/// What one shadow pass produced, before any of it is stored.
pub struct Shadow {
    /// The owner-only ledger's weighted spans, in canonical order.
    pub ledger: WeightedLedger,
    /// The release that decided, recorded on the revision row and on every span.
    pub release: ReleaseId,
    pub release_digest: String,
    pub fallback_used: bool,
    pub fallback_reason: Option<FallbackReason>,
    /// The estimate status of the pass as a whole, from the inference crate's vocabulary.
    pub status: &'static str,
    /// Instants two projects claimed at once, or that a gate contradicted. Kept because it is what makes the
    /// status `conflicting` rather than a silent shortfall.
    pub conflicts: usize,
}

impl Shadow {
    /// The range every span falls inside, which is what a total is read over.
    pub fn window(&self) -> Option<Span> {
        let first = self.ledger.spans.first()?;
        let last = self.ledger.spans.last()?;
        let start = first.start_ms.min(last.start_ms);
        Some(Span::new(start, self.ledger.cutoff_ms.max(start + 1)))
    }

    /// Exact totals over the whole pass, taken from the prefix integral rather than from any day table.
    pub fn totals(&self) -> WeightedTotals {
        match self.window() {
            Some(window) => self.ledger.totals(None, window),
            None => WeightedTotals::default(),
        }
    }

    /// The spans, in the shapes the table stores. The two lane parts always add up to `weight_ppm`, which the
    /// schema also enforces.
    pub fn spans(&self) -> Vec<StoredSpan> {
        self.ledger
            .spans
            .iter()
            .map(|span| {
                let (human_ppm, delegated_ppm) = match span.lane {
                    LaneMass::Human => (span.weight_ppm, 0),
                    LaneMass::Delegated => (0, span.weight_ppm),
                    LaneMass::Split {
                        human_ppm,
                        delegated_ppm,
                    } => (human_ppm, delegated_ppm),
                };
                StoredSpan {
                    project: span.project,
                    start_ms: span.start_ms,
                    end_ms: span.end_ms,
                    weight_ppm: span.weight_ppm as i32,
                    human_ppm: human_ppm as i32,
                    delegated_ppm: delegated_ppm as i32,
                    reason: span.reason.code().to_owned(),
                    release_digest: span.release_digest.clone(),
                }
            })
            .collect()
    }

    /// The UTC days this pass touches, from the spans themselves rather than a generated series, so a member
    /// with one old carried-forward stretch does not walk decades of empty days.
    fn days(&self) -> BTreeSet<i64> {
        self.ledger
            .spans
            .iter()
            .flat_map(|span| {
                let first = span.start_ms.div_euclid(DAY_MS);
                let last = (span.end_ms - 1).div_euclid(DAY_MS);
                (first..=last).map(|day| day * DAY_MS)
            })
            .collect()
    }

    /// Exact milliseconds per UTC day and project, clipped at midnights from the same integral. A day is never a
    /// separate rounding decision: the days of a span add back to that span's total exactly.
    pub fn daily(&self) -> Vec<ShadowDay> {
        let mut out: Vec<ShadowDay> = Vec::new();
        for day in self.days() {
            let window = Span::new(day, day + DAY_MS);
            let mut by_project: BTreeMap<Uuid, WeightedTotals> = BTreeMap::new();
            for span in &self.ledger.spans {
                if span.end_ms <= day || span.start_ms >= day + DAY_MS {
                    continue;
                }
                let part = span.credit(window);
                let entry = by_project.entry(span.project).or_default();
                entry.credit_ms += part.credit_ms;
                entry.human_ms += part.human_ms;
                entry.delegated_ms += part.delegated_ms;
                entry.owned_ms += part.owned_ms;
            }
            for (project, totals) in by_project {
                if totals == WeightedTotals::default() {
                    continue;
                }
                out.push(ShadowDay {
                    day,
                    project,
                    total_ms: totals.credit_ms,
                    human_ms: totals.human_ms,
                    delegated_ms: totals.delegated_ms,
                    owned_ms: totals.owned_ms,
                });
            }
        }
        out
    }
}

/// One day's exact milliseconds for one project.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShadowDay {
    pub day: i64,
    pub project: Uuid,
    pub total_ms: i64,
    pub human_ms: i64,
    pub delegated_ms: i64,
    pub owned_ms: i64,
}

/// The graph a pass clustered, reduced to bounded counts. The digest is the crate's own, over nodes, edges and
/// objectives, so a replay is recognizable without rewriting rows.
pub struct ShadowGraph {
    pub revision: i64,
    pub horizon_ms: i64,
    pub cutoff_ms: i64,
    pub digest: Vec<u8>,
    pub node_count: i64,
    pub objective_count: i64,
    /// Coarse confidence in per mille, the mean of the edges' own scores rather than a new number.
    pub confidence_pm: i64,
    pub edges: Vec<ShadowEdge>,
}

/// One scored link. The node ids are event ids, which are opaque already, so no content reaches the row.
pub struct ShadowEdge {
    pub from: Uuid,
    pub to: Uuid,
    pub basis: String,
    pub hard: bool,
    pub score_pm: i64,
    pub proximity_pm: i64,
    pub groups: i64,
    pub confidence_pm: i64,
}

/// Everything one shadow pass produces: the ledger, the release that decided it, and the graph it clustered.
pub struct ShadowPass {
    pub shadow: Shadow,
    pub graph: ShadowGraph,
}

impl ShadowPass {
    /// sha256 over everything a reader of this revision would see, so an identical replay is recognized without
    /// minting a revision. Deliberately excludes the clock and the input digest: those say when and why a pass
    /// ran, not what it says about the person's time.
    pub fn content_digest(&self) -> Vec<u8> {
        use sha2::{Digest, Sha256};
        let spans: Vec<serde_json::Value> = self
            .shadow
            .spans()
            .iter()
            .map(|s| {
                serde_json::json!([
                    s.project.to_string(),
                    s.start_ms,
                    s.end_ms,
                    s.weight_ppm,
                    s.human_ppm,
                    s.delegated_ppm,
                    s.reason,
                    s.release_digest,
                ])
            })
            .collect();
        let days: Vec<serde_json::Value> = self
            .shadow
            .daily()
            .iter()
            .map(|d| {
                serde_json::json!([
                    d.day,
                    d.project.to_string(),
                    d.total_ms,
                    d.human_ms,
                    d.delegated_ms,
                    d.owned_ms,
                ])
            })
            .collect();
        let edges: Vec<serde_json::Value> = self
            .graph
            .edges
            .iter()
            .map(|e| {
                serde_json::json!([
                    e.from.to_string(),
                    e.to.to_string(),
                    e.basis,
                    e.hard,
                    e.score_pm,
                    e.proximity_pm,
                    e.groups,
                ])
            })
            .collect();
        let totals = self.shadow.totals();
        let value = serde_json::json!({
            "release": self.shadow.release_digest,
            "fallback": self.shadow.fallback_reason.map(FallbackReason::as_str),
            "status": self.shadow.status,
            "spans": spans,
            "days": days,
            "totals": [totals.credit_ms, totals.human_ms, totals.delegated_ms, totals.owned_ms],
            "graph": [self.graph.revision, self.graph.digest, edges],
        });
        Sha256::digest(value.to_string().as_bytes()).to_vec()
    }
}

/// Computes the shadow weighted ledger for one member at one cutoff: features, graph, estimate, allocate.
///
/// `pinned` is what [`signed_release`] found. The published ledger is not read here at all, which is what keeps a
/// shadow figure from inheriting the published one's numbers (7.1).
pub fn compute(
    user: Uuid,
    events: &[Event],
    cutoff: i64,
    pinned: Option<&PinnedRelease>,
) -> anyhow::Result<ShadowPass> {
    let trace = Trace::new(events);
    let segments = tandem_features::segment_finalized(&trace, &SegmentOptions::default());
    let graph = tandem_features::build_graph(&trace, &GraphOptions::default(), None);
    let baseline = BaselineModel::strict();
    let schema = baseline.schema().clone();
    let (release, fallback_reason) = select_release(pinned, baseline.release(), &schema);
    let estimator = Estimator::fallback_only(
        &baseline,
        EstimatorConfig {
            // The shadow policy credits human time only, like strict-v1. A delegation-inclusive shadow figure
            // is a different policy id, approved separately (7.1).
            policy: PolicyMode::Strict,
            ..EstimatorConfig::default()
        },
    );
    let release_hex = release.fingerprint().to_string();

    let mut estimates: Vec<EstimateSegment> = Vec::new();
    let mut limited = false;
    for segment in &segments {
        // No one project means no owner, and 7.2 gives unowned time to nobody. A segment longer than the
        // crate's own limit is refused rather than shortened, because inventing a shorter stretch of observed
        // work is exactly the minting this pass must not do.
        let Some(input) = segment_input(segment, cutoff) else {
            limited = true;
            continue;
        };
        let estimate = estimator.estimate(&input);
        if estimate.status != EstimateStatus::Supported {
            limited = true;
        }
        estimates.push(EstimateSegment {
            start_ms: estimate.start_ms,
            end_ms: estimate.end_ms,
            project: estimate.project,
            eligible_human_ppm: estimate.eligible_human_ppm,
            eligible_delegated_ppm: estimate.eligible_delegated_ppm,
            unknown_ppm: estimate.unknown_ppm,
            reason: reason_of(segment),
        });
    }

    let gates = absence_gates(&trace, cutoff);
    // One release for the whole ledger, attached before allocation so 6.5's "two releases in one ledger" is
    // impossible by construction rather than by convention.
    let Allocation {
        ledger, conflicts, ..
    } = allocate(
        user,
        cutoff,
        LanePolicy::Strict,
        Some(release_hex.as_str()),
        &estimates,
        &gates,
    )?;
    let mut ledger = ledger;
    for span in &mut ledger.spans {
        span.release_digest = Some(release_hex.clone());
    }

    let status = if ledger.spans.is_empty() {
        "unavailable"
    } else if conflicts.iter().any(|c| c.kind.blocks_credit()) {
        "conflicting"
    } else if limited || fallback_reason.is_some() {
        "limited"
    } else {
        "supported"
    };

    Ok(ShadowPass {
        graph: shadow_graph(&graph, cutoff),
        shadow: Shadow {
            conflicts: conflicts.iter().filter(|c| c.kind.blocks_credit()).count(),
            status,
            release_digest: release_hex,
            ledger,
            release,
            fallback_used: fallback_reason.is_some(),
            fallback_reason,
        },
    })
}

/// Turns one feature segment into the inference crate's input. `None` is a reason the pass records, never a
/// guess it makes: the segment must name exactly one project and fit one estimate.
fn segment_input(segment: &tandem_features::Segment, cutoff: i64) -> Option<SegmentInput> {
    let [project] = segment.projects.as_slice() else {
        return None;
    };
    let end_ms = segment.end_ms.min(cutoff);
    if end_ms <= segment.start_ms || end_ms - segment.start_ms > MAX_SEGMENT_MS {
        return None;
    }
    let features = &segment.span;
    let span = end_ms - segment.start_ms;
    let sources: Vec<SourceKind> = features
        .coverage
        .iter()
        .filter_map(|c| source_kind(c.source.as_str()))
        .collect();
    let coverage = Coverage::from_milliseconds(
        i64::try_from(features.active_ms).unwrap_or(i64::MAX),
        span,
        SourceCoverage::from_kinds(sources),
        // `gaps` is capped by the crate's own list; a u16 is what the estimator reports.
        u16::try_from(features.gaps.len()).unwrap_or(u16::MAX),
    );
    let gates = HardGates {
        // A presence gap with no human signal is a known absence inside this segment. The lock and suspend
        // intervals themselves are global gates, added in [`absence_gates`].
        known_absent: features.human_ms == 0
            && features
                .gaps
                .iter()
                .any(|gap| matches!(gap, tandem_features::Gap::Presence)),
        remote_activity_linked: false,
        // The allocator resolves two projects claiming one instant, and reports it when it cannot. Zeroing
        // both here would hide the conflict instead of showing it.
        other_project_active: false,
        unobserved_gap: features.gaps.iter().any(|gap| {
            matches!(
                gap,
                tandem_features::Gap::Artifact | tandem_features::Gap::Tail
            )
        }),
    };
    let mut input = SegmentInput::new(segment.start_ms, end_ms, *project)
        .with_coverage(coverage)
        .with_gates(gates);
    input = set(input, Feature::HumanEditCount, features.human_input as f64);
    input = set(input, Feature::HumanPromptCount, features.prompts as f64);
    input = set(input, Feature::HumanTestCount, features.checks as f64);
    input = set_ms(input, Feature::HumanActiveMs, features.human_ms, span);
    input = set(
        input,
        Feature::AgentRunActive,
        if features.agent_ms > 0 { 1.0 } else { 0.0 },
    );
    input = set(
        input,
        Feature::AgentRunOpCount,
        f64::from(features.tool_calls),
    );
    input = set(
        input,
        Feature::AgentFileChangeMs,
        f64::from(features.artifacts),
    );
    input = set(
        input,
        Feature::TaskEvaluated,
        if features.checks_passed > 0 { 1.0 } else { 0.0 },
    );
    input = set(
        input,
        Feature::SemanticAvailable,
        if features.artifacts > 0 { 1.0 } else { 0.0 },
    );
    input = set(
        input,
        Feature::ReportingSourceCount,
        f64::from(features.coverage.len() as u32),
    );
    input = set_ms(input, Feature::FocusProjectMs, features.human_ms, span);
    input = set_ms(
        input,
        Feature::InteractionGapMs,
        features.unattended_ms,
        span,
    );
    input = set_ms(input, Feature::QuietGapMs, features.away_ms, span);
    // The recorder reports no separate terminal, preview, repeated-op, pending or agent-context-per-window
    // counts. Marked missing rather than zero, so absence stays a fact and not a negative label (M27).
    for feature in [
        Feature::HumanTerminalCount,
        Feature::HumanPreviewCount,
        Feature::AgentRunRepeatedOpCount,
        Feature::TaskPendingMs,
        Feature::ContextAgentActiveMs,
    ] {
        input = input.with_missing(feature, MissingReason::NotInstrumented);
    }
    // A task link is an identifier from an envelope, so it travels only when the segment's own events carried
    // one. The features crate keeps it on the node, not the segment, so it is reported as out of window here.
    for feature in [
        Feature::TaskLinked,
        Feature::ContextEditCount30s,
        Feature::ContextEditCount2m,
        Feature::ContextEditCount10m,
    ] {
        input = input.with_missing(feature, MissingReason::OutOfWindow);
    }
    if let Some(window) = segment.windows.first() {
        input = set(
            input,
            Feature::ContextEditCount30s,
            window.human_input as f64,
        );
    }
    if let Some(window) = segment.windows.get(1) {
        input = set(
            input,
            Feature::ContextEditCount2m,
            window.human_input as f64,
        );
    }
    if let Some(window) = segment.windows.get(2) {
        input = set(
            input,
            Feature::ContextEditCount10m,
            window.human_input as f64,
        );
    }
    Some(input)
}

/// A count, clamped into the feature's own bounds so one out-of-range number cannot reject the whole segment.
fn set(mut input: SegmentInput, feature: Feature, value: f64) -> SegmentInput {
    input
        .features
        .set(feature, FeatureValue::Observed(clamped(feature, value)));
    input
}

/// A duration inside this segment: clamped to the segment's own length as well as the feature's bounds,
/// because a millisecond feature means "part of this segment" (7.2).
fn set_ms(mut input: SegmentInput, feature: Feature, value: u64, span: i64) -> SegmentInput {
    let ms = i64::try_from(value).unwrap_or(i64::MAX).clamp(0, span);
    input
        .features
        .set(feature, FeatureValue::Observed(clamped(feature, ms as f64)));
    input
}

fn clamped(feature: Feature, value: f64) -> f64 {
    let (low, high) = feature.bounds();
    if value.is_finite() {
        value.clamp(low, high)
    } else {
        low
    }
}

/// Which inference source kind a recorder slug reports. An unknown slug reports no kind: its seconds still count
/// toward coverage, but it cannot corroborate a source group.
fn source_kind(source: &str) -> Option<SourceKind> {
    Some(match source {
        "vscode" | "cursor" | "windsurf" | "zed" | "idea" | "jetbrains" | "vim" | "neovim"
        | "sublime" | "emacs" | "helix" => SourceKind::Editor,
        "terminal" | "shell" | "tmux" | "zsh" | "fish" => SourceKind::Terminal,
        "browser" | "chrome" | "firefox" | "safari" | "edge" => SourceKind::Browser,
        "claude" | "codex" | "opencode" | "copilot" | "gemini" | "kilo" | "aider" => {
            SourceKind::AgentNative
        }
        "harness" => SourceKind::Harness,
        "focus" | "window" => SourceKind::WindowFocus,
        "recorder" | "wakatime" | "daemon" | "cli" => SourceKind::Device,
        "remote" | "ssh" => SourceKind::RemoteSession,
        _ => return None,
    })
}

/// The closed-vocabulary reason that explains a segment's mass, chosen from what its window shows so the reason
/// column stays inside the engine's own list and never becomes free text.
fn reason_of(segment: &tandem_features::Segment) -> Reason {
    let features = &segment.span;
    if features.human_input > 0 {
        Reason::HumanEdit
    } else if features.prompts > 0 {
        Reason::HumanPromptCompose
    } else if features.checks > 0 {
        Reason::HumanTest
    } else if features.human_ms > 0 {
        Reason::HumanActivity
    } else if features.agent_ms > 0 {
        Reason::AgentExecOnly
    } else {
        Reason::UnknownActor
    }
}

/// Lock, suspend and pause intervals as known absences, clipped at the cutoff (7.4 rule 1). A pause stops
/// collection and a lock is not evidence a cloud agent stopped, which is why these gate human mass only.
fn absence_gates(trace: &Trace, cutoff: i64) -> Vec<HardGate> {
    let mut gates = Vec::new();
    let mut open: Option<i64> = None;
    for observation in &trace.observations {
        if observation.occurred_at_ms >= cutoff {
            break;
        }
        let began = observation.kind == ObsKind::Presence
            && matches!(
                observation.boundary,
                Boundary::Lock | Boundary::Suspend | Boundary::Pause
            );
        let ended = matches!(
            observation.boundary,
            Boundary::Unlock | Boundary::Resume | Boundary::Unpause
        );
        if began {
            if open.is_none() {
                open = Some(observation.occurred_at_ms);
            }
        } else if ended {
            if let Some(start) = open.take() {
                if let Some(gate) =
                    HardGate::absence(start, observation.occurred_at_ms.min(cutoff)).ok()
                {
                    gates.push(gate);
                }
            }
        }
    }
    // A device still locked or asleep at the cutoff has no end to invent.
    if let Some(start) = open.take() {
        if let Some(gate) = HardGate::absence(start, cutoff).ok() {
            gates.push(gate);
        }
    }
    gates
}

/// The graph as bounded counts. Edges are ordered by their stored key and folded to one row per pair and basis,
/// so neither the rows nor the digest can depend on how the graph happened to iterate.
fn shadow_graph(graph: &Graph, cutoff: i64) -> ShadowGraph {
    let mut edges: Vec<ShadowEdge> = Vec::with_capacity(graph.edges.len());
    let mut seen: HashMap<(Uuid, Uuid, String), ()> = HashMap::new();
    for edge in &graph.edges {
        let from = edge.from.min(edge.to);
        let to = edge.from.max(edge.to);
        let basis = serde_json::to_value(edge.basis)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default();
        if basis.is_empty() {
            continue;
        }
        let score = i64::from(edge.score_ppm).clamp(0, 1000);
        let row = ShadowEdge {
            from,
            to,
            basis,
            hard: edge.hard,
            score_pm: score,
            proximity_pm: i64::from(edge.proximity_ppm).clamp(0, 1000),
            groups: i64::from(edge.groups),
            confidence_pm: score,
        };
        if seen
            .insert((row.from, row.to, row.basis.clone()), ())
            .is_some()
        {
            continue;
        }
        edges.push(row);
    }
    edges.sort_by(|a, b| {
        (&a.from, &a.to, a.basis.as_str()).cmp(&(&b.from, &b.to, b.basis.as_str()))
    });
    let mean = if graph.edges.is_empty() {
        0
    } else {
        let total: i64 = graph.edges.iter().map(|e| i64::from(e.score_ppm)).sum();
        total / graph.edges.len() as i64
    };
    ShadowGraph {
        revision: i64::try_from(graph.revision).unwrap_or(i64::MAX).max(1),
        horizon_ms: i64::try_from(graph.horizon_ms).unwrap_or(i64::MAX).max(1),
        cutoff_ms: cutoff,
        digest: graph.digest().to_vec(),
        node_count: graph.nodes.len() as i64,
        objective_count: graph.objectives.len() as i64,
        confidence_pm: mean.clamp(0, 1000),
        edges,
    }
}

/// Stores one shadow pass as a revision, or leaves the table untouched when an earlier revision already says
/// the same thing. Idempotent for the same reason `reconcile::publish` is: the content digest is the identity.
///
/// `boundary` is the retention boundary the published pass carried credit across. The shadow ledger carries its
/// own pre-boundary spans forward, so retention removes detail rather than history.
pub async fn write(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    pass: &ShadowPass,
    boundary: i64,
    inputs: &str,
    keep_edges: bool,
) -> anyhow::Result<i64> {
    let content = pass.content_digest();
    let current = sqlx::query(
        "SELECT r.revision, r.content_digest FROM shadow_ledger_current c
         JOIN shadow_ledger_releases r USING (user_id, policy_id, revision)
         WHERE c.user_id = $1 AND c.policy_id = $2",
    )
    .bind(user)
    .bind(POLICY_ID)
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(row) = &current {
        if row.get::<Vec<u8>, _>("content_digest") == content {
            // Same content: only the read freshness moves. No revision is minted (M34).
            sqlx::query(
                "UPDATE shadow_ledger_current SET as_of = now() WHERE user_id = $1 AND policy_id = $2",
            )
            .bind(user)
            .bind(POLICY_ID)
            .execute(&mut **tx)
            .await?;
            return Ok(row.get::<i64, _>("revision"));
        }
    }

    let mut spans = pass.shadow.spans();
    if boundary > 0 {
        carry_forward(tx, user, boundary, &mut spans).await?;
    }
    let totals = sum_totals(&spans);
    let days = daily_from_spans(&spans);
    let revision: i64 = sqlx::query_scalar(
        "SELECT coalesce(max(revision), 0) + 1 FROM shadow_ledger_releases
         WHERE user_id = $1 AND policy_id = $2",
    )
    .bind(user)
    .bind(POLICY_ID)
    .fetch_one(&mut **tx)
    .await?;
    let release = &pass.shadow.release;
    sqlx::query(
        "INSERT INTO shadow_ledger_releases (user_id, policy_id, revision, engine_digest, feature_digest,
            model_digest, calibration_digest, policy_digest, release_digest, input_digest, cutoff_ms,
            frozen_before_ms, total_ms, human_ms, delegated_ms, owned_ms, status, fallback_used,
            fallback_reason, content_digest)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, $20)",
    )
    .bind(user)
    .bind(POLICY_ID)
    .bind(revision)
    .bind(hex(release.engine_digest))
    .bind(hex(release.feature_digest))
    .bind(hex(release.model_digest))
    .bind(hex(release.calibration_digest))
    .bind(hex(release.policy_digest))
    .bind(&pass.shadow.release_digest)
    .bind(inputs)
    .bind(pass.shadow.ledger.cutoff_ms)
    .bind(boundary.max(0))
    .bind(totals.credit_ms)
    .bind(totals.human_ms)
    .bind(totals.delegated_ms)
    .bind(totals.owned_ms)
    .bind(pass.shadow.status)
    .bind(pass.shadow.fallback_used)
    .bind(pass.shadow.fallback_reason.map(FallbackReason::as_str))
    .bind(&content)
    .execute(&mut **tx)
    .await?;

    sqlx::query(
        "INSERT INTO weighted_credit_spans (user_id, policy_id, revision, project_id, start_ms, end_ms,
            weight_ppm, human_ppm, delegated_ppm, reason, release_digest)
         SELECT $1, $2, $3, t.* FROM unnest($4::uuid[], $5::bigint[], $6::bigint[], $7::int[], $8::int[],
            $9::int[], $10::text[], $11::text[]) AS t",
    )
    .bind(user)
    .bind(POLICY_ID)
    .bind(revision)
    .bind(spans.iter().map(|s| s.project).collect::<Vec<_>>())
    .bind(spans.iter().map(|s| s.start_ms).collect::<Vec<_>>())
    .bind(spans.iter().map(|s| s.end_ms).collect::<Vec<_>>())
    .bind(spans.iter().map(|s| s.weight_ppm).collect::<Vec<_>>())
    .bind(spans.iter().map(|s| s.human_ppm).collect::<Vec<_>>())
    .bind(spans.iter().map(|s| s.delegated_ppm).collect::<Vec<_>>())
    .bind(spans.iter().map(|s| s.reason.clone()).collect::<Vec<_>>())
    .bind(spans.iter().map(|s| s.release_digest.clone()).collect::<Vec<_>>())
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "INSERT INTO daily_weighted_totals (user_id, policy_id, revision, day, project_id, total_ms,
            human_ms, delegated_ms, owned_ms)
         SELECT $1, $2, $3, t.* FROM unnest($4::bigint[], $5::uuid[], $6::bigint[], $7::bigint[],
            $8::bigint[], $9::bigint[]) AS t",
    )
    .bind(user)
    .bind(POLICY_ID)
    .bind(revision)
    .bind(days.iter().map(|d| d.day).collect::<Vec<_>>())
    .bind(days.iter().map(|d| d.project).collect::<Vec<_>>())
    .bind(days.iter().map(|d| d.total_ms).collect::<Vec<_>>())
    .bind(days.iter().map(|d| d.human_ms).collect::<Vec<_>>())
    .bind(days.iter().map(|d| d.delegated_ms).collect::<Vec<_>>())
    .bind(days.iter().map(|d| d.owned_ms).collect::<Vec<_>>())
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "INSERT INTO objective_graphs (user_id, policy_id, revision, graph_revision, horizon_ms, cutoff_ms,
            digest, node_count, edge_count, objective_count, confidence_pm)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
    )
    .bind(user)
    .bind(POLICY_ID)
    .bind(revision)
    .bind(pass.graph.revision)
    .bind(pass.graph.horizon_ms)
    .bind(pass.graph.cutoff_ms)
    .bind(&pass.graph.digest)
    .bind(pass.graph.node_count)
    .bind(pass.graph.edges.len() as i64)
    .bind(pass.graph.objective_count)
    .bind(pass.graph.confidence_pm)
    .execute(&mut **tx)
    .await?;
    // The graph's counts and digest stay with every revision. Its links are stored only when asked for, and then
    // for the current revision alone: nothing reads an old one (13.1 asks for summarized edges).
    sqlx::query("DELETE FROM objective_edges WHERE user_id = $1 AND policy_id = $2")
        .bind(user)
        .bind(POLICY_ID)
        .execute(&mut **tx)
        .await?;
    let edges: &[ShadowEdge] = if keep_edges { &pass.graph.edges } else { &[] };
    sqlx::query(
        "INSERT INTO objective_edges (user_id, policy_id, revision, from_node, to_node, basis, hard,
            score_pm, proximity_pm, groups, confidence_pm)
         SELECT $1, $2, $3, t.* FROM unnest($4::uuid[], $5::uuid[], $6::text[], $7::bool[], $8::int[],
            $9::int[], $10::smallint[], $11::int[]) AS t",
    )
    .bind(user)
    .bind(POLICY_ID)
    .bind(revision)
    .bind(edges.iter().map(|e| e.from).collect::<Vec<_>>())
    .bind(edges.iter().map(|e| e.to).collect::<Vec<_>>())
    .bind(edges.iter().map(|e| e.basis.clone()).collect::<Vec<_>>())
    .bind(edges.iter().map(|e| e.hard).collect::<Vec<_>>())
    .bind(edges.iter().map(|e| e.score_pm as i32).collect::<Vec<_>>())
    .bind(edges.iter().map(|e| e.proximity_pm as i32).collect::<Vec<_>>())
    .bind(edges.iter().map(|e| e.groups as i16).collect::<Vec<_>>())
    .bind(edges.iter().map(|e| e.confidence_pm as i32).collect::<Vec<_>>())
    .execute(&mut **tx)
    .await?;
    // The pointer moves last, inside this same transaction, so a reader sees an old complete revision or a new
    // complete one and never a half-written pass.
    sqlx::query(
        "INSERT INTO shadow_ledger_current (user_id, policy_id, revision) VALUES ($1, $2, $3)
         ON CONFLICT (user_id, policy_id) DO UPDATE
           SET revision = EXCLUDED.revision, as_of = now()",
    )
    .bind(user)
    .bind(POLICY_ID)
    .bind(revision)
    .execute(&mut **tx)
    .await?;
    prune(tx, user, revision).await?;
    Ok(revision)
}

/// Credit the raw events can no longer carry: spans of the revision being replaced that end before the retention
/// boundary. A carried span is dropped when the fresh pass already covers any part of it, so fresh evidence wins
/// and the schema's exclusion can never be violated by a carried row.
async fn carry_forward(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    boundary: i64,
    spans: &mut Vec<StoredSpan>,
) -> anyhow::Result<()> {
    let rows: Vec<StoredSpan> = sqlx::query(
        "SELECT s.project_id, s.start_ms, s.end_ms, s.weight_ppm, s.human_ppm, s.delegated_ppm, s.reason,
                s.release_digest
         FROM weighted_credit_spans s
         JOIN shadow_ledger_current c USING (user_id, policy_id, revision)
         WHERE s.user_id = $1 AND s.policy_id = $2 AND s.end_ms <= $3
         ORDER BY s.start_ms, s.end_ms, s.project_id",
    )
    .bind(user)
    .bind(POLICY_ID)
    .bind(boundary)
    .fetch_all(&mut **tx)
    .await?
    .iter()
    .map(|row| StoredSpan {
        project: row.get("project_id"),
        start_ms: row.get("start_ms"),
        end_ms: row.get("end_ms"),
        weight_ppm: row.get("weight_ppm"),
        human_ppm: row.get("human_ppm"),
        delegated_ppm: row.get("delegated_ppm"),
        reason: row.get("reason"),
        release_digest: row.get("release_digest"),
    })
    .collect();
    let fresh: Vec<(i64, i64)> = spans.iter().map(|s| (s.start_ms, s.end_ms)).collect();
    for carried in rows {
        if fresh
            .iter()
            .any(|(start, end)| carried.start_ms < *end && *start < carried.end_ms)
        {
            continue;
        }
        spans.push(carried);
    }
    spans.sort_by(|a, b| (a.start_ms, a.end_ms, a.project).cmp(&(b.start_ms, b.end_ms, b.project)));
    Ok(())
}

/// Totals over stored spans, each clipped through one span's prefix integral, so the release row's numbers are
/// the same arithmetic a range read performs.
fn sum_totals(spans: &[StoredSpan]) -> WeightedTotals {
    let mut out = WeightedTotals::default();
    for span in spans {
        let part = credit_of(span, span.start_ms, span.end_ms);
        out.credit_ms += part.0;
        out.human_ms += part.1;
        out.delegated_ms += part.2;
        out.owned_ms += part.3;
    }
    out
}

/// Exact milliseconds per UTC day and project for stored spans, clipped at midnights from the same integral.
fn daily_from_spans(spans: &[StoredSpan]) -> Vec<ShadowDay> {
    let mut acc: BTreeMap<(i64, Uuid), WeightedTotals> = BTreeMap::new();
    for span in spans {
        let first = span.start_ms.div_euclid(DAY_MS);
        let last = (span.end_ms - 1).div_euclid(DAY_MS);
        for index in first..=last {
            let day = index * DAY_MS;
            let (credit, human, delegated, owned) = credit_of(
                span,
                day.max(span.start_ms),
                (day + DAY_MS).min(span.end_ms),
            );
            let entry = acc.entry((day, span.project)).or_default();
            entry.credit_ms += credit;
            entry.human_ms += human;
            entry.delegated_ms += delegated;
            entry.owned_ms += owned;
        }
    }
    acc.into_iter()
        .filter(|(_, totals)| *totals != WeightedTotals::default())
        .map(|((day, project), totals)| ShadowDay {
            day,
            project,
            total_ms: totals.credit_ms,
            human_ms: totals.human_ms,
            delegated_ms: totals.delegated_ms,
            owned_ms: totals.owned_ms,
        })
        .collect()
}

/// `F(to) - F(from)` for one stored span, plus the elapsed ms the range covers. Truncated once per endpoint, in
/// `i128`, exactly as [`WeightedSpan::credit`] does it.
fn credit_of(span: &StoredSpan, from: i64, to: i64) -> (i64, i64, i64, i64) {
    if to <= from {
        return (0, 0, 0, 0);
    }
    let prefix = |t: i64| -> i64 {
        let elapsed = i128::from(t.max(span.start_ms).min(span.end_ms)) - i128::from(span.start_ms);
        (elapsed * i128::from(span.weight_ppm as u32) / 1_000_000) as i64
    };
    let total = prefix(to) - prefix(from);
    let human = if span.weight_ppm == 0 {
        0
    } else {
        (i128::from(total) * i128::from(span.human_ppm as u32) / i128::from(span.weight_ppm as u32))
            as i64
    };
    (total, human, total - human, to - from)
}

/// Old shadow revisions are kept for as long as the current one is useful, then dropped. The spans are large,
/// and 13.2 asks for the sequence rather than a history of every sequence.
async fn prune(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    keep_from: i64,
) -> anyhow::Result<()> {
    const KEEP: i64 = 8;
    sqlx::query(
        "DELETE FROM shadow_ledger_releases WHERE user_id = $1 AND policy_id = $2 AND revision < $3",
    )
    .bind(user)
    .bind(POLICY_ID)
    .bind((keep_from - KEEP).max(0))
    .execute(&mut **tx)
    .await?;
    Ok(())
}

fn hex(bytes: [u8; 32]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::with_capacity(64), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// Runs the shadow pass for a member whose published ledger `tx` just wrote, and stores it in the same
/// transaction. Called by `reconcile` after the published ledger, with its error dropped: an unavailable
/// shadow figure is a missing experimental number, never a failed publish (13.3).
pub async fn record(
    state: &AppState,
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    events: Vec<Event>,
    cutoff: i64,
    boundary: i64,
    inputs: &str,
) -> anyhow::Result<i64> {
    let pinned = signed_release(state, user);
    let pass = tokio::task::spawn_blocking(move || compute(user, &events, cutoff, pinned.as_ref()))
        .await??;
    let keep_edges = state.config.keep_graph_edges;
    write(tx, user, &pass, boundary, inputs, keep_edges).await
}

/// The revision an owner's read resolves to, with its spans rebuilt into a ledger so a range answer comes from
/// the same prefix integral the stored totals came from. `None` when the member has no shadow pass yet.
pub struct Revision {
    pub revision: i64,
    pub cutoff_ms: i64,
    pub frozen_before_ms: i64,
    pub status: String,
    pub fallback_used: bool,
    pub fallback_reason: Option<String>,
    pub engine_digest: String,
    pub feature_digest: String,
    pub model_digest: String,
    pub calibration_digest: String,
    pub policy_digest: String,
    pub release_digest: String,
    pub as_of: DateTime<Utc>,
    pub ledger: WeightedLedger,
    /// Coarse confidence in the evidence graph the pass clustered, per mille. Null when no graph row was stored.
    pub graph_confidence_pm: Option<i64>,
}

/// Reads the current shadow revision back out of the tables it was written to.
pub async fn read(state: &AppState, user: Uuid) -> anyhow::Result<Option<Revision>> {
    let row = sqlx::query(
        "SELECT r.revision, r.cutoff_ms, r.frozen_before_ms, r.status, r.fallback_used, r.fallback_reason,
                r.engine_digest, r.feature_digest, r.model_digest, r.calibration_digest, r.policy_digest,
                r.release_digest, coalesce(c.as_of, r.created_at) AS as_of
         FROM shadow_ledger_releases r
         LEFT JOIN shadow_ledger_current c
             ON (c.user_id, c.policy_id, c.revision) = (r.user_id, r.policy_id, r.revision)
         WHERE r.user_id = $1 AND r.policy_id = $2 AND r.revision = coalesce(
             (SELECT revision FROM shadow_ledger_current WHERE user_id = $1 AND policy_id = $2),
             (SELECT max(revision) FROM shadow_ledger_releases WHERE user_id = $1 AND policy_id = $2))",
    )
    .bind(user)
    .bind(POLICY_ID)
    .fetch_optional(&state.db)
    .await?;
    let Some(row) = row else { return Ok(None) };
    let revision: i64 = row.get("revision");
    let rows = sqlx::query_as::<_, StoredSpan>(
        "SELECT project_id AS project, start_ms, end_ms, weight_ppm, human_ppm, delegated_ppm, reason,
                release_digest FROM weighted_credit_spans
         WHERE user_id = $1 AND policy_id = $2 AND revision = $3",
    )
    .bind(user)
    .bind(POLICY_ID)
    .bind(revision)
    .fetch_all(&state.db)
    .await?;
    // Rebuilding through the engine re-checks weights, lanes and disjointness, so a hand-edited row is an
    // error here rather than a figure nobody can account for.
    let cutoff_ms: i64 = row.get("cutoff_ms");
    let ledger = ledger_from_rows(user, cutoff_ms, rows)?;
    let graph = sqlx::query(
        "SELECT confidence_pm::bigint AS confidence_pm FROM objective_graphs
         WHERE user_id = $1 AND policy_id = $2 AND revision = $3",
    )
    .bind(user)
    .bind(POLICY_ID)
    .bind(revision)
    .fetch_optional(&state.db)
    .await?;
    let confidence = graph.as_ref().map(|g| g.get::<i64, _>("confidence_pm"));
    Ok(Some(Revision {
        revision,
        cutoff_ms,
        frozen_before_ms: row.get("frozen_before_ms"),
        status: row.get("status"),
        fallback_used: row.get("fallback_used"),
        fallback_reason: row.get("fallback_reason"),
        engine_digest: row.get("engine_digest"),
        feature_digest: row.get("feature_digest"),
        model_digest: row.get("model_digest"),
        calibration_digest: row.get("calibration_digest"),
        policy_digest: row.get("policy_digest"),
        release_digest: row.get("release_digest"),
        as_of: row.get("as_of"),
        graph_confidence_pm: confidence,
        ledger,
    }))
}

/// One release's five digests, so a reader can tell which frozen decision produced a number.
#[derive(Serialize, ToSchema)]
pub struct Release {
    pub release_digest: String,
    pub engine_digest: String,
    pub feature_digest: String,
    pub model_digest: String,
    pub calibration_digest: String,
    pub policy_digest: String,
    /// True when a trained, approved model release decided. False for every revision written today: the only
    /// release that exists is the fallback, so this figure is the baseline's, not a learned one (M42).
    pub learned_model: bool,
    pub fallback_reason: Option<String>,
}

/// The shadow figure, in its own fields so a reader cannot mistake it for the published one.
#[derive(Serialize, ToSchema)]
pub struct ShadowFigure {
    pub policy_id: String,
    /// `experimental_learned_human_time_estimate`. Never `human_directed_development_time_estimate`, which 7.1
    /// reserves for a delegation policy an organizer approved, and never the published definition's name (M69).
    pub metric_definition: String,
    pub revision: String,
    /// supported, limited, conflicting or unavailable. Coverage of the input, never a verdict about a person.
    pub status: String,
    pub as_of: String,
    pub total_milliseconds: i64,
    pub total_seconds: i64,
    pub human_milliseconds: i64,
    pub delegated_milliseconds: i64,
    /// The owned mass the credit was taken from, which is the denominator of coverage.
    pub owned_milliseconds: i64,
    /// Credited mass over owned mass for this window, in parts per million.
    pub credited_ppm: i64,
    /// Credit exists before this instant only as carried-forward stretches: retention removed the detail.
    pub frozen_before_ms: i64,
    /// Coarse confidence in the evidence graph the pass clustered, per mille. Null when no graph was stored.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub graph_confidence_pm: Option<i64>,
    pub release: Release,
}

/// The same window read under the published policy and under the owner-only shadow policy.
#[derive(Serialize, ToSchema)]
pub struct Experimental {
    /// Always `experimental`. The shadow figure is not the official metric, and no program pays from it (7.1).
    pub label: &'static str,
    pub official: bool,
    pub usable_for_programs: bool,
    pub notice: &'static str,
    pub from: String,
    pub to: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Uuid>,
    /// The figure `GET /api/v1/time` gives, from the same code path.
    pub strict: crate::time::TimeResult,
    /// Null when this member has no shadow revision yet, which is the case until a reconcile pass has run.
    pub learned: Option<ShadowFigure>,
    /// A hand-weighted estimate of quiet thinking and delegated work, computed when you ask. Null when no events
    /// are retained.
    pub estimate: Option<Estimate>,
}

/// `tandem_engine::prior`, for one window. Its weights have never been checked against labelled work.
#[derive(Serialize, ToSchema)]
pub struct Estimate {
    pub method: &'static str,
    /// Always false until labelled data exists to fit and test the weights.
    pub calibrated: bool,
    /// The published rules' time, read from the retained events.
    pub counted_milliseconds: i64,
    pub quiet_milliseconds: i64,
    pub delegated_milliseconds: i64,
    /// Runs you directed and have not looked at yet. Not part of any total.
    pub pending_milliseconds: i64,
    /// Counted plus quiet.
    pub human_milliseconds: i64,
    /// Human plus delegated.
    pub total_milliseconds: i64,
    /// The earliest retained event. Time before it is not in this estimate.
    pub covered_from: String,
}

async fn estimate(
    state: &AppState,
    user: Uuid,
    project: Option<Uuid>,
    window: Span,
) -> anyhow::Result<Option<Estimate>> {
    let rows: Vec<serde_json::Value> =
        sqlx::query_scalar("SELECT envelope FROM events WHERE user_id = $1")
            .bind(user)
            .fetch_all(&state.db)
            .await?;
    let published = state.config.policy.clone();
    // A long history is real CPU work, so it stays off the threads that serve requests.
    let found = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
        let events: Vec<Event> = rows.iter().map(Event::parse).collect::<Result<_, _>>()?;
        let cutoff = Utc::now().timestamp_millis();
        Ok(tandem_engine::prior::estimate(
            user, &events, &published, cutoff,
        )?)
    })
    .await??;
    let Some(from) = found
        .covered_from_ms
        .and_then(DateTime::from_timestamp_millis)
    else {
        return Ok(None);
    };
    let parts = found.breakdown(project, window);
    Ok(Some(Estimate {
        method: tandem_engine::prior::VERSION,
        calibrated: false,
        counted_milliseconds: parts.counted_ms,
        quiet_milliseconds: parts.quiet_ms,
        delegated_milliseconds: parts.delegated_ms,
        pending_milliseconds: parts.pending_ms,
        human_milliseconds: parts.human_ms(),
        total_milliseconds: parts.total_ms(),
        covered_from: from.to_rfc3339_opts(SecondsFormat::Secs, true),
    }))
}

#[derive(Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct ExperimentalWindow {
    /// RFC 3339, included.
    pub from: DateTime<Utc>,
    /// RFC 3339, excluded.
    pub to: DateTime<Utc>,
    /// Restrict both figures to one project. The member's own, or the answer is not found.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<Uuid>,
}

impl ExperimentalWindow {
    fn span(&self) -> crate::error::Result<Span> {
        let window = Span::new(self.from.timestamp_millis(), self.to.timestamp_millis());
        if window.is_empty() || window.len() > crate::time::MAX_WINDOW_MS {
            return Err(crate::error::Problem::bad_request(
                "`to` must be after `from`, at most 400 days later.",
            ));
        }
        Ok(window)
    }
}

/// The shadow lane as an operator sees it: how much of it exists, which estimator release produced it and how
/// it graded itself. It counts the lane and never lists a member, because coverage is the thing worth reading
/// and a ranking of people is not (M47).
#[derive(Clone, Serialize, ToSchema)]
pub struct Lane {
    pub policy_id: String,
    pub metric_definition: String,
    pub revisions: i64,
    /// Accounts that have a shadow revision at all. A coverage number, not a leaderboard.
    pub covered_accounts: i64,
    /// How many revisions graded themselves `supported`, `limited`, `conflicting` or `unavailable`.
    pub statuses: BTreeMap<String, i64>,
    /// Why a revision came from the fallback rather than a loaded model release. `no_release` is the honest
    /// answer on a deployment with nothing trained.
    pub fallback_reasons: BTreeMap<String, i64>,
    pub latest_at: Option<String>,
}

async fn counted(
    db: &sqlx::PgPool,
    sql: &'static str,
) -> crate::error::Result<BTreeMap<String, i64>> {
    Ok(sqlx::query(sql)
        .bind(POLICY_ID)
        .fetch_all(db)
        .await?
        .into_iter()
        .map(|row| (row.get::<String, _>("key"), row.get::<i64, _>("count")))
        .collect())
}

/// The lane summary for the operator page. None means the shadow ledger has never been written, which is a
/// fact about the deployment rather than an empty table to explain.
pub async fn lane(db: &sqlx::PgPool) -> crate::error::Result<Option<Lane>> {
    let row = sqlx::query(
        "SELECT count(*)::bigint AS revisions, count(DISTINCT user_id)::bigint AS covered,
                max(created_at) AS latest_at
         FROM shadow_ledger_releases WHERE policy_id = $1",
    )
    .bind(POLICY_ID)
    .fetch_one(db)
    .await?;
    let revisions: i64 = row.get("revisions");
    if revisions == 0 {
        return Ok(None);
    }
    Ok(Some(Lane {
        policy_id: POLICY_ID.to_owned(),
        metric_definition: METRIC_DEFINITION.to_owned(),
        revisions,
        covered_accounts: row.get("covered"),
        statuses: counted(
            db,
            "SELECT status AS key, count(*)::bigint AS count FROM shadow_ledger_releases
             WHERE policy_id = $1 GROUP BY status",
        )
        .await?,
        fallback_reasons: counted(
            db,
            "SELECT coalesce(fallback_reason, 'decided_by_model') AS key, count(*)::bigint AS count
             FROM shadow_ledger_releases WHERE policy_id = $1 GROUP BY fallback_reason",
        )
        .await?,
        latest_at: row
            .get::<Option<DateTime<Utc>>, _>("latest_at")
            .map(|at| at.to_rfc3339_opts(SecondsFormat::Millis, true)),
    }))
}

/// The owner-only comparison (7.1, M47). Session credentials only: an app token and a device key cannot reach
/// it, so no program route can ask for a shadow figure at all.
#[utoipa::path(get, path = "/api/v1/experimental/time", tag = "hours", params(ExperimentalWindow),
    responses((status = 200, body = Experimental)), security(("session" = [])))]
pub async fn experimental_time(
    State(state): State<AppState>,
    caller: crate::auth::Caller,
    Query(query): Query<ExperimentalWindow>,
) -> crate::error::Result<Json<Experimental>> {
    let user = caller.member()?;
    let window = query.span()?;
    if let Some(project) = query.project {
        crate::time::owned_project(&state, &caller, user, project).await?;
    }
    let visible = crate::time::visible_projects(&state, &caller, user).await?;
    let ledger = crate::time::current(&state, user, &state.config.policy.id, None).await?;
    let strict =
        crate::time::time_result(&state, user, query.project, &visible, window, &ledger).await?;
    let learned = match read(&state, user).await.map_err(crate::time::internal)? {
        Some(revision) => {
            Some(figure(&revision, query.project, window).map_err(crate::time::internal)?)
        }
        None => None,
    };
    let estimate = estimate(&state, user, query.project, window)
        .await
        .map_err(crate::time::internal)?;
    Ok(Json(Experimental {
        estimate,
        label: LABEL,
        official: false,
        usable_for_programs: false,
        notice: NOTICE,
        from: strict.from.clone(),
        to: strict.to.clone(),
        project_id: query.project,
        strict,
        learned,
    }))
}

/// The plain words the figure travels with, so a screenshot of a number cannot lose its label.
pub const LABEL: &str = "experimental";
pub const NOTICE: &str = "The learned figure and the estimate are experiments on your own data. Each is \
     not Tandem's official metric, nobody reviews it, and no program may be paid from it. The counted figure \
     is unchanged and stays the one that counts.";

fn figure(
    revision: &Revision,
    project: Option<Uuid>,
    window: Span,
) -> anyhow::Result<ShadowFigure> {
    let totals = revision.ledger.totals(project, window);
    let credited_ppm = if totals.owned_ms > 0 {
        (totals.credit_ms.saturating_mul(1_000_000) / totals.owned_ms).min(1_000_000)
    } else {
        0
    };
    Ok(ShadowFigure {
        policy_id: POLICY_ID.to_owned(),
        metric_definition: METRIC_DEFINITION.to_owned(),
        revision: format!("rev_{}", revision.revision),
        status: revision.status.clone(),
        as_of: revision.as_of.to_rfc3339_opts(SecondsFormat::Secs, true),
        total_milliseconds: totals.credit_ms,
        total_seconds: totals.credit_ms / 1000,
        human_milliseconds: totals.human_ms,
        delegated_milliseconds: totals.delegated_ms,
        owned_milliseconds: totals.owned_ms,
        credited_ppm,
        frozen_before_ms: revision.frozen_before_ms,
        graph_confidence_pm: revision.graph_confidence_pm,
        release: Release {
            release_digest: revision.release_digest.clone(),
            engine_digest: revision.engine_digest.clone(),
            feature_digest: revision.feature_digest.clone(),
            model_digest: revision.model_digest.clone(),
            calibration_digest: revision.calibration_digest.clone(),
            policy_digest: revision.policy_digest.clone(),
            learned_model: !revision.fallback_used,
            fallback_reason: revision.fallback_reason.clone(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tandem_inference::Digest;

    fn baseline() -> ReleaseId {
        *BaselineModel::strict().release()
    }

    #[test]
    fn the_recorded_baseline_release_is_pinned() {
        // A change to the fallback's rules or feature schema moves this digest, and with it every shadow
        // revision's release id, instead of shifting numbers in place.
        assert_eq!(baseline().fingerprint().to_string(), BASELINE_RELEASE);
        assert_eq!(BASELINE_RELEASE.len(), 64);
    }

    #[test]
    fn the_baseline_is_not_a_complete_release_and_is_recorded_as_the_fallback() {
        // Its calibration part is zero because nothing was calibrated on real labels. `is_complete` is the
        // reason a shadow pass must record `fallback_used`, rather than claiming a frozen release (M42).
        assert!(!baseline().is_complete());
        assert_eq!(baseline().missing_part(), Some("calibration"));
    }

    #[test]
    fn every_reason_the_model_could_be_absent_by_is_recorded() {
        assert_eq!(FallbackReason::NoRelease.as_str(), "no_release");
        assert_eq!(
            FallbackReason::IncompleteRelease.as_str(),
            "incomplete_release"
        );
        assert_eq!(
            FallbackReason::IncompatibleSchema.as_str(),
            "incompatible_schema"
        );
        assert_eq!(FallbackReason::ModelError.as_str(), "model_error");
    }

    #[test]
    fn a_missing_pointer_falls_back_to_the_baseline() {
        let schema = FeatureSchema::v1();
        let (release, reason) = select_release(None, &baseline(), &schema);
        assert_eq!(release, baseline());
        assert_eq!(reason, Some(FallbackReason::NoRelease));
    }

    #[test]
    fn an_incomplete_pointer_is_refused_before_anything_loads() {
        let mut parts = baseline().parts();
        parts[2] = Digest::ZERO;
        let broken = ReleaseId::from_parts(parts[0], parts[1], parts[2], parts[3], parts[4]);
        let pinned = PinnedRelease {
            release: broken,
            model_release: broken,
            feature_schema_version: 1,
            model_present: true,
            model_answered: true,
        };
        let (release, reason) = select_release(Some(&pinned), &baseline(), &FeatureSchema::v1());
        assert_eq!(release, baseline());
        assert_eq!(reason, Some(FallbackReason::IncompleteRelease));
    }

    #[test]
    fn a_model_that_is_not_the_pinned_release_or_schema_cannot_decide() {
        let schema = FeatureSchema::v1();
        let good = PinnedRelease {
            release: model_release(),
            model_release: model_release(),
            feature_schema_version: schema.version,
            model_present: true,
            model_answered: true,
        };
        // A complete release of its own is accepted, which is the shape a signed pointer takes.
        let (release, reason) = select_release(Some(&good), &baseline(), &schema);
        assert_eq!(release, model_release());
        assert_eq!(reason, None);

        let mut wrong_name = good.clone();
        wrong_name.model_release = baseline();
        assert_eq!(
            select_release(Some(&wrong_name), &baseline(), &schema).1,
            Some(FallbackReason::IncompatibleSchema)
        );

        let mut wrong_schema = good.clone();
        wrong_schema.feature_schema_version = schema.version + 1;
        assert_eq!(
            select_release(Some(&wrong_schema), &baseline(), &schema).1,
            Some(FallbackReason::IncompatibleSchema)
        );

        let mut silent = good.clone();
        silent.model_answered = false;
        assert_eq!(
            select_release(Some(&silent), &baseline(), &schema).1,
            Some(FallbackReason::ModelError)
        );
    }

    fn model_release() -> ReleaseId {
        let d = |b: u8| Digest::from_bytes([b; 32]);
        ReleaseId::from_parts(d(1), d(2), d(3), d(4), d(5))
    }

    #[test]
    fn a_day_is_a_clip_of_one_integral_not_a_second_rounding() {
        // 90 minutes at 50% weight, crossing midnight: the two days must add back to the whole exactly.
        let day_one = 1_700_000_000 / DAY_MS * DAY_MS;
        let span = StoredSpan {
            project: Uuid::from_u128(4),
            start_ms: day_one + DAY_MS - 45 * 60_000,
            end_ms: day_one + DAY_MS + 45 * 60_000,
            weight_ppm: 500_000,
            human_ppm: 500_000,
            delegated_ppm: 0,
            reason: "HUMAN_EDIT".into(),
            release_digest: None,
        };
        let days = daily_from_spans(&[span.clone()]);
        assert_eq!(days.len(), 2);
        let whole: i64 = days.iter().map(|d| d.total_ms).sum();
        assert_eq!(whole, 45 * 60_000);
        let totals = sum_totals(&[span]);
        assert_eq!(totals.credit_ms, whole);
        assert_eq!(totals.human_ms, whole);
        assert_eq!(totals.delegated_ms, 0);
        assert_eq!(totals.owned_ms, 90 * 60_000);
    }

    #[test]
    fn the_stored_reason_vocabulary_survives_a_round_trip() {
        let code = Reason::HumanEdit.code();
        let back: Reason =
            serde_json::from_value(serde_json::Value::String(code.to_owned())).unwrap();
        assert_eq!(back, Reason::HumanEdit);
        assert!(
            serde_json::from_value::<Reason>(serde_json::Value::String("free text".into()))
                .is_err()
        );
    }
}
