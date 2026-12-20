// SPDX-License-Identifier: AGPL-3.0-only
//! How long one model update takes, on a bundle's own tree. Ignored by default: it reads `TANDEM_TREE`, a
//! `model.json` from `research/cycle.py` or `tandem-research model package`, and prints what it measured.

use std::time::Instant;
use tandem_inference::Feature;
use tandem_inference::segment::{FEATURE_SCHEMA_VERSION, FeatureVector};
use tandem_inference::tree::TreeEnsemble;

#[test]
#[ignore = "needs TANDEM_TREE"]
fn one_update_takes_microseconds() {
    let Ok(path) = std::env::var("TANDEM_TREE") else {
        return;
    };
    let bytes = std::fs::read(&path).unwrap();
    let tree = TreeEnsemble::from_json(&bytes).unwrap();
    // Every feature missing is a valid input, and takes the same path through each oblivious tree.
    let mut vector = FeatureVector::new(FEATURE_SCHEMA_VERSION);
    measure(&tree, &vector, bytes.len(), "empty");
    for feature in Feature::ALL {
        vector = vector.observed(feature, 1.0);
    }
    measure(&tree, &vector, bytes.len(), "populated");
}

fn measure(tree: &TreeEnsemble, vector: &FeatureVector, size: usize, case: &str) {
    for _ in 0..1_000 {
        std::hint::black_box(tree.scores(vector));
    }
    let rounds = 200_000;
    let started = Instant::now();
    for _ in 0..rounds {
        std::hint::black_box(tree.scores(vector));
    }
    let each = started.elapsed().as_nanos() as f64 / rounds as f64 / 1_000.0;
    println!(
        "update ({case}): {each:.2} us with {} trees, {} features, {} bytes",
        tree.tree_count(),
        tree.features().len(),
        size
    );
}
