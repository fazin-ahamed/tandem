// SPDX-License-Identifier: AGPL-3.0-only

//! From a trained tree to a signed bundle: fit the calibration on builders the trees never saw, score on a
//! third set of builders, then sign. The report says what was measured and on what kind of data.

use crate::bundle::{self, Mode, ModelPolicy, POLICY_SCHEMA, Package};
use crate::dataset::{Row, RowsHeader, Split};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::path::Path;
use tandem_inference::calibrate::{
    Calibrated, Calibration, CalibrationMap, CalibrationTarget, Example, MAX_EXAMPLES, isotonic_fit,
};
use tandem_inference::estimate::StateClass;
use tandem_inference::segment::{FEATURE_SCHEMA_VERSION, Feature, FeatureVector, MissingReason};
use tandem_inference::tree::TreeEnsemble;
use tandem_manifest::SigningKey;

const GOLDEN: usize = 64;

/// Duration-weighted overlap between predicted and labelled mass, one lane at a time.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct Lane {
    pub true_positive_ms: f64,
    pub false_positive_ms: f64,
    pub false_negative_ms: f64,
    /// Null when nothing was predicted, never a perfect score.
    pub precision: Option<f64>,
    pub recall: Option<f64>,
}

impl Lane {
    fn add(&mut self, weight: f64, predicted: f64, labelled: f64) {
        self.true_positive_ms += weight * predicted.min(labelled);
        self.false_positive_ms += weight * (predicted - labelled).max(0.0);
        self.false_negative_ms += weight * (labelled - predicted).max(0.0);
    }

    fn finish(mut self) -> Self {
        let ratio = |part: f64, whole: f64| (whole > 0.0).then(|| part / whole);
        self.precision = ratio(
            self.true_positive_ms,
            self.true_positive_ms + self.false_positive_ms,
        );
        self.recall = ratio(
            self.true_positive_ms,
            self.true_positive_ms + self.false_negative_ms,
        );
        self
    }
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub dataset: String,
    pub data: crate::bundle::Evidence,
    /// Said in words so a copied report cannot be mistaken for accuracy on real work.
    pub meaning: &'static str,
    pub test_builders: usize,
    pub test_rows: usize,
    pub human: Lane,
    pub delegated: Lane,
    /// Duration-weighted squared error of the creditable mass, before and after calibration.
    pub brier_before_calibration: f64,
    pub brier_after_calibration: f64,
    pub manifest_digest: String,
}

fn vector(header: &RowsHeader, row: &Row) -> Result<FeatureVector> {
    features(header, &row.x)
}

fn features(header: &RowsHeader, x: &[Option<f64>]) -> Result<FeatureVector> {
    let mut vector = FeatureVector::new(FEATURE_SCHEMA_VERSION);
    for (name, value) in header.features.iter().zip(x) {
        let feature = Feature::from_name(name).context("the rows name an unknown feature")?;
        vector = match value {
            Some(value) => vector.observed(feature, *value),
            None => vector.missing(feature, MissingReason::SourceUnsupported),
        };
    }
    Ok(vector)
}

/// One row and the class shares the trainer computed for it.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Parity {
    pub x: Vec<Option<f64>>,
    pub p: [f64; 6],
}

/// Float arithmetic in two languages need not agree to the last bit; a real disagreement is far larger.
const PARITY_TOLERANCE: f64 = 1e-9;

/// Holds the runtime to the trainer: the same model file must give the same shares in both.
pub fn check_parity(header: &RowsHeader, tree: &[u8], cases: &[Parity]) -> Result<usize> {
    ensure!(!cases.is_empty(), "no parity cases");
    let model = TreeEnsemble::from_json(tree)?;
    for (index, case) in cases.iter().enumerate() {
        ensure!(
            case.x.len() == header.features.len(),
            "parity case {index} does not match the rows"
        );
        let got = model.masses(&features(header, &case.x)?);
        for (class, expected) in StateClass::ALL.into_iter().zip(case.p) {
            ensure!(
                (got.get(class) - expected).abs() <= PARITY_TOLERANCE,
                "parity case {index} differs for {}: trainer {expected}, runtime {}",
                class.as_str(),
                got.get(class)
            );
        }
    }
    Ok(cases.len())
}

pub struct Release<'a> {
    pub name: &'a str,
    pub modes: Vec<Mode>,
    pub expires_at_ms: i64,
    pub created_at_ms: i64,
}

pub fn package(
    out: &Path,
    header: &RowsHeader,
    rows: &[Row],
    tree: &[u8],
    release: &Release<'_>,
    key: &SigningKey,
) -> Result<Report> {
    ensure!(
        header.feature_schema_version == FEATURE_SCHEMA_VERSION,
        "the rows were exported with another feature schema; export them again"
    );
    let model = TreeEnsemble::from_json(tree)?;
    let credited = |y: &[f64; 6]| y[0] + y[1];

    let mut examples = Vec::new();
    for row in rows.iter().filter(|r| r.split == Split::Calibration) {
        let raw = model.masses(&vector(header, row)?);
        // The fit takes yes or no answers, so a half-labelled stretch counts as both, by time.
        let share = credited(&row.y);
        for (label, part) in [(true, share), (false, 1.0 - share)] {
            let weight = (row.weight_ms as f64 * part).round() as i64;
            if weight > 0 && examples.len() < MAX_EXAMPLES {
                examples.extend(Example::new(raw.credited(), label, weight));
            }
        }
    }
    let (thresholds, values, _) =
        isotonic_fit(&examples).context("no calibration builders to fit on")?;
    let mut calibration = Calibration::identity(CalibrationTarget::CreditedMass);
    calibration.example_count = examples.len();
    calibration.weight_total_ms = examples.iter().map(|e| e.weight_ms).sum();
    // One block is a constant, which says nothing a map can use.
    if values.len() > 1 {
        calibration
            .maps
            .push(CalibrationMap::Isotonic { thresholds, values });
    }
    ensure!(calibration.valid(), "the fitted calibration is not valid");

    let calibrated =
        Calibrated::new(model.clone(), calibration.clone()).context("calibration refused")?;
    let (mut human, mut delegated) = (Lane::default(), Lane::default());
    let (mut before, mut after, mut total) = (0.0, 0.0, 0.0);
    let mut builders = std::collections::BTreeSet::new();
    let test: Vec<&Row> = rows.iter().filter(|r| r.split == Split::Test).collect();
    ensure!(!test.is_empty(), "no test builders to score on");
    for row in &test {
        let raw = model.masses(&vector(header, row)?);
        let served = calibrated.adjust(raw);
        let weight = row.weight_ms as f64;
        builders.insert(row.builder.as_str());
        // Each lane is scored on the projection that would serve it.
        match row.mode {
            Mode::Strict => human.add(weight, served.get(StateClass::EligibleHuman), row.y[0]),
            Mode::DelegationInclusive => {
                delegated.add(weight, served.get(StateClass::EligibleDelegated), row.y[1]);
            }
        }
        before += weight * (raw.credited() - credited(&row.y)).powi(2);
        after += weight * (served.credited() - credited(&row.y)).powi(2);
        total += weight;
    }

    let golden: Vec<Vec<(String, Option<f64>)>> = test
        .iter()
        .step_by((test.len() / GOLDEN).max(1))
        .take(GOLDEN)
        .map(|row| {
            header
                .features
                .iter()
                .cloned()
                .zip(row.x.iter().copied())
                .collect()
        })
        .collect();
    let manifest_digest = bundle::write(
        out,
        &Package {
            name: release.name,
            trained_on: &header.dataset,
            exporter: "research-train-py",
            tree,
            calibration: &calibration,
            policy: &ModelPolicy {
                schema: POLICY_SCHEMA.into(),
                modes: release.modes.clone(),
                evidence: header.data,
                expires_at_ms: release.expires_at_ms,
            },
            golden_inputs: &golden,
            created_at_ms: release.created_at_ms,
        },
        key,
    )?;

    Ok(Report {
        dataset: header.dataset.clone(),
        data: header.data,
        meaning: match header.data {
            crate::bundle::Evidence::Synthetic => {
                "Synthetic data: this shows the pipeline works and measures nothing about real work."
            }
            crate::bundle::Evidence::Personal => {
                "One person's own labels, with made-up data around them. It says nothing about anyone else, and the scores may rest on made-up days."
            }
            crate::bundle::Evidence::Representative => {
                "Held-out builders from the named dataset. Not an approval to use the model."
            }
        },
        test_builders: builders.len(),
        test_rows: test.len(),
        human: human.finish(),
        delegated: delegated.finish(),
        brier_before_calibration: before / total,
        brier_after_calibration: after / total,
        manifest_digest,
    })
}
