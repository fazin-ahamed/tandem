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
//! The strict shadow pass can use a signed synthetic specialist for agent-only histories.
//! Mixed histories and delegation use the primary release. Missing releases fall back to the baseline.
//!
//! ## Order independence
//!
//! Determinism comes from three places, each pinned by a test: [`tandem_features::segment_finalized`] sorts
//! observations into canonical order before it cuts, [`tandem_engine::allocate`] sorts claims and folds exact
//! duplicates, and [`tandem_engine::WeightedLedger`] orders and folds its spans. Nothing here reads a clock or
//! iterates a hash map, so one event set at one cutoff gives the same spans and the same content digest however
//! the events arrived (M34).

use crate::AppState;
use crate::cache::{Cache, Weigh};
use crate::projection::Projection;
use axum::Json;
use axum::extract::{Query, State};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use sqlx::types::Json as DbJson;
use sqlx::{Postgres, Row, Transaction};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use tandem_engine::weighted::{
    Allocation, EstimateSegment, GateKind, HardGate, LaneMass, LanePolicy, WeightedLedger,
    WeightedSpan, WeightedTotals,
};
use tandem_engine::{DAY_MS, Reason, Span, allocate};
use tandem_events::{Actor, Envelope, Event, Payload};
use tandem_features::{Graph, GraphOptions, SegmentOptions, Trace};
use tandem_inference::segment::{FeatureSchema, FeatureValue};
use tandem_inference::{
    BaselineModel, EstimateStatus, Estimator, EstimatorConfig, Feature, InferenceModel, PolicyMode,
    ReasonCode, ReleaseId, SegmentEstimate, SegmentInput,
};
use tandem_research::bundle::{Mode, VerifiedBundle};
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
    "5eb49e1226d9d4841ebcdc6ff4d17ae1687ab66808d0dcc94341e85d9ea05013";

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

/// A model that can decide a pass. What it claims about itself and what it computes come from this one object,
/// so a release id can never be recorded for numbers something else produced.
pub type Model = Arc<dyn InferenceModel + Send + Sync>;

/// The loaded release that may decide this member's experimental figures, captured once for a whole pass. With
/// none configured, one that failed to verify, or one this member may not be served, the fallback is recorded.
pub(crate) fn serving(state: &AppState, user: Uuid, mode: Mode) -> Option<Arc<VerifiedBundle>> {
    state
        .models
        .serving(user)
        .filter(|bundle| bundle.allows(mode))
}

/// Replaces the credit in an official ledger with the model's estimate of the person's own time. Where no model
/// answers (none loaded, expired, or it failed) the strict rules the ledger was computed with stand, and it says so.
///
/// The model gives each stretch a share; the share is stored as that much time at the start of the stretch.
pub(crate) fn official(
    ledger: &mut tandem_engine::Ledger,
    user: Uuid,
    events: &[Event],
    bundle: Option<&VerifiedBundle>,
) -> anyhow::Result<()> {
    let found = match bundle {
        Some(bundle) => Some(compute(
            user,
            events,
            ledger.cutoff_ms,
            Some(bundle.model.as_ref()),
        )?),
        None => None,
    };
    let Some(pass) = found.filter(|pass| !pass.shadow.fallback_used) else {
        // The rules counted this revision, so it carries the rules' name for what it measures.
        ledger.metric_definition = tandem_engine::Policy::strict().metric_definition;
        return Ok(());
    };
    // Stored as the weighted ledger holds them, never reshaped: a range inside an interval reads its own share.
    let spans = pass
        .shadow
        .ledger
        .spans
        .iter()
        .filter(|weighted| weighted.weight_ppm > 0)
        .map(|weighted| tandem_engine::CreditSpan {
            span: Span::new(weighted.start_ms, weighted.end_ms),
            project: weighted.project,
            kind: tandem_engine::Kind::Inferred,
            reason: weighted.reason,
            tier: None,
            task: None,
            weight_ppm: weighted.weight_ppm,
        })
        .collect();
    ledger.replace_credit(spans, &format!("model {}", pass.shadow.release_digest));
    Ok(())
}

/// Which release decides one pass, and why the fallback decides when it does (7.4, M42). Each refusal is
/// explicit: an incomplete or schema-mismatched release changes no number, only the status. A model that fails
/// while running is found by [`compute`], which then decides the whole pass again with the fallback.
pub fn select_release(
    model: Option<&dyn InferenceModel>,
    baseline: &ReleaseId,
    schema: &FeatureSchema,
) -> (ReleaseId, Option<FallbackReason>) {
    let Some(model) = model else {
        return (*baseline, Some(FallbackReason::NoRelease));
    };
    if !model.release().is_complete() {
        return (*baseline, Some(FallbackReason::IncompleteRelease));
    }
    if model.feature_schema_version() != schema.version {
        return (*baseline, Some(FallbackReason::IncompatibleSchema));
    }
    (*model.release(), None)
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
    /// The deciding model was trained on made-up data.
    pub synthetic: bool,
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
        // Hashed as it is written. A long history makes tens of thousands of rows, and holding them all as JSON
        // first took hundreds of megabytes. Fields are in alphabetical order, as in every digest already stored.
        #[derive(Serialize)]
        struct Content<'a, S, D, E> {
            days: D,
            fallback: Option<&'static str>,
            graph: (i64, &'a [u8], E),
            release: &'a str,
            spans: S,
            status: &'static str,
            totals: [i64; 4],
        }
        let spans = self.shadow.spans();
        let totals = self.shadow.totals();
        let content = Content {
            days: self
                .shadow
                .daily()
                .iter()
                .map(|d| {
                    (
                        d.day,
                        d.project,
                        d.total_ms,
                        d.human_ms,
                        d.delegated_ms,
                        d.owned_ms,
                    )
                })
                .collect::<Vec<_>>(),
            fallback: self.shadow.fallback_reason.map(FallbackReason::as_str),
            graph: (
                self.graph.revision,
                &self.graph.digest,
                self.graph
                    .edges
                    .iter()
                    .map(|e| {
                        (
                            e.from,
                            e.to,
                            &e.basis,
                            e.hard,
                            e.score_pm,
                            e.proximity_pm,
                            e.groups,
                        )
                    })
                    .collect::<Vec<_>>(),
            ),
            release: &self.shadow.release_digest,
            spans: spans
                .iter()
                .map(|s| {
                    (
                        s.project,
                        s.start_ms,
                        s.end_ms,
                        s.weight_ppm,
                        s.human_ppm,
                        s.delegated_ppm,
                        &s.reason,
                        &s.release_digest,
                    )
                })
                .collect::<Vec<_>>(),
            status: self.shadow.status,
            totals: [
                totals.credit_ms,
                totals.human_ms,
                totals.delegated_ms,
                totals.owned_ms,
            ],
        };
        let mut hash = Sha256::new();
        serde_json::to_writer(&mut hash, &content).expect("hashing plain numbers and text");
        hash.finalize().to_vec()
    }
}

/// Computes the shadow weighted ledger for one member at one cutoff: features, graph, estimate, allocate.
///
/// `model` is the loaded release, if one is serving. The published ledger is not read here at all, which is what keeps a
/// shadow figure from inheriting the published one's numbers (7.1).
pub fn compute(
    user: Uuid,
    events: &[Event],
    cutoff: i64,
    model: Option<&dyn InferenceModel>,
) -> anyhow::Result<ShadowPass> {
    pass(user, compiled(events, cutoff, None), cutoff, model)
}

/// The stored strict pass owns the history. After observation extraction only feature
/// records need the original payload. Free the rest before building the graph.
pub fn compute_owned(
    user: Uuid,
    mut events: Vec<Event>,
    cutoff: i64,
    model: Option<&dyn InferenceModel>,
) -> anyhow::Result<ShadowPass> {
    let trace = Trace::new(&events);
    events.retain(|e| matches!(e.payload, Payload::FeatureRecord(_)));
    events.shrink_to_fit();
    let inputs = compile_trace(trace, &events, cutoff, None, None);
    drop(events);
    pass(user, inputs, cutoff, model)
}

/// The same pass under the delegation-inclusive experiment: an agent's observed execution on a linked, directed
/// and later-assessed task may count while the person is away. `rules` supplies what counted as execution and as
/// the person being busy elsewhere. Never stored over, or served as, a published figure.
pub fn compute_delegated(
    user: Uuid,
    events: &[Event],
    cutoff: i64,
    model: &dyn InferenceModel,
    rules: &tandem_engine::Policy,
) -> anyhow::Result<ShadowPass> {
    pass(
        user,
        compiled(events, cutoff, Some(rules)),
        cutoff,
        Some(model),
    )
}

/// What a pass reads from the events: the one place they become model inputs. Training export and serving both
/// go through here, so a model is asked exactly what it was trained on.
pub struct Compiled {
    trace: Trace,
    segments: Vec<tandem_features::Segment>,
    graph: Graph,
    reconstructed: Option<tandem_engine::Ledger>,
    /// One entry per segment; None where no single project owns it, or it is longer than a model accepts.
    pub inputs: Vec<Option<SegmentInput>>,
    /// The quiet stretches near the person's acts, which no segment covers.
    pub quiet: Vec<SegmentInput>,
    /// When each task's agent ran. Empty unless this is a delegation pass.
    execution: crate::projection::Execution,
}

/// `delegation` is given for the delegation experiment, whose rules say what counted as execution.
pub fn compiled(
    events: &[Event],
    cutoff: i64,
    delegation: Option<&tandem_engine::Policy>,
) -> Compiled {
    let reconstructed = delegation.map(|rules| tandem_engine::compute(events, rules, cutoff));
    compile_trace(
        Trace::new(events),
        events,
        cutoff,
        delegation,
        reconstructed,
    )
}

fn compile_trace(
    mut trace: Trace,
    records: &[Event],
    cutoff: i64,
    delegation: Option<&tandem_engine::Policy>,
    reconstructed: Option<tandem_engine::Ledger>,
) -> Compiled {
    // A repeated ping can shift segment boundaries. Execution still uses the raw log.
    static STRICT: std::sync::LazyLock<tandem_engine::Policy> =
        std::sync::LazyLock::new(tandem_engine::Policy::strict);
    let tolerance = delegation.unwrap_or(&STRICT).evidence.liveness_tolerance_ms;
    let mut pings = HashMap::new();
    trace.observations.retain(|o| {
        if o.occurred_at_ms >= cutoff {
            return false;
        }
        if o.kind == tandem_features::ObsKind::Liveness
            && let Some(run) = &o.run_id
        {
            let key = (
                o.device_id,
                o.source_id.clone(),
                o.project_id,
                o.root_task_id.clone(),
                run.clone(),
            );
            if pings
                .get(&key)
                .is_some_and(|last| o.occurred_at_ms - last <= tolerance)
            {
                return false;
            }
            pings.insert(key, o.occurred_at_ms);
        }
        true
    });
    let runs = reconstructed.as_ref().map_or(&[][..], |l| &l.runs);
    let segments = tandem_features::segment_finalized(&trace, &SegmentOptions::default());
    let graph = tandem_features::build_graph(&trace, &GraphOptions::default(), None);
    let projection = Projection::new(records, &trace, &graph, cutoff, runs);
    let inputs = segments
        .iter()
        .enumerate()
        .map(|(index, segment)| {
            let next = segments.get(index + 1).map_or(cutoff, |s| s.start_ms);
            projection.input(segment, next, cutoff)
        })
        .collect::<Vec<_>>();
    let quiet = projection.quiet(&segments, &inputs, cutoff);
    let execution = projection.into_execution();
    Compiled {
        trace,
        segments,
        graph,
        reconstructed,
        inputs,
        quiet,
        execution,
    }
}

fn pass(
    user: Uuid,
    compiled: Compiled,
    cutoff: i64,
    model: Option<&dyn InferenceModel>,
) -> anyhow::Result<ShadowPass> {
    let Compiled {
        trace,
        segments,
        graph,
        reconstructed,
        inputs,
        quiet,
        execution,
    } = compiled;
    let ran = |input: &SegmentInput| -> &[(i64, i64)] {
        input
            .task_link
            .as_ref()
            .and_then(|task| execution.get(&(input.project, task.as_str().to_owned())))
            .map_or(&[], Vec::as_slice)
    };
    let baseline = BaselineModel::strict();
    let (mut release, mut fallback_reason) =
        select_release(model, baseline.release(), baseline.schema());
    let mut model = model.filter(|_| fallback_reason.is_none());

    let reach = crate::projection::reach(&trace, crate::projection::HUMAN_REACH_MS);
    let away = crate::projection::intervals(&trace, cutoff).away;
    // On a long history each of these is tens of megabytes, and nothing below reads them again.
    drop(trace);
    let graph = shadow_graph(graph, cutoff);
    // The second round only happens when a model failed: one release decides a whole ledger.
    let (estimates, limited) = loop {
        // The stored shadow policy credits human time only, like strict-v1. Delegation is its own pass under its
        // own policy id (7.1).
        let config = EstimatorConfig {
            policy: if reconstructed.is_some() {
                PolicyMode::DelegationInclusive
            } else {
                PolicyMode::Strict
            },
            ..EstimatorConfig::default()
        };
        let estimator = match model {
            Some(model) => Estimator::new(model, &baseline, Some(&release), config),
            None => Estimator::fallback_only(&baseline, config),
        };
        let mut estimates: Vec<EstimateSegment> = Vec::new();
        let (mut limited, mut failed) = (false, false);
        for (segment, input) in segments.iter().zip(&inputs) {
            // No one project means no owner, and 7.2 gives unowned time to nobody. A segment longer than the
            // crate's own limit is refused rather than shortened, because inventing a shorter stretch of
            // observed work is exactly the minting this pass must not do.
            let Some(input) = input else {
                // A segment of no length claims nothing, so it limits nothing either.
                limited |= segment.end_ms > segment.start_ms;
                continue;
            };
            let estimate = estimator.estimate(input);
            failed |= model_failed(&estimate);
            if estimate.status != EstimateStatus::Supported {
                limited = true;
            }
            let until = segment.end_ms.min(cutoff);
            claim(
                &mut estimates,
                &estimate,
                &reach,
                until,
                ran(input),
                reason_of(segment, input),
            );
        }
        // Without a model nothing could say anything about a stretch where nothing was recorded.
        if model.is_some() {
            for input in &quiet {
                let estimate = estimator.estimate(input);
                failed |= model_failed(&estimate);
                claim(
                    &mut estimates,
                    &estimate,
                    &reach,
                    estimate.end_ms,
                    ran(input),
                    Reason::QuietNearActivity,
                );
            }
        }
        if model.is_some() && failed {
            model = None;
            release = *baseline.release();
            fallback_reason = Some(FallbackReason::ModelError);
            continue;
        }
        break (estimates, limited);
    };
    let release_hex = release.fingerprint().to_string();
    drop((segments, inputs, quiet));

    // A lock or sleep takes human mass; the allocator leaves delegated mass alone.
    let mut gates: Vec<HardGate> = away
        .into_iter()
        .filter_map(|(from, to)| HardGate::absence(from, to).ok())
        .collect();
    // While the person was demonstrably working on one project, no other may take the same time, whether or not
    // that work was creditable.
    if let Some(ledger) = &reconstructed {
        gates.extend(ledger.spans.iter().filter_map(|s| {
            HardGate::new(
                s.span.start,
                s.span.end,
                GateKind::OccupiedElsewhere,
                Some(s.project),
            )
            .ok()
        }));
    }
    // One release for the whole ledger, attached before allocation so 6.5's "two releases in one ledger" is
    // impossible by construction rather than by convention.
    let Allocation {
        ledger, conflicts, ..
    } = allocate(
        user,
        cutoff,
        if reconstructed.is_some() {
            LanePolicy::DelegationInclusive
        } else {
            LanePolicy::Strict
        },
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
        graph,
        shadow: Shadow {
            conflicts: conflicts.iter().filter(|c| c.kind.blocks_credit()).count(),
            status,
            release_digest: release_hex,
            ledger,
            release,
            fallback_used: fallback_reason.is_some(),
            fallback_reason,
            synthetic: false,
        },
    })
}

fn model_failed(estimate: &SegmentEstimate) -> bool {
    estimate.reasons.iter().any(|reason| {
        matches!(
            reason,
            ReasonCode::ModelFailed
                | ReasonCode::ModelIncompatible
                | ReasonCode::ModelOutputRejected
        )
    })
}

/// What one estimate asks the allocator for, cut where the evidence changes so credit lands on the time that
/// supports it. The person's share goes only near something they did (up to `until`: neither quiet execution nor an
/// agent's own events add to that), the delegated share only while the linked task's agent ran, and the rest is
/// unknown.
fn claim(
    out: &mut Vec<EstimateSegment>,
    estimate: &SegmentEstimate,
    reach: &[(i64, i64)],
    until: i64,
    ran: &[(i64, i64)],
    reason: Reason,
) {
    use crate::projection::overlap;
    const WHOLE: i64 = 1_000_000;
    let (start, end) = (estimate.start_ms, estimate.end_ms);
    let near_end = until.min(end);
    let mut cuts = vec![start, end, near_end];
    for list in [reach, ran] {
        let from = list.partition_point(|&(_, to)| to <= start);
        for &(a, b) in list[from..].iter().take_while(|&&(a, _)| a < end) {
            cuts.extend([a, b]);
        }
    }
    cuts.retain(|at| (start..=end).contains(at));
    cuts.sort_unstable();
    cuts.dedup();
    let executing = i128::from(overlap(ran, start, end));
    let human = i64::from(estimate.eligible_human_ppm);
    let delegated = if executing == 0 {
        0
    } else {
        (i128::from(estimate.eligible_delegated_ppm) * i128::from(end - start) / executing) as i64
    };
    for pair in cuts.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let h = if a < near_end && overlap(reach, a, b) > 0 {
            human
        } else {
            0
        };
        let d = if overlap(ran, a, b) > 0 {
            delegated.min(WHOLE - h)
        } else {
            0
        };
        let unknown = (i64::from(estimate.unknown_ppm) + (human - h)).min(WHOLE - h - d);
        out.push(EstimateSegment {
            start_ms: a,
            end_ms: b,
            project: estimate.project,
            eligible_human_ppm: h as u32,
            eligible_delegated_ppm: d as u32,
            unknown_ppm: unknown.max(0) as u32,
            reason,
        });
    }
}

/// The closed-vocabulary reason that explains a segment's mass, chosen from what its window shows so the reason
/// column stays inside the engine's own list and never becomes free text.
fn reason_of(segment: &tandem_features::Segment, input: &SegmentInput) -> Reason {
    let features = &segment.span;
    let person =
        |feature| matches!(input.features.get(feature), Some(FeatureValue::Observed(v)) if v > 0.0);
    if features.human_input > 0 {
        Reason::HumanEdit
    } else if person(Feature::HumanPromptCount) {
        Reason::HumanPromptCompose
    } else if person(Feature::HumanTestCount) {
        Reason::HumanTest
    } else if features.human_ms + features.shared_ms > 0 {
        Reason::HumanActivity
    } else if features.agent_ms > 0 {
        Reason::AgentExecOnly
    } else {
        Reason::UnknownActor
    }
}

/// The graph as bounded counts. Edges are ordered by their stored key and folded to one row per pair and basis,
/// so neither the rows nor the digest can depend on how the graph happened to iterate.
fn shadow_graph(graph: Graph, cutoff: i64) -> ShadowGraph {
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
async fn write(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    pass: &ShadowPass,
    content: Vec<u8>,
    boundary: i64,
    inputs: &str,
    keep_edges: bool,
) -> anyhow::Result<i64> {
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
            fallback_reason, content_digest, synthetic_model)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, $20, $21)",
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
    .bind(pass.shadow.synthetic)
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

fn agent_only(events: &[Event], cutoff: i64) -> bool {
    let (mut prompt, mut run) = (false, false);
    for e in events
        .iter()
        .map(|e| &e.envelope)
        .filter(|e| e.occurred_at_ms < cutoff)
    {
        match (e.actor, e.event_type.as_str()) {
            (Actor::Human, "human.prompt.submit") => prompt = true,
            (Actor::Agent, "agent.run.start") => run = true,
            (_, "source.health" | "feature.record")
            | (Actor::Human, "human.intervention")
            | (
                Actor::Agent,
                "agent.run.end" | "agent.run.liveness" | "agent.tool.start" | "agent.tool.end"
                | "agent.wait.start" | "agent.wait.end" | "artifact.change" | "test.result"
                | "build.result",
            ) => {}
            _ => return false,
        }
    }
    prompt && run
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
    let releases = state.models.releases(user);
    let (pass, content) = tokio::task::spawn_blocking(move || {
        let bundle = releases.and_then(|r| {
            r.agent_only
                .filter(|_| agent_only(&events, cutoff))
                .or_else(|| r.primary.allows(Mode::Strict).then_some(r.primary))
        });
        let model = bundle
            .as_ref()
            .map(|b| b.model.as_ref() as &dyn InferenceModel);
        let mut pass = compute_owned(user, events, cutoff, model)?;
        pass.shadow.synthetic =
            !pass.shadow.fallback_used && bundle.as_ref().is_some_and(|b| !b.representative());
        // Hashing hundreds of thousands of graph edges must stay off the API threads too.
        let content = pass.content_digest();
        anyhow::Ok((pass, content))
    })
    .await??;
    let keep_edges = state.config.keep_graph_edges;
    write(tx, user, &pass, content, boundary, inputs, keep_edges).await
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
    pub synthetic_model: bool,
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
                r.release_digest, r.synthetic_model, coalesce(c.as_of, r.created_at) AS as_of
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
        synthetic_model: row.get("synthetic_model"),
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
    /// True when a signed model release decided. False means the figure is the fallback's, not a learned one (M42).
    pub learned_model: bool,
    /// The model was trained on made-up data: the figure shows the pipeline works and nothing about real work.
    pub synthetic_model: bool,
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
    /// Separate owner-only calibrated estimate, never official credit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calibrated_time: Option<crate::time_learning::CalibratedTime>,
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
    /// The delegation experiment under the loaded model, computed when you ask and never stored. Null when no
    /// model that covers delegation is loaded, or no events are retained.
    pub delegated: Option<DelegatedFigure>,
}

/// A model's reading that also counts observed agent work on tasks you directed and later looked at.
#[derive(Serialize, ToSchema)]
pub struct DelegatedFigure {
    pub policy_id: &'static str,
    pub metric_definition: &'static str,
    pub status: &'static str,
    pub total_milliseconds: i64,
    pub human_milliseconds: i64,
    pub delegated_milliseconds: i64,
    pub owned_milliseconds: i64,
    pub release_digest: String,
    pub learned_model: bool,
    pub synthetic_model: bool,
    pub fallback_reason: Option<&'static str>,
    /// Everything up to this instant was read.
    pub as_of: String,
    /// The earliest retained event. Time before it is not in this figure.
    pub covered_from: String,
    /// Older events exist than one request reads, so earlier time is missing from this figure.
    pub partial: bool,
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
    /// Older events exist than one request reads, so earlier time is missing from this figure.
    pub partial: bool,
}

/// What decides whether a cached experimental figure is still the right one: the member's evidence revision (any
/// added or removed event moves it), the instant read up to, and the rules or model used.
#[derive(Clone, PartialEq, Eq)]
pub struct Stamp {
    revision: i64,
    cutoff_ms: i64,
    rules: String,
}

/// No open run, allowance or evaluation window reaches further than this past the last event, so after it the
/// cutoff stops mattering and the figure stays cached until the events change.
const SETTLED_MS: i64 = 2 * DAY_MS;
const CUTOFF_STEP_MS: i64 = 60_000;

/// One request's stamp, or None when the member has no events. Two index reads, however long the history.
async fn stamp(state: &AppState, user: Uuid, rules: String) -> anyhow::Result<Option<Stamp>> {
    let (revision, last_ms): (i64, Option<i64>) = sqlx::query_as(
        "SELECT COALESCE((SELECT revision FROM evidence_revisions WHERE user_id = $1), 0),
                (SELECT max(occurred_at_ms) FROM tandem_uncontested_events WHERE user_id = $1)",
    )
    .bind(user)
    .fetch_one(&state.db)
    .await?;
    let Some(last_ms) = last_ms else {
        return Ok(None);
    };
    Ok(Some(Stamp {
        revision,
        cutoff_ms: cutoff(Utc::now().timestamp_millis(), last_ms),
        rules,
    }))
}

/// Never ahead of the request: the minute just begun, or just past the newest event when that is later.
fn cutoff(now: i64, last_ms: i64) -> i64 {
    let begun = now - now.rem_euclid(CUTOFF_STEP_MS);
    begun
        .max(last_ms.saturating_add(1).min(now))
        .min(last_ms.saturating_add(SETTLED_MS))
}

/// The most recent events an on-request estimate reads. A model pass holds about 8 KB for each, so this bounds one
/// request near 400 MB and a few seconds; the figure says how far back it reached.
const EXPERIMENTAL_EVENTS: i64 = 50_000;

/// The newest events, and whether older ones were left out. One statement, so they are one snapshot; it is never
/// older than the stamp asked for, and anything newer moves the revision.
async fn retained(state: &AppState, user: Uuid) -> anyhow::Result<(Vec<DbJson<Envelope>>, bool)> {
    let mut rows: Vec<DbJson<Envelope>> = sqlx::query_scalar(
        "SELECT envelope FROM tandem_uncontested_events WHERE user_id = $1 ORDER BY occurred_at_ms DESC LIMIT $2",
    )
    .bind(user)
    .bind(EXPERIMENTAL_EVENTS + 1)
    .fetch_all(&state.db)
    .await?;
    let partial = rows.len() as i64 > EXPERIMENTAL_EVENTS;
    rows.truncate(EXPERIMENTAL_EVENTS as usize);
    Ok((rows, partial))
}

fn parse(rows: Vec<DbJson<Envelope>>) -> anyhow::Result<Vec<Event>> {
    Ok(rows
        .into_iter()
        .map(|DbJson(row)| Event::check(row))
        .collect::<Result<_, _>>()?)
}

/// A prior estimate kept for later range reads.
pub struct Prior {
    estimate: tandem_engine::prior::PriorEstimate,
    partial: bool,
}

impl Weigh for Prior {
    fn weight(&self) -> usize {
        self.estimate.span_count()
    }
}

/// A delegation pass kept for later range reads.
pub struct Delegated {
    shadow: Shadow,
    covered_from_ms: i64,
    partial: bool,
}

impl Weigh for Delegated {
    fn weight(&self) -> usize {
        self.shadow.ledger.spans.len()
    }
}

/// Experimental figures, computed only for members who ask. Nothing in reconciliation touches this.
pub struct ExperimentalCache {
    pub estimates: Cache<Stamp, Prior>,
    pub delegated: Cache<Stamp, Delegated>,
}

impl Default for ExperimentalCache {
    fn default() -> Self {
        // 256 members, a few hundred thousand spans each way, and one computation of each kind at a time: a model
        // pass over the most events a request reads holds about 400 MB.
        ExperimentalCache {
            estimates: Cache::new(256, 400_000, 1),
            delegated: Cache::new(256, 400_000, 1),
        }
    }
}

pub const DELEGATED_POLICY_ID: &str = "learned-delegated-v1";
pub const DELEGATED_METRIC: &str = "experimental_learned_delegated_time_estimate";

async fn delegated(
    state: &AppState,
    user: Uuid,
    project: Option<Uuid>,
    window: Span,
) -> anyhow::Result<Option<DelegatedFigure>> {
    let Some(bundle) = serving(state, user, Mode::DelegationInclusive) else {
        return Ok(None);
    };
    let published = state.config.policy.clone();
    let rules = format!("{} {}", bundle.manifest_digest, published.id);
    let Some(stamp) = stamp(state, user, rules).await? else {
        return Ok(None);
    };
    let cutoff = stamp.cutoff_ms;
    let synthetic = !bundle.representative();
    let found = state
        .experimental
        .delegated
        .get(user, stamp, || async move {
            let (rows, partial) = retained(state, user).await?;
            tokio::task::spawn_blocking(move || -> anyhow::Result<Delegated> {
                let events = parse(rows)?;
                let covered_from_ms = events
                    .iter()
                    .map(|e| e.envelope.occurred_at_ms)
                    .min()
                    .unwrap_or(cutoff);
                let mut shadow =
                    compute_delegated(user, &events, cutoff, bundle.model.as_ref(), &published)?
                        .shadow;
                shadow.synthetic = !shadow.fallback_used && synthetic;
                Ok(Delegated {
                    shadow,
                    covered_from_ms,
                    partial,
                })
            })
            .await?
        })
        .await?;
    let totals = found.shadow.ledger.totals(project, window);
    let at = |ms: i64| {
        DateTime::from_timestamp_millis(ms)
            .unwrap_or_default()
            .to_rfc3339_opts(SecondsFormat::Secs, true)
    };
    Ok(Some(DelegatedFigure {
        policy_id: DELEGATED_POLICY_ID,
        metric_definition: DELEGATED_METRIC,
        status: found.shadow.status,
        total_milliseconds: totals.credit_ms,
        human_milliseconds: totals.human_ms,
        delegated_milliseconds: totals.delegated_ms,
        owned_milliseconds: totals.owned_ms,
        release_digest: found.shadow.release_digest.clone(),
        learned_model: !found.shadow.fallback_used,
        synthetic_model: found.shadow.synthetic,
        fallback_reason: found.shadow.fallback_reason.map(FallbackReason::as_str),
        as_of: at(found.shadow.ledger.cutoff_ms),
        covered_from: at(found.covered_from_ms),
        partial: found.partial,
    }))
}

async fn estimate(
    state: &AppState,
    user: Uuid,
    project: Option<Uuid>,
    window: Span,
) -> anyhow::Result<Option<Estimate>> {
    let published = state.config.policy.clone();
    let rules = format!("{} {}", tandem_engine::prior::VERSION, published.id);
    let Some(stamp) = stamp(state, user, rules).await? else {
        return Ok(None);
    };
    let cutoff = stamp.cutoff_ms;
    let found = state
        .experimental
        .estimates
        .get(user, stamp, || async move {
            let (rows, partial) = retained(state, user).await?;
            // A long history is real CPU work, so it stays off the threads that serve requests.
            tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
                Ok(Prior {
                    estimate: tandem_engine::prior::estimate(
                        user,
                        &parse(rows)?,
                        &published,
                        cutoff,
                    )?,
                    partial,
                })
            })
            .await?
        })
        .await?;
    let Some(from) = found
        .estimate
        .covered_from_ms
        .and_then(DateTime::from_timestamp_millis)
    else {
        return Ok(None);
    };
    let parts = found.estimate.breakdown(project, window);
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
        partial: found.partial,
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

/// A stored figure from an earlier release is recomputed when its owner next looks, so loading a new model does
/// not recompute anyone who never asks. A pass the model itself failed is left as it is rather than retried.
/// Notes that the member opened their experiments. If they had not for a while, the stored one was left behind,
/// so their history is queued to be replayed in full.
pub(crate) async fn wake(state: &AppState, user: Uuid) -> sqlx::Result<()> {
    let Some(idle) = state.config.experiments_idle_after else {
        return Ok(());
    };
    let mut tx = state.db.begin().await?;
    let away: bool = sqlx::query_scalar(
        "SELECT coalesce(experiments_seen_at <= now() - $2 * interval '1 second', true)
         FROM users WHERE id = $1 FOR UPDATE",
    )
    .bind(user)
    .bind(idle.as_secs() as i64)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("UPDATE users SET experiments_seen_at = now() WHERE id = $1")
        .bind(user)
        .execute(&mut *tx)
        .await?;
    if away {
        sqlx::query("DELETE FROM reconcile_checkpoints WHERE user_id = $1")
            .bind(user)
            .execute(&mut *tx)
            .await?;
        crate::reconcile::mark_dirty(state, &mut tx, user).await?;
    }
    tx.commit().await
}

async fn refresh_stale(state: &AppState, user: Uuid, revision: &Revision) -> sqlx::Result<()> {
    let Some(releases) = state
        .models
        .releases(user)
        .filter(|r| r.primary.allows(Mode::Strict))
    else {
        return Ok(());
    };
    let outdated = match revision.fallback_reason.as_deref() {
        None => {
            revision.release_digest != releases.primary.release.fingerprint().to_string()
                && releases
                    .agent_only
                    .is_none_or(|b| revision.release_digest != b.release.fingerprint().to_string())
        }
        Some(reason) => reason == FallbackReason::NoRelease.as_str(),
    };
    if outdated {
        let mut tx = state.db.begin().await?;
        crate::reconcile::mark_dirty(state, &mut tx, user).await?;
        tx.commit().await?;
    }
    Ok(())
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
    let (mut tx, ledger) = crate::time::snapshot(&state, user).await?;
    let strict =
        crate::time::time_result(&mut tx, user, query.project, &visible, window, &ledger).await?;
    tx.commit().await?;
    wake(&state, user).await?;
    let stored = read(&state, user).await.map_err(crate::time::internal)?;
    if let Some(revision) = &stored {
        refresh_stale(&state, user, revision).await?;
    }
    let calibrated_time = match stored.as_ref() {
        Some(r) if !r.fallback_used => {
            crate::time_learning::estimate(&state.db, r, query.project, window).await?
        }
        _ => None,
    };
    let learned = match stored {
        Some(revision) => {
            Some(figure(&revision, query.project, window).map_err(crate::time::internal)?)
        }
        None => None,
    };
    let estimate = estimate(&state, user, query.project, window)
        .await
        .map_err(crate::time::internal)?;
    let delegated = delegated(&state, user, query.project, window)
        .await
        .map_err(crate::time::internal)?;
    Ok(Json(Experimental {
        calibrated_time,
        estimate,
        delegated,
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
pub const NOTICE: &str = "The learned figures and the estimate are experiments on your own data. Each is \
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
            synthetic_model: revision.synthetic_model,
            fallback_reason: revision.fallback_reason.clone(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let schema = FeatureSchema::current();
        let (release, reason) = select_release(None, &baseline(), &schema);
        assert_eq!(release, baseline());
        assert_eq!(reason, Some(FallbackReason::NoRelease));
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

    const M: i64 = 60_000;
    const T0: i64 = 1_700_000_000_000;

    /// One event from one device, with whatever else the envelope should carry.
    fn event(
        n: u128,
        device: u128,
        at: i64,
        kind: &str,
        actor: &str,
        payload: serde_json::Value,
        extra: serde_json::Value,
    ) -> Event {
        let mut event = serde_json::json!({
            "schema_version": 1, "event_id": Uuid::from_u128(n), "device_id": Uuid::from_u128(device),
            "boot_id": Uuid::from_u128(7), "source_id": "vscode", "source_version": "1.0.0", "sequence": n as u64,
            "event_type": kind, "actor": actor, "actor_basis": "observed_interaction",
            "project_basis": "workspace", "project_id": Uuid::from_u128(4), "occurred_at_ms": at,
            "payload": payload,
        });
        for (key, value) in extra.as_object().unwrap() {
            event[key] = value.clone();
        }
        Event::parse(&event).unwrap()
    }

    fn typing(n: u128, at: i64, extra: serde_json::Value) -> Event {
        let mut extra = extra;
        extra["duration_ms"] = serde_json::json!(10_000);
        let payload = serde_json::json!({"surface": "editor", "activity": "edit"});
        event(n, 1, at, "human.activity.span", "human", payload, extra)
    }

    /// A prompt and a run of `minutes` for one task.
    fn run(n: u128, at: i64, minutes: i64, task: &str) -> Vec<Event> {
        let tags = serde_json::json!({"root_task_id": task, "run_id": format!("run-{task}")});
        let mut out = vec![event(
            n,
            1,
            at,
            "human.prompt.submit",
            "human",
            serde_json::json!({"turn_id": task}),
            serde_json::json!({"root_task_id": task}),
        )];
        let agent = |n: u128, at: i64, kind: &str, payload: serde_json::Value| {
            event(n, 1, at, kind, "agent", payload, tags.clone())
        };
        out.push(agent(
            n + 1,
            at + 1_000,
            "agent.run.start",
            serde_json::json!({"harness": "claude"}),
        ));
        for minute in 1..minutes {
            out.push(agent(
                n + 1 + minute as u128,
                at + minute * M,
                "agent.run.liveness",
                serde_json::json!({}),
            ));
        }
        out.push(agent(
            n + 1 + minutes as u128,
            at + minutes * M,
            "agent.run.end",
            serde_json::json!({"status": "completed"}),
        ));
        out
    }

    #[test]
    fn the_cutoff_is_never_ahead_of_the_request() {
        let now = T0 + 90_500;
        // A quiet account reads up to the minute just begun.
        assert_eq!(cutoff(now, now - 60 * M), now - now % M);
        // An event from this minute is included without reaching past now.
        assert_eq!(cutoff(now, now - 100), now - 99);
        // A device clock running ahead does not move the cutoff past the request.
        assert_eq!(cutoff(now, now + 5_000), now);
        // Long after the last event the cutoff stops moving.
        assert_eq!(cutoff(now, now - 3 * DAY_MS), now - 3 * DAY_MS + SETTLED_MS);
    }

    #[test]
    fn credit_lands_only_on_the_time_that_supports_it() {
        let input = SegmentInput::new(0, 100_000, Uuid::from_u128(4));
        let estimate = SegmentEstimate {
            eligible_human_ppm: 500_000,
            eligible_delegated_ppm: 200_000,
            unknown_ppm: 100_000,
            ..SegmentEstimate::unavailable(&input, baseline())
        };
        let mut out = Vec::new();
        claim(
            &mut out,
            &estimate,
            &[(0, 40_000)],
            100_000,
            &[(60_000, 100_000)],
            Reason::HumanEdit,
        );
        let at: Vec<_> = out
            .iter()
            .map(|s| {
                (
                    s.start_ms,
                    s.end_ms,
                    s.eligible_human_ppm,
                    s.eligible_delegated_ppm,
                    s.unknown_ppm,
                )
            })
            .collect();
        assert_eq!(
            at,
            [
                (0, 40_000, 500_000, 0, 100_000),
                (40_000, 60_000, 0, 0, 600_000),
                (60_000, 100_000, 0, 500_000, 500_000),
            ],
            "nothing past the reach is the person's, and the agent's share sits where it ran"
        );
    }

    #[test]
    fn a_quiet_piece_may_be_estimated_and_was_not_observed() {
        let events = [
            typing(1, T0, serde_json::json!({})),
            typing(2, T0 + 5 * M, serde_json::json!({})),
        ];
        let compiled = compiled(&events, T0 + 60 * M, None);
        assert!(!compiled.quiet.is_empty());
        for piece in &compiled.quiet {
            assert_eq!(piece.coverage.observed_ppm, 0);
            assert_eq!(piece.admissible_ppm, 1_000_000);
        }
    }

    #[test]
    fn agent_only_requires_both_actors_and_excludes_other_observations_before_cutoff() {
        let mut events = run(100, T0, 3, "a");
        assert!(!agent_only(&events[1..], T0 + M));
        assert!(!agent_only(&events, T0 + 1000));
        events.push(event(
            150,
            1,
            T0 + 2 * M,
            "agent.wait.end",
            "agent",
            serde_json::json!({}),
            serde_json::json!({"run_id":"run-a","root_task_id":"a"}),
        ));
        events.push(typing(200, T0 + 4 * M, serde_json::json!({})));
        assert!(agent_only(&events, T0 + 4 * M));
        assert!(!agent_only(&events, T0 + 5 * M));
    }

    #[test]
    fn repeated_pings_do_not_reshape_the_model_trace() {
        let mut events = run(100, T0, 3, "a");
        let repeat = |id, delay, task| {
            event(
                id,
                1,
                T0 + M + delay,
                "agent.run.liveness",
                "agent",
                serde_json::json!({}),
                serde_json::json!({"root_task_id": task, "run_id": format!("run-{task}")}),
            )
        };
        events.push(repeat(200, 100, "b"));
        events.push(repeat(201, 6000, "a"));
        let expected = compiled(&events, T0 + 4 * M, None);
        assert_eq!(expected.trace.observations.len(), events.len());
        events.push(repeat(202, 200, "a"));
        events.reverse();
        for policy in [None, Some(&tandem_engine::Policy::strict())] {
            let pass = compiled(&events, T0 + 4 * M, policy);
            assert_eq!(pass.trace.observations, expected.trace.observations);
        }
    }

    #[test]
    fn one_tasks_runtime_is_not_anothers() {
        let mut events = run(100, T0, 5, "a");
        events.extend(run(200, T0 + 30 * M, 5, "b"));
        let rules = tandem_engine::Policy::delegated();
        let compiled = compiled(&events, T0 + 120 * M, Some(&rules));
        let project = Uuid::from_u128(4);
        let ran = |task: &str| &compiled.execution[&(project, task.to_owned())];
        assert!(ran("a").iter().all(|&(_, to)| to <= T0 + 5 * M));
        assert!(ran("b").iter().all(|&(from, _)| from >= T0 + 30 * M));
        for input in compiled.inputs.iter().flatten() {
            let linked_to_a = input.task_link.as_ref().is_some_and(|t| t.as_str() == "a");
            assert!(
                !(linked_to_a && input.start_ms >= T0 + 30 * M && input.execution_ppm > 0),
                "task a is not executing while only task b's agent runs"
            );
        }
    }

    #[test]
    fn coming_back_to_the_keyboard_is_not_looking_at_the_result() {
        let evaluated = |later: Event| {
            let mut events = run(100, T0, 5, "a");
            events.push(event(
                150,
                1,
                T0 + 2 * M + 1,
                "artifact.change",
                "agent",
                serde_json::json!({"category": "source", "resource": "file-1"}),
                serde_json::json!({"root_task_id": "a", "run_id": "run-a"}),
            ));
            events.push(later);
            let rules = tandem_engine::Policy::delegated();
            compiled(&events, T0 + 120 * M, Some(&rules))
                .inputs
                .iter()
                .flatten()
                .any(|i| i.features.value(tandem_inference::Feature::TaskEvaluated) == Some(1.0))
        };
        assert!(
            !evaluated(typing(300, T0 + 8 * M, serde_json::json!({}))),
            "typing that names no task and no file says nothing about the result"
        );
        assert!(
            evaluated(event(
                300,
                1,
                T0 + 8 * M,
                "artifact.change",
                "human",
                serde_json::json!({"category": "source", "resource": "file-1"}),
                serde_json::json!({"root_task_id": "a"}),
            )),
            "changing the file the agent changed does"
        );
    }

    #[test]
    fn device_states_do_not_end_each_other() {
        let state = |n: u128, device: u128, at: i64, state: &str| {
            let payload = serde_json::json!({"state": state});
            event(
                n,
                device,
                at,
                "presence.change",
                "unknown",
                payload,
                serde_json::json!({}),
            )
        };
        let away =
            |events: &[Event]| crate::projection::intervals(&Trace::new(events), T0 + 120 * M).away;
        // Waking from sleep does not undo a pause.
        assert_eq!(
            away(&[
                state(1, 1, T0, "pause"),
                state(2, 1, T0 + M, "suspend"),
                state(3, 1, T0 + 2 * M, "resume"),
                state(4, 1, T0 + 9 * M, "unpause"),
            ]),
            [(T0, T0 + 9 * M)]
        );
        // A locked laptop is not absence while the person is at another machine.
        assert_eq!(
            away(&[
                state(1, 1, T0, "lock"),
                state(2, 2, T0, "active"),
                state(3, 2, T0 + 5 * M, "active"),
                state(4, 1, T0 + 6 * M, "unlock"),
            ]),
            []
        );
        // And what that machine said goes stale once it falls silent.
        assert_eq!(
            away(&[
                state(1, 1, T0, "lock"),
                state(2, 2, T0, "active"),
                state(3, 1, T0 + 60 * M, "unlock"),
            ]),
            [(T0 + crate::projection::HUMAN_REACH_MS, T0 + 60 * M)]
        );
    }
}
