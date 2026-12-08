// SPDX-License-Identifier: AGPL-3.0-only
//! Feature export for training. It calls [`crate::shadow::compiled`], the same code a serving pass runs, so
//! there is no second reading of what an event means.

use crate::shadow::compiled;
use anyhow::Result;
use std::io::Write;
use std::path::Path;
use tandem_engine::Policy;
use tandem_inference::Feature;
use tandem_inference::segment::FEATURE_SCHEMA_VERSION;
use tandem_research::bundle::Mode;
use tandem_research::dataset::{CLASSES, Dataset, Label, ROWS_SCHEMA, Row, RowsHeader};

/// The labelled milliseconds of each class inside one segment.
fn overlap(labels: &[Label], start: i64, end: i64) -> [i64; 6] {
    let mut out = [0i64; 6];
    for label in labels {
        let shared = label.to_ms.min(end) - label.from_ms.max(start);
        if shared > 0 {
            if let Some(class) = CLASSES.iter().position(|c| *c == label.class) {
                out[class] += shared;
            }
        }
    }
    out
}

/// Writes one row per labelled segment and projection mode. Returns how many.
pub fn features(root: &Path, out: &Path) -> Result<usize> {
    let dataset = Dataset::open(root)?;
    let mut file = std::io::BufWriter::new(std::fs::File::create(out)?);
    let header = RowsHeader {
        schema: ROWS_SCHEMA.into(),
        dataset: dataset.name.clone(),
        data: dataset.data,
        feature_schema_version: FEATURE_SCHEMA_VERSION,
        features: Feature::ALL.iter().map(|f| f.as_str().to_owned()).collect(),
        classes: CLASSES.iter().map(|c| (*c).to_owned()).collect(),
    };
    writeln!(file, "{}", serde_json::to_string(&header)?)?;
    let rules = Policy::strict();
    let mut written = 0;
    for session in &dataset.sessions {
        let loaded = dataset.session(root, session)?;
        for (mode, delegation) in [
            (Mode::Strict, None),
            (Mode::DelegationInclusive, Some(&rules)),
        ] {
            let pass = compiled(&loaded.events, session.cutoff_ms, delegation);
            for input in pass.inputs.iter().flatten() {
                let shares = overlap(&loaded.labels, input.start_ms, input.end_ms);
                let weight_ms: i64 = shares.iter().sum();
                if weight_ms <= 0 {
                    continue;
                }
                let row = Row {
                    split: session.split,
                    builder: session.builder.clone(),
                    mode,
                    weight_ms,
                    x: Feature::ALL
                        .iter()
                        .map(|f| input.features.value(*f))
                        .collect(),
                    y: shares.map(|ms| ms as f64 / weight_ms as f64),
                };
                writeln!(file, "{}", serde_json::to_string(&row)?)?;
                written += 1;
            }
        }
    }
    file.flush()?;
    Ok(written)
}
