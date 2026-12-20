// SPDX-License-Identifier: AGPL-3.0-only
//! Calibration, release metrics and the abstention rule (PRD v4 9.2, 9.3, 9.4, 6.5).
//!
//! Three things live here. An isotonic regression and a temperature scale, both fitted on duration-weighted
//! examples. A set of metrics that judges a frozen release against labels somebody else adjudicated, with
//! cluster-bootstrapped intervals because examples from one builder are not independent. And the selective
//! rule that sends a thin or unsure segment back to the approved fallback instead of trusting a number.
//!
//! Every fitted value is rounded to six decimals and serialized as JSON, so a calibration artifact has one
//! byte sequence and therefore one digest.

use rand_chacha::ChaCha8Rng;
use rand_core::{RngCore, SeedableRng};
use serde::{Deserialize, Serialize};

use crate::digest::{Digest, DigestBuilder};
use crate::estimate::{MassBreakdown, PPM_UNIT, StateClass};
use crate::interval::{self, Interval};
use crate::model::{InferenceError, InferenceModel};
use crate::release::ReleaseId;
use crate::segment::{Feature, SegmentInput};

/// Longest segment an example may cover, so a float sum cannot drift with an unbounded window.
pub const MAX_EXAMPLE_MS: i64 = 86_400_000;
pub const MAX_EXAMPLES: usize = 100_000;
pub const MAX_ISO_BLOCKS: usize = 4096;
pub const MAX_BINS: usize = 100;
pub const MAX_BOOTSTRAP_REPLICATES: usize = 5000;

/// The range a fitted temperature may hold. Outside it, one artifact could turn a probability into a step.
pub const MIN_TEMPERATURE: f64 = 0.05;
pub const MAX_TEMPERATURE: f64 = 20.0;

/// One calibration transform.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CalibrationMap {
    /// Monotone step function fitted by pool-adjacent-violators.
    Isotonic {
        /// Right edge of each block, ascending, each within `(0, 1)`. One fewer than `values`.
        thresholds: Vec<f64>,
        /// Value for `p <= thresholds[0]`, then for each following block.
        values: Vec<f64>,
    },
    /// Logistic rescaling by one learned temperature: above 1.0 the model is flattened toward
    /// its base rate, below 1.0 it is sharpened.
    Temperature { scale: f64 },
}

/// A fitted, frozen calibration. This is the `calibration.json` artifact of a release.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Calibration {
    pub schema_version: u32,
    /// What the calibration was fitted to, so a re-fit on different labels gets a different id.
    pub target: CalibrationTarget,
    /// The maps, applied in order.
    pub maps: Vec<CalibrationMap>,
    /// How many examples the fit saw. Zero means no adjustment, not a bug.
    pub example_count: usize,
    /// Sum of example durations in milliseconds, the weight the fit minimized.
    pub weight_total_ms: i64,
}

/// Which probability a map adjusts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CalibrationTarget {
    /// The credited mass, so it matches the adjudicated rate of creditable time.
    CreditedMass,
    /// The eligible-human mass on its own.
    EligibleHumanMass,
}

impl Calibration {
    pub const SCHEMA_VERSION: u32 = 1;

    /// A calibration that changes nothing, for a release that has not been calibrated yet.
    pub fn identity(target: CalibrationTarget) -> Self {
        Calibration {
            schema_version: Self::SCHEMA_VERSION,
            target,
            maps: Vec::new(),
            example_count: 0,
            weight_total_ms: 0,
        }
    }

    pub fn from_json(bytes: &[u8]) -> Result<Self, crate::strict_json::JsonError> {
        crate::strict_json::from_slice(bytes)
    }

    pub fn to_json(&self) -> Vec<u8> {
        crate::strict_json::canonical(self)
    }

    pub fn digest(&self) -> Digest {
        Digest::sha256(&self.to_json())
    }

    /// Whether an artifact may be loaded at all. Shape checks only: it is what stands between a hand
    /// edited file and a silent change in behaviour.
    pub fn valid(&self) -> bool {
        if self.schema_version != Self::SCHEMA_VERSION || self.maps.len() > 4 {
            return false;
        }
        self.maps.iter().all(|map| match map {
            CalibrationMap::Isotonic { thresholds, values } => {
                !thresholds.is_empty()
                    && values.len() == thresholds.len() + 1
                    && values.len() <= MAX_ISO_BLOCKS
                    && thresholds.windows(2).all(|w| w[0] < w[1])
                    && thresholds.iter().all(|t| (0.0..=1.0).contains(t))
                    && values.windows(2).all(|w| w[1] >= w[0])
                    && values.iter().all(|v| (0.0..=1.0).contains(v))
            }
            CalibrationMap::Temperature { scale } => {
                *scale >= MIN_TEMPERATURE && *scale <= MAX_TEMPERATURE
            }
        })
    }

    /// Apply the maps in order. The result stays inside the unit interval by construction.
    pub fn apply(&self, probability: f64) -> f64 {
        let mut value = clamp01(probability);
        for map in &self.maps {
            value = match map {
                CalibrationMap::Isotonic { thresholds, values } => {
                    apply_isotonic(thresholds, values, value)
                }
                CalibrationMap::Temperature { scale } => apply_temperature(*scale, value),
            };
        }
        value
    }

    /// Rescale two credited masses so they total the calibrated credit. The split between them is kept,
    /// which is the documented behaviour when a map moves a summed figure.
    pub fn apply_masses(&self, human: f64, delegated: f64) -> (f64, f64) {
        let credited = clamp01(human) + clamp01(delegated);
        if credited <= 0.0 {
            return (0.0, 0.0);
        }
        let factor = self.apply(credited.min(1.0)) / credited;
        (clamp01(human * factor), clamp01(delegated * factor))
    }
}

/// A tree ensemble with its calibration, which is what a release serves. The map moves the creditable mass;
/// the other classes are rescaled into what is left, so one segment still totals one.
#[derive(Clone, Debug)]
pub struct Calibrated {
    tree: crate::tree::TreeEnsemble,
    calibration: Calibration,
}

impl Calibrated {
    pub fn new(tree: crate::tree::TreeEnsemble, calibration: Calibration) -> Option<Self> {
        calibration
            .valid()
            .then_some(Calibrated { tree, calibration })
    }

    pub fn tree(&self) -> &crate::tree::TreeEnsemble {
        &self.tree
    }

    pub fn adjust(&self, raw: MassBreakdown) -> MassBreakdown {
        use StateClass::{Absence, EligibleDelegated, EligibleHuman, Routine, Unknown, Unrelated};
        if self.calibration.maps.is_empty() {
            return raw;
        }
        let (human, delegated) = self
            .calibration
            .apply_masses(raw.get(EligibleHuman), raw.get(EligibleDelegated));
        let rest = [Routine, Unrelated, Unknown, Absence];
        let held: f64 = rest.iter().map(|class| raw.get(*class)).sum();
        let left = (1.0 - human - delegated).max(0.0);
        let mut out = raw;
        out.set(EligibleHuman, human);
        out.set(EligibleDelegated, delegated);
        for class in rest {
            let share = if held > 0.0 {
                raw.get(class) / held
            } else if class == Unknown {
                1.0
            } else {
                0.0
            };
            out.set(class, left * share);
        }
        out
    }
}

impl InferenceModel for Calibrated {
    fn release(&self) -> &ReleaseId {
        self.tree.release()
    }

    fn feature_schema_version(&self) -> u32 {
        self.tree.feature_schema_version()
    }

    fn required_features(&self) -> &[Feature] {
        self.tree.required_features()
    }

    fn predict(&self, input: &SegmentInput) -> Result<MassBreakdown, InferenceError> {
        self.tree.predict(input).map(|raw| self.adjust(raw))
    }
}

fn clamp01(value: f64) -> f64 {
    if !value.is_finite() {
        return 0.0;
    }
    value.clamp(0.0, 1.0)
}

fn apply_isotonic(thresholds: &[f64], values: &[f64], p: f64) -> f64 {
    if values.is_empty() {
        return p;
    }
    // `thresholds[i]` is the right edge of the block whose value is `values[i]`; the last block has none.
    let block = thresholds.partition_point(|&edge| edge < p);
    values[block.min(values.len() - 1)]
}

fn apply_temperature(scale: f64, p: f64) -> f64 {
    let scale = scale.clamp(MIN_TEMPERATURE, MAX_TEMPERATURE);
    let q = p.clamp(1e-12, 1.0 - 1e-12);
    let logit = (q / (1.0 - q)).ln();
    1.0 / (1.0 + (-logit / scale).exp())
}

/// Round to six decimals, so a reported fit and the artifact that produced it agree exactly.
fn round6(value: f64) -> f64 {
    (value * 1e6).round() / 1e6
}

/// One labeled example: what the model said, what the labels said, and how long the time was.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Example {
    pub predicted: f64,
    pub label: bool,
    /// The example's duration in milliseconds. Zero weight means the example cannot move a fit.
    pub weight_ms: i64,
}

impl Example {
    /// A non-finite prediction is not clamped into usefulness: it is a caller bug, so it is refused.
    pub fn new(predicted: f64, label: bool, weight_ms: i64) -> Option<Self> {
        predicted.is_finite().then_some(Example {
            predicted: clamp01(predicted),
            label,
            weight_ms: weight_ms.clamp(0, MAX_EXAMPLE_MS),
        })
    }
}

#[derive(Clone, Copy, Debug)]
struct Block {
    positive_ms: f64,
    weight: f64,
    len: usize,
}

impl Block {
    fn rate(self) -> f64 {
        if self.weight <= 0.0 {
            return 0.0;
        }
        self.positive_ms / self.weight
    }
}

/// Weighted pool-adjacent-violators isotonic regression (9.2, 9.4).
///
/// Examples are sorted by prediction, ties broken by caller order, so the fit does not depend on an
/// unstable sort. Returns `(thresholds, values, weighted mean squared error)`; a [`Calibration`] of
/// [`CalibrationMap::Isotonic`] applies that pair.
pub fn isotonic_fit(examples: &[Example]) -> Option<(Vec<f64>, Vec<f64>, f64)> {
    if examples.is_empty() || examples.len() > MAX_EXAMPLES {
        return None;
    }
    let mut order: Vec<usize> = (0..examples.len()).collect();
    order.sort_by(|&a, &b| {
        examples[a]
            .predicted
            .partial_cmp(&examples[b].predicted)
            .unwrap_or(core::cmp::Ordering::Equal)
            .then(a.cmp(&b))
    });

    let mut blocks: Vec<Block> = Vec::with_capacity(examples.len());
    // A block's edge is rounded up, so every example inside it still falls at or below it.
    let edge = |p: f64| (p * 1e6).ceil() / 1e6;
    let mut previous = None;
    for &index in &order {
        let example = examples[index];
        let weight = example.weight_ms as f64;
        let positive_ms = if example.label { weight } else { 0.0 };
        // Equal scores cannot be told apart by a map, so they share a block before any pooling.
        let key = edge(example.predicted);
        match blocks.last_mut() {
            Some(last) if previous == Some(key) => {
                last.positive_ms += positive_ms;
                last.weight += weight;
                last.len += 1;
            }
            _ => blocks.push(Block {
                positive_ms,
                weight,
                len: 1,
            }),
        }
        previous = Some(key);
        while blocks.len() > 1 && blocks[blocks.len() - 2].rate() > blocks[blocks.len() - 1].rate()
        {
            let last = blocks.pop()?;
            let prev = blocks.last_mut()?;
            prev.positive_ms += last.positive_ms;
            prev.weight += last.weight;
            prev.len += last.len;
        }
    }
    if blocks.len() > MAX_ISO_BLOCKS {
        return None;
    }

    let mut thresholds = Vec::with_capacity(blocks.len());
    let mut values = Vec::with_capacity(blocks.len());
    let mut fitted = vec![0.0f64; order.len()];
    let mut cursor = 0usize;
    for block in &blocks {
        let rate = round6(block.rate());
        for slot in &mut fitted[cursor..cursor + block.len] {
            *slot = rate;
        }
        cursor += block.len;
        thresholds.push(edge(examples[order[cursor - 1]].predicted));
        values.push(rate);
    }
    thresholds.pop();

    let mut mse = 0.0f64;
    let mut weight_total = 0.0f64;
    for (slot, &index) in order.iter().enumerate() {
        let example = examples[index];
        let target = if example.label { 1.0 } else { 0.0 };
        mse += example.weight_ms as f64 * (target - fitted[slot]) * (target - fitted[slot]);
        weight_total += example.weight_ms as f64;
    }
    if weight_total <= 0.0 {
        return None;
    }
    Some((thresholds, values, mse / weight_total))
}

/// Temperature scaling by golden-section search over weighted log loss (9.4). An overconfident
/// model comes back with a scale above 1.0, which pulls every prediction toward the base rate.
///
/// Returns `(scale, log loss, brier)`. The search has a fixed iteration cap and the scale is clamped, so a
/// degenerate label set cannot produce an infinite or step-function map.
pub fn temperature_fit(examples: &[Example]) -> Option<(f64, f64, f64)> {
    if examples.is_empty() || examples.len() > MAX_EXAMPLES {
        return None;
    }
    let weight_total: i64 = examples.iter().map(|e| e.weight_ms).sum();
    if weight_total <= 0 {
        return None;
    }
    let weight = weight_total as f64;
    let loss = |scale: f64| {
        let mut total = 0.0f64;
        for example in examples {
            let q = apply_temperature(scale, example.predicted).clamp(1e-15, 1.0 - 1e-15);
            let target = if example.label { 1.0 } else { 0.0 };
            total +=
                example.weight_ms as f64 * -(target * q.ln() + (1.0 - target) * (1.0 - q).ln());
        }
        total / weight
    };
    // The golden ratio conjugate: each step discards 38.2 percent of the bracket.
    let gr = (5.0f64.sqrt() - 1.0) / 2.0;
    let (mut a, mut b) = (MIN_TEMPERATURE, MAX_TEMPERATURE);
    let mut c = b - gr * (b - a);
    let mut d = a + gr * (b - a);
    let (mut fc, mut fd) = (loss(c), loss(d));
    for _ in 0..64 {
        if fc < fd {
            b = d;
            d = c;
            fd = fc;
            c = b - gr * (b - a);
            fc = loss(c);
        } else {
            a = c;
            c = d;
            fc = fd;
            d = a + gr * (b - a);
            fd = loss(d);
        }
        if (b - a) < 1e-3 {
            break;
        }
    }
    let scale = round6((a + b) / 2.0);
    let mut brier = 0.0f64;
    for example in examples {
        let target = if example.label { 1.0 } else { 0.0 };
        let p = apply_temperature(scale, example.predicted);
        brier += example.weight_ms as f64 * (p - target) * (p - target);
    }
    Some((scale, loss(scale), brier / weight))
}

/// Fit both maps into one artifact: isotonic first, then the temperature that best fits what remains.
pub fn fit_calibration(
    examples: &[Example],
    target: CalibrationTarget,
) -> Option<(Calibration, FitReport)> {
    let (thresholds, values, mse) = isotonic_fit(examples)?;
    let reshaped: Vec<Example> = examples
        .iter()
        .filter_map(|example| {
            Example::new(
                apply_isotonic(&thresholds, &values, example.predicted),
                example.label,
                example.weight_ms,
            )
        })
        .collect();
    let (scale, log_loss, brier) = temperature_fit(&reshaped)?;
    let calibration = Calibration {
        schema_version: Calibration::SCHEMA_VERSION,
        target,
        maps: vec![
            CalibrationMap::Isotonic { thresholds, values },
            CalibrationMap::Temperature { scale },
        ],
        example_count: examples.len(),
        weight_total_ms: examples.iter().map(|e| e.weight_ms).sum(),
    };
    Some((
        calibration,
        FitReport {
            mse: round6(mse),
            log_loss: round6(log_loss),
            brier: round6(brier),
            scale,
        },
    ))
}

/// What a fit achieved, kept beside the artifact so a release can be compared to its own numbers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FitReport {
    pub mse: f64,
    pub log_loss: f64,
    pub brier: f64,
    pub scale: f64,
}

/// The abstention rule (9.2). A model that is not sure, or a segment that was barely observed, is decided
/// by the approved fallback instead, whose status is honest about what it could see.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectivePrediction {
    /// Below this observed fraction of the segment, a learned figure is not used.
    pub min_coverage_ppm: u32,
    /// Above this disagreement between the strongest classes, a learned figure is not used.
    pub max_uncertainty_ppm: u32,
    /// Segments shorter than this are decided by the fallback, where a ppm figure is noise.
    pub min_segment_ms: i64,
}

impl Default for SelectivePrediction {
    fn default() -> Self {
        SelectivePrediction {
            min_coverage_ppm: 700_000,
            // An abstention falls back to strict counting, so too low a bar turns every unsure stretch into a
            // certain zero. At half, held-out made-up days came out about a sixth short; at 0.65 hardly at all, and
            // higher bars changed nothing more. Not measured on real work.
            max_uncertainty_ppm: 650_000,
            min_segment_ms: 2_000,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Select {
    Use,
    Abstain(AbstainReason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AbstainReason {
    LowCoverage,
    HighUncertainty,
    TooShort,
}

impl SelectivePrediction {
    pub fn new(min_coverage_ppm: u32, max_uncertainty_ppm: u32, min_segment_ms: i64) -> Self {
        SelectivePrediction {
            min_coverage_ppm: min_coverage_ppm.min(PPM_UNIT),
            max_uncertainty_ppm: max_uncertainty_ppm.min(PPM_UNIT),
            min_segment_ms: min_segment_ms.max(0),
        }
    }

    /// Checks run coverage, uncertainty, length: a segment that fails three ways reports one reason.
    pub fn decide(&self, coverage_ppm: u32, uncertainty_ppm: u32, duration_ms: i64) -> Select {
        if coverage_ppm < self.min_coverage_ppm {
            return Select::Abstain(AbstainReason::LowCoverage);
        }
        if uncertainty_ppm > self.max_uncertainty_ppm {
            return Select::Abstain(AbstainReason::HighUncertainty);
        }
        if duration_ms < self.min_segment_ms {
            return Select::Abstain(AbstainReason::TooShort);
        }
        Select::Use
    }

    pub fn digest(&self) -> Digest {
        let mut builder = DigestBuilder::new();
        builder.text("selective", "v1");
        builder.number("min_coverage_ppm", i128::from(self.min_coverage_ppm));
        builder.number("max_uncertainty_ppm", i128::from(self.max_uncertainty_ppm));
        builder.number("min_segment_ms", i128::from(self.min_segment_ms));
        builder.finish()
    }
}

/// Elapsed-time precision and recall (9.3). Duration weighted, because a claim about an hour matters more
/// than a claim about a second, and measured over the union so overlapping windows cannot be counted twice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OverlapMetrics {
    pub predicted_ms: i64,
    pub overlap_ms: i64,
    pub actual_ms: i64,
    pub precision_ppm: u32,
    pub recall_ppm: u32,
}

pub fn overlap_metrics(predicted: &[Interval], actual: &[Interval]) -> Option<OverlapMetrics> {
    if predicted.len() > MAX_EXAMPLES || actual.len() > MAX_EXAMPLES {
        return None;
    }
    let predicted = interval::union(predicted.iter().copied());
    let actual = interval::normalize(actual.iter().copied());
    let overlap_ms = interval::measure(&interval::intersect(&predicted, &actual));
    let predicted_ms = interval::measure(&predicted);
    let actual_ms = interval::measure(&actual);
    Some(OverlapMetrics {
        predicted_ms,
        overlap_ms,
        actual_ms,
        precision_ppm: ppm_ratio(overlap_ms, predicted_ms),
        recall_ppm: ppm_ratio(overlap_ms, actual_ms),
    })
}

/// A ratio scaled to ppm, rounded rather than truncated so 0.1 is 100_000 and not 99_999.
fn ppm_from(ratio: f64) -> u32 {
    (ratio * f64::from(PPM_UNIT))
        .round()
        .clamp(0.0, f64::from(u32::MAX)) as u32
}

/// The same at one part in a thousand, for numbers whose natural scale is small.
fn permille_from(ratio: f64) -> u32 {
    (ratio * 1000.0).round().clamp(0.0, f64::from(u32::MAX)) as u32
}

/// The signed variant: a bias may be negative, and clamping it at zero would hide the finding.
fn permille_signed(ratio: f64) -> i32 {
    (ratio * 1000.0).round().clamp(-1000.0, 1000.0) as i32
}

/// `numerator / denominator` in ppm, saturating, and zero when nothing was measured.
pub fn ppm_ratio(numerator_ms: i64, denominator_ms: i64) -> u32 {
    if denominator_ms <= 0 || numerator_ms <= 0 {
        return 0;
    }
    let scaled = i128::from(numerator_ms.min(denominator_ms)) * i128::from(PPM_UNIT)
        / i128::from(denominator_ms);
    scaled.min(u64::from(u32::MAX) as i128) as u32
}

/// A duration-weighted binary score set (9.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Metrics {
    pub example_count: usize,
    pub weight_total_ms: i64,
    pub brier_ppm: u32,
    /// Scaled by 1000 so a report can print it without floats.
    pub log_loss_permille: u32,
    pub expected_calibration_error_ppm: u32,
    pub mean_absolute_error_permille: u32,
    /// Signed: positive means the model over-credited.
    pub signed_bias_permille: i32,
}

/// One reliability bin: how much weight fell here, and what happened there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReliabilityBin {
    pub lower_permille: u32,
    pub upper_permille: u32,
    pub weight_ms: i64,
    pub observed_rate_ppm: u32,
    pub mean_predicted_ppm: u32,
}

/// Weighted Brier, log loss, ECE, MAE, signed bias and the bin table, in one pass over the examples.
pub fn score(examples: &[Example], bins: usize) -> Option<(Metrics, Vec<ReliabilityBin>)> {
    if examples.is_empty() || examples.len() > MAX_EXAMPLES {
        return None;
    }
    let bins = bins.clamp(1, MAX_BINS);
    let mut weight = 0.0f64;
    let mut brier = 0.0f64;
    let mut log_loss = 0.0f64;
    let mut absolute = 0.0f64;
    let mut signed = 0.0f64;
    let mut bin_weight = vec![0.0f64; bins];
    let mut bin_label = vec![0.0f64; bins];
    let mut bin_predicted = vec![0.0f64; bins];
    for example in examples {
        let target = if example.label { 1.0 } else { 0.0 };
        let w = example.weight_ms as f64;
        let p = clamp01(example.predicted);
        brier += w * (p - target) * (p - target);
        let q = p.clamp(1e-15, 1.0 - 1e-15);
        log_loss += -w * (target * q.ln() + (1.0 - target) * (1.0 - q).ln());
        absolute += w * (p - target).abs();
        signed += w * (p - target);
        let index = ((p * bins as f64) as usize).min(bins - 1);
        bin_weight[index] += w;
        bin_label[index] += w * target;
        bin_predicted[index] += w * p;
        weight += w;
    }
    if weight <= 0.0 {
        return None;
    }
    let mut ece = 0.0f64;
    let mut table = Vec::with_capacity(bins);
    for (index, bin_w) in bin_weight.iter().copied().enumerate() {
        if bin_w <= 0.0 {
            continue;
        }
        let observed = bin_label[index] / bin_w;
        let predicted = bin_predicted[index] / bin_w;
        ece += bin_w / weight * (observed - predicted).abs();
        table.push(ReliabilityBin {
            lower_permille: (index * 1000 / bins) as u32,
            upper_permille: ((index + 1) * 1000 / bins) as u32,
            weight_ms: bin_w as i64,
            observed_rate_ppm: ppm_from(observed),
            mean_predicted_ppm: ppm_from(predicted),
        });
    }
    Some((
        Metrics {
            example_count: examples.len(),
            weight_total_ms: weight as i64,
            brier_ppm: ppm_from(brier / weight),
            log_loss_permille: permille_from(log_loss / weight),
            expected_calibration_error_ppm: ppm_from(ece),
            mean_absolute_error_permille: permille_from(absolute / weight),
            signed_bias_permille: permille_signed(signed / weight),
        },
        table,
    ))
}

/// A cluster is the unit of independence: one builder, or one project (9.2). Values are opaque ids held by
/// the caller; this module never sees who they are.
pub type ClusterId = u64;

/// Percentile bootstrap interval over whole clusters, never over rows (9.2).
///
/// `clusters[c]` is the row indices of cluster `c`; `statistic` gets a list of cluster numbers to use, with
/// repetition, and returns one number. Replicates and seed are parameters so a report can be rerun exactly.
/// Clusters are drawn by index from the slice order, so no hash iteration decides the answer.
pub fn cluster_bootstrap_ci<F>(
    clusters: &[Vec<u32>],
    statistic: F,
    replicates: usize,
    seed: u64,
    lo: f64,
    hi: f64,
) -> Option<BootstrapInterval>
where
    F: Fn(&[usize]) -> f64,
{
    let count = clusters.len();
    if count == 0 || count > MAX_EXAMPLES {
        return None;
    }
    if !(0.0..1.0).contains(&lo) || !(0.0..1.0).contains(&hi) || lo > hi {
        return None;
    }
    let replicates = replicates.clamp(1, MAX_BOOTSTRAP_REPLICATES);
    let observed = statistic(&(0..count).collect::<Vec<usize>>());
    let mut rng = ChaCha8Rng::seed_from_u64(seed);
    let limit = u32::MAX - (u32::MAX % count as u32);
    let mut draws = Vec::with_capacity(replicates);
    let mut indices = vec![0usize; count];
    for _ in 0..replicates {
        for slot in indices.iter_mut() {
            // Rejection sampling keeps the draw uniform instead of biasing the low indices.
            let raw = loop {
                let value = rng.next_u32();
                if value < limit {
                    break value;
                }
            };
            *slot = (raw % count as u32) as usize;
        }
        draws.push(statistic(&indices));
    }
    draws.sort_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
    let percentile = |q: f64| {
        let position = q * (draws.len() - 1) as f64;
        let lower = position.floor() as usize;
        let upper = position.ceil() as usize;
        let weight = position - lower as f64;
        draws[lower] * (1.0 - weight) + draws[upper] * weight
    };
    Some(BootstrapInterval {
        point: round6(observed),
        lower: round6(percentile(lo)),
        upper: round6(percentile(hi)),
        replicates,
        seed,
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BootstrapInterval {
    pub point: f64,
    pub lower: f64,
    pub upper: f64,
    pub replicates: usize,
    pub seed: u64,
}

/// True skill against a constant base rate, weighted by duration (9.2).
///
/// `1.0` means the model matched the labels exactly, `0.0` means it was no better than always predicting
/// the base rate, and negative means worse. A degenerate label set (all one class) has no skill to measure.
pub fn brier_skill(examples: &[Example]) -> Option<f64> {
    if examples.is_empty() || examples.len() > MAX_EXAMPLES {
        return None;
    }
    let mut weight = 0.0f64;
    let mut positives = 0.0f64;
    for example in examples {
        weight += example.weight_ms as f64;
        if example.label {
            positives += example.weight_ms as f64;
        }
    }
    if weight <= 0.0 {
        return None;
    }
    let base_rate = positives / weight;
    if base_rate <= 0.0 || base_rate >= 1.0 {
        return None;
    }
    let mut model = 0.0f64;
    let mut baseline = 0.0f64;
    for example in examples {
        let target = if example.label { 1.0 } else { 0.0 };
        let w = example.weight_ms as f64;
        let p = clamp01(example.predicted);
        model += w * (p - target) * (p - target);
        baseline += w * (base_rate - target) * (base_rate - target);
    }
    if baseline <= 0.0 {
        return None;
    }
    Some(1.0 - model / baseline)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ex(predicted: f64, label: bool, weight_ms: i64) -> Example {
        Example::new(predicted, label, weight_ms).expect("a test example")
    }

    fn window(start: i64, end: i64) -> Interval {
        Interval::new(start, end).expect("a test window")
    }

    #[test]
    fn isotonic_includes_the_right_edge_of_each_block() {
        let edges = [0.2, 0.6];
        let values = [0.1, 0.4, 0.9];
        for (p, expected) in [(0., 0.1), (0.2, 0.1), (0.21, 0.4), (0.6, 0.4), (1., 0.9)] {
            assert_eq!(apply_isotonic(&edges, &values, p), expected);
        }
    }

    #[test]
    fn isotonic_is_monotone_and_finds_a_clean_split() {
        let mut examples: Vec<Example> =
            (0..40).map(|i| ex(i as f64 / 100.0, false, 1000)).collect();
        examples.extend((50..90).map(|i| ex(i as f64 / 100.0, true, 1000)));
        let (thresholds, values, mse) = isotonic_fit(&examples).expect("a fit");
        assert!(
            values.windows(2).all(|w| w[1] >= w[0]),
            "monotone: {values:?}"
        );
        assert!(thresholds.windows(2).all(|w| w[1] > w[0]), "edges ascend");
        assert_eq!(values.len(), thresholds.len() + 1);
        assert_eq!(values[0], 0.0);
        assert_eq!(*values.last().expect("values"), 1.0);
        assert!(mse < 0.01, "the split was clean, got {mse}");
        assert!(apply_isotonic(&thresholds, &values, 0.01) < 0.5);
        assert!(apply_isotonic(&thresholds, &values, 0.99) > 0.5);
    }

    #[test]
    fn isotonic_weights_a_heavier_example_more() {
        // One 9000 ms negative outweighs nine 1000 ms positives in the first block.
        let mut examples = vec![ex(0.1, false, 9000)];
        examples.extend((1..10).map(|i| ex(0.1 + i as f64 / 100.0, true, 1000)));
        examples.push(ex(0.9, true, 1000));
        let (thresholds, values, _) = isotonic_fit(&examples).expect("a fit");
        assert_eq!(values.len(), thresholds.len() + 1);
        assert!(
            values[0] < 0.5,
            "the heavy negative must dominate: {values:?}"
        );
    }

    #[test]
    fn a_fit_is_reproducible_regardless_of_input_order() {
        let ascending: Vec<Example> = (0..30)
            .map(|i| ex(i as f64 / 30.0, i > 12, 500 + i))
            .collect();
        let (thresholds, values, mse) = isotonic_fit(&ascending).expect("a fit");
        let mut descending: Vec<Example> = ascending.clone();
        descending.reverse();
        let (other_thresholds, other_values, other_mse) = isotonic_fit(&descending).expect("a fit");
        assert_eq!(thresholds, other_thresholds);
        assert_eq!(values, other_values);
        assert_eq!(mse, other_mse);
    }

    /// Applying a fit to the examples it was fitted on gives each its own block's rate, not the next one's.
    #[test]
    fn a_fitted_map_returns_the_value_of_the_block_a_score_falls_in() {
        let examples = [(0.1, false), (0.5, false), (0.5, true), (0.9, true)]
            .map(|(p, label)| Example::new(p, label, 1000).expect("finite"));
        let (thresholds, values, _) = isotonic_fit(&examples).expect("a fit");
        let map = Calibration {
            maps: vec![CalibrationMap::Isotonic { thresholds, values }],
            ..Calibration::identity(CalibrationTarget::CreditedMass)
        };
        assert_eq!(map.apply(0.1), 0.0);
        assert_eq!(map.apply(0.5), 0.5);
        assert_eq!(map.apply(0.9), 1.0);
    }

    #[test]
    fn temperature_pulls_an_overconfident_model_toward_the_base_rate() {
        // Everything says 0.9 and half the labels are positive, so the fit must flatten.
        let examples: Vec<Example> = (0..20).map(|i| ex(0.9, i % 2 == 0, 1000)).collect();
        let (scale, loss, brier) = temperature_fit(&examples).expect("a fit");
        assert!(scale > 1.0, "overconfidence needs a divisor, got {scale}");
        assert!(
            scale <= MAX_TEMPERATURE,
            "and stays inside the clamped range"
        );
        assert!(loss.is_finite() && loss > 0.0);
        assert!(brier > 0.0 && brier < 0.3);
        let pulled = apply_temperature(scale, 0.9);
        assert!(pulled < 0.9 && pulled > 0.5, "{pulled}");
        // Predictions that agree with the labels are cheaper to fit at any temperature.
        let honest: Vec<Example> = (0..20)
            .map(|i| ex(if i % 2 == 0 { 0.9 } else { 0.1 }, i % 2 == 0, 1000))
            .collect();
        let (honest_scale, honest_loss, _) = temperature_fit(&honest).expect("a fit");
        assert!(honest_loss < loss, "the correct labels are cheaper to fit");
        assert!(
            honest_scale < scale,
            "and need less flattening: {honest_scale} vs {scale}"
        );
    }

    #[test]
    fn a_sharp_and_correct_model_is_not_flattened() {
        let examples: Vec<Example> = (0..20)
            .map(|i| ex(if i % 2 == 0 { 0.98 } else { 0.02 }, i % 2 == 0, 1000))
            .collect();
        let (scale, _, _) = temperature_fit(&examples).expect("a fit");
        assert!(scale <= MAX_TEMPERATURE, "{scale}");
        assert!(
            scale < 3.0,
            "half the labels disagree, so a small fix is enough: {scale}"
        );
        assert!(apply_temperature(scale, 0.98) > 0.9, "still sure of itself");
    }

    #[test]
    fn the_calibration_artifact_round_trips_to_one_digest() {
        let examples: Vec<Example> = (0..40)
            .map(|i| ex(i as f64 / 40.0, i >= 15, 1000 + i as i64))
            .collect();
        let (calibration, report) =
            fit_calibration(&examples, CalibrationTarget::CreditedMass).expect("a fit");
        assert!(calibration.valid());
        let json = calibration.to_json();
        let parsed = Calibration::from_json(&json).expect("the artifact parses back");
        assert_eq!(parsed, calibration);
        assert_eq!(parsed.digest(), calibration.digest());
        assert!(report.scale.is_finite());
        assert_eq!(parsed.example_count, examples.len());
        assert_eq!(
            parsed.weight_total_ms,
            examples.iter().map(|e| e.weight_ms).sum::<i64>()
        );
        for p in [0.0, 0.13, 0.5, 0.77, 1.0] {
            let q = parsed.apply(p);
            assert!((0.0..=1.0).contains(&q), "{p} -> {q}");
        }
        assert_eq!(
            Calibration::identity(CalibrationTarget::EligibleHumanMass).apply(0.37),
            0.37
        );
        assert!(Calibration::identity(CalibrationTarget::EligibleHumanMass).valid());
    }

    #[test]
    fn a_malformed_calibration_is_refused() {
        let bad = Calibration {
            schema_version: Calibration::SCHEMA_VERSION,
            target: CalibrationTarget::CreditedMass,
            maps: vec![CalibrationMap::Isotonic {
                thresholds: vec![0.8, 0.2],
                values: vec![0.9, 0.1, 0.5],
            }],
            example_count: 1,
            weight_total_ms: 1,
        };
        assert!(
            !bad.valid(),
            "descending edges and values are not a step function"
        );
        let hot = Calibration {
            maps: vec![CalibrationMap::Temperature { scale: 1000.0 }],
            ..Calibration::identity(CalibrationTarget::CreditedMass)
        };
        assert!(!hot.valid(), "a scale that turns probability into a step");
        let short = Calibration {
            maps: vec![CalibrationMap::Isotonic {
                thresholds: vec![0.5],
                values: vec![0.5],
            }],
            ..Calibration::identity(CalibrationTarget::CreditedMass)
        };
        assert!(!short.valid(), "values must be one longer than thresholds");
    }

    #[test]
    fn masses_are_scaled_to_the_calibrated_credit() {
        let calibration = Calibration {
            schema_version: Calibration::SCHEMA_VERSION,
            target: CalibrationTarget::CreditedMass,
            maps: vec![CalibrationMap::Temperature { scale: 4.0 }],
            example_count: 10,
            weight_total_ms: 10_000,
        };
        assert!(calibration.valid());
        let (human, delegated) = calibration.apply_masses(0.6, 0.2);
        assert!(human + delegated <= 1.0 + 1e-9);
        assert!(
            delegated < 0.2 && delegated > 0.0,
            "moved, not dropped: {delegated}"
        );
        assert!(human < 0.6 && human > 0.2, "flattened: {human}");
        let sharp = Calibration {
            maps: vec![CalibrationMap::Temperature { scale: 0.2 }],
            ..calibration.clone()
        };
        let (up, _) = sharp.apply_masses(0.6, 0.2);
        assert!(
            up > 0.6,
            "a sharpening map pushes the credited mass up: {up}"
        );
        assert!(
            calibration.apply_masses(1.0, 1.0).0 <= 1.0,
            "never above one segment"
        );
        // The proportion between the lanes is what the map leaves alone.
        assert!((human / (human + delegated) - 0.75).abs() < 1e-9);
        assert_eq!(calibration.apply_masses(0.0, 0.0), (0.0, 0.0));
    }

    #[test]
    fn selective_prediction_abstains_in_a_documented_order() {
        let rule = SelectivePrediction::new(700_000, 650_000, 2_000);
        assert_eq!(rule.decide(1_000_000, 0, 60_000), Select::Use);
        assert_eq!(
            rule.decide(699_999, 900_000, 10),
            Select::Abstain(AbstainReason::LowCoverage),
            "coverage is checked first"
        );
        assert_eq!(
            rule.decide(1_000_000, 650_001, 10),
            Select::Abstain(AbstainReason::HighUncertainty)
        );
        assert_eq!(
            rule.decide(1_000_000, 0, 1_999),
            Select::Abstain(AbstainReason::TooShort)
        );
        assert_eq!(
            rule.digest(),
            SelectivePrediction::new(700_000, 650_000, 2_000).digest()
        );
        assert_ne!(
            rule.digest(),
            SelectivePrediction::new(800_000, 650_000, 2_000).digest(),
            "a threshold is part of the release"
        );
        assert_eq!(rule.digest(), SelectivePrediction::default().digest());
        assert_eq!(
            SelectivePrediction::new(2_000_000, 0, 0).min_coverage_ppm,
            PPM_UNIT,
            "thresholds cannot exceed one segment"
        );
    }

    #[test]
    fn metrics_match_hand_computed_numbers() {
        // Two examples, equal weight: predictions 0.8 (true) and 0.4 (false).
        let examples = vec![ex(0.8, true, 1000), ex(0.4, false, 1000)];
        let (metrics, bins) = score(&examples, 2).expect("a score");
        // Brier: (0.2^2 + 0.4^2) / 2 = 0.1
        assert_eq!(metrics.brier_ppm, 100_000);
        // MAE: (0.2 + 0.4) / 2 = 0.3
        assert_eq!(metrics.mean_absolute_error_permille, 300);
        // Bias: (-0.2 + 0.4) / 2 = +0.1, so the missed negative outweighs the over-optimistic positive
        assert_eq!(metrics.signed_bias_permille, 100);
        let under: Vec<Example> = vec![ex(0.2, true, 1000), ex(0.1, true, 1000)];
        let (under_metrics, _) = score(&under, 4).expect("a score");
        assert_eq!(
            under_metrics.signed_bias_permille, -850,
            "and under-crediting reads negative instead of clamping to zero"
        );
        assert_eq!(metrics.example_count, 2);
        assert_eq!(metrics.weight_total_ms, 2000);
        assert_eq!(bins.len(), 2);
        assert_eq!(bins[0].lower_permille, 0);
        assert_eq!(bins[0].upper_permille, 500);
        assert_eq!(bins[0].weight_ms, 1000);
        assert_eq!(bins[1].observed_rate_ppm, 1_000_000);
        assert_eq!(bins[1].mean_predicted_ppm, 800_000);
        // Bin 0 averaged 0.4 against an observed 0.0, bin 1 averaged 0.8 against 1.0, so the
        // weighted gap is (0.4 + 0.2) / 2 = 0.3 of expected calibration error.
        assert_eq!(metrics.expected_calibration_error_ppm, 300_000);
        assert!(metrics.log_loss_permille > 100 && metrics.log_loss_permille < 1000);
    }

    #[test]
    fn an_overconfident_set_shows_up_as_positive_bias_and_ece() {
        let examples: Vec<Example> = (0..10).map(|_| ex(0.9, false, 1000)).collect();
        let (metrics, bins) = score(&examples, 10).expect("a score");
        assert_eq!(metrics.signed_bias_permille, 900);
        assert_eq!(metrics.mean_absolute_error_permille, 900);
        assert_eq!(metrics.expected_calibration_error_ppm, 900_000);
        assert_eq!(metrics.brier_ppm, 810_000);
        assert_eq!(bins.len(), 1, "everything landed in one bin");
        assert_eq!(bins[0].observed_rate_ppm, 0);
    }

    #[test]
    fn overlap_metrics_measure_time_not_rows() {
        // 100 ms predicted, 50 ms of it real, out of 200 ms of truth.
        let metrics = overlap_metrics(&[window(0, 100)], &[window(50, 250)]).expect("metrics");
        assert_eq!(metrics.predicted_ms, 100);
        assert_eq!(metrics.overlap_ms, 50);
        assert_eq!(metrics.actual_ms, 200);
        assert_eq!(metrics.precision_ppm, 500_000);
        assert_eq!(metrics.recall_ppm, 250_000);

        // Overlapping predictions are counted once, not twice.
        let overlapping =
            overlap_metrics(&[window(0, 100), window(0, 100)], &[window(0, 100)]).expect("metrics");
        assert_eq!(overlapping.predicted_ms, 100);
        assert_eq!(overlapping.precision_ppm, 1_000_000);

        let empty = overlap_metrics(&[], &[]).expect("metrics");
        assert_eq!((empty.precision_ppm, empty.recall_ppm), (0, 0));
        assert_eq!(ppm_ratio(1, 3), 333_333);
        assert_eq!(ppm_ratio(5, 0), 0);
        assert_eq!(ppm_ratio(-5, 10), 0);
        assert_eq!(
            ppm_ratio(20, 10),
            1_000_000,
            "a ratio cannot exceed the whole"
        );
    }

    #[test]
    fn the_bootstrap_is_reproducible_and_brackets_the_observed_value() {
        let clusters: Vec<Vec<u32>> = (0..12).map(|c| vec![c, c + 100, c + 200]).collect();
        // The mean cluster number, so a resample that drops cluster 11 moves the answer.
        let statistic =
            |draws: &[usize]| draws.iter().map(|d| *d as f64).sum::<f64>() / draws.len() as f64;
        let first =
            cluster_bootstrap_ci(&clusters, statistic, 200, 7, 0.025, 0.975).expect("interval");
        let again =
            cluster_bootstrap_ci(&clusters, statistic, 200, 7, 0.025, 0.975).expect("interval");
        assert_eq!(first, again, "same seed, same numbers");
        let other =
            cluster_bootstrap_ci(&clusters, statistic, 200, 8, 0.025, 0.975).expect("interval");
        assert_eq!(first.point, other.point);
        assert!(first.lower <= first.point && first.upper >= first.point);
        assert_eq!(first.point, 5.5, "the mean of 0..12");
        assert_eq!(first.replicates, 200);
        assert_ne!(
            first.upper, other.upper,
            "a different seed must give a different spread"
        );
    }

    #[test]
    fn degenerate_inputs_have_no_numbers_rather_than_fake_ones() {
        assert!(cluster_bootstrap_ci(&[], |_| 0.0, 10, 1, 0.05, 0.95).is_none());
        assert!(cluster_bootstrap_ci(&[vec![0]], |_| 1.0, 10, 1, 0.95, 0.05).is_none());
        assert!(score(&[], 10).is_none());
        assert!(isotonic_fit(&[]).is_none());
        assert!(temperature_fit(&[]).is_none());
        assert!(brier_skill(&[]).is_none());
        assert_eq!(Example::new(f64::NAN, true, 100), None);
        assert_eq!(Example::new(2.0, true, 10).map(|e| e.predicted), Some(1.0));
        assert_eq!(Example::new(0.5, true, -10).map(|e| e.weight_ms), Some(0));
        // All one class: there is no base rate to beat.
        let flat: Vec<Example> = (0..10).map(|_| ex(0.5, true, 1000)).collect();
        assert_eq!(brier_skill(&flat), None);
        // Zero total weight cannot be divided by.
        let weightless = vec![ex(0.5, true, 0), ex(0.4, false, 0)];
        assert!(score(&weightless, 4).is_none());
        assert!(isotonic_fit(&weightless).is_none());
        assert!(temperature_fit(&weightless).is_none());
    }

    #[test]
    fn brier_skill_is_one_for_a_perfect_model_and_zero_for_the_base_rate() {
        let perfect: Vec<Example> = (0..20)
            .map(|i| ex(if i % 2 == 0 { 1.0 } else { 0.0 }, i % 2 == 0, 1000))
            .collect();
        assert!((brier_skill(&perfect).expect("skill") - 1.0).abs() < 1e-12);
        let flat: Vec<Example> = (0..20).map(|i| ex(0.5, i % 2 == 0, 1000)).collect();
        assert!(
            brier_skill(&flat).expect("skill").abs() < 1e-12,
            "no better than the base rate"
        );
        let inverted: Vec<Example> = (0..20)
            .map(|i| ex(if i % 2 == 0 { 0.0 } else { 1.0 }, i % 2 == 0, 1000))
            .collect();
        assert!(
            brier_skill(&inverted).expect("skill") < -1.0,
            "inverted is worse than flat"
        );
    }

    #[test]
    fn duration_weighting_moves_the_numbers() {
        // One long wrong claim must outweigh many short right ones.
        let mut examples: Vec<Example> = (0..4).map(|_| ex(0.9, true, 100)).collect();
        examples.push(ex(0.9, false, 100_000));
        let (weighted, _) = score(&examples, 4).expect("a score");
        let unweighted: Vec<Example> = examples
            .iter()
            .map(|e| Example { weight_ms: 1, ..*e })
            .collect();
        let (flat, _) = score(&unweighted, 4).expect("a score");
        assert!(
            weighted.signed_bias_permille > flat.signed_bias_permille,
            "weighting by duration must surface the long error"
        );
        assert_eq!(weighted.weight_total_ms, 100_400);
    }
}
