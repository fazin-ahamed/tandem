# SPDX-License-Identifier: AGPL-3.0-only
"""Builder-disjoint benchmark on the fictional v3 research dataset (288,000 ten-minute segments, 2,400 builders).

It answers three questions the dataset's own report left open, and nothing else:
  1. Does the reported error reproduce from the same data and settings?
  2. Does fitting the calibration partition (scored but never used in the report) help people the model never saw?
  3. Does a conservative lower bound reduce over-credit on the attack slice, and what does it cost in legitimate time?

Everything here is synthetic. It says how the estimator behaves on a designed world, not how accurate it is on real
work, and no model trained on it may set official figures. Needs numpy and scikit-learn; the trainer that ships does
not, and nothing here runs in production.

    python research/benchmark.py path/to/dataset.npz --out benchmark.json
"""

import argparse
import json
import sys

import numpy as np
from sklearn.ensemble import HistGradientBoostingRegressor
from sklearn.isotonic import IsotonicRegression

MINUTES = 10.0  # one segment
BOOT = 300
SEED = 20261217


def rule_baseline(x, names):
    """A deterministic stand-in for the rules: interaction counts only when the work is linked to an objective."""
    at = {n: i for i, n in enumerate(names)}
    interaction = np.nan_to_num(x[:, at["interaction_fraction"]], nan=0.0)
    linked = np.nan_to_num(x[:, at["objective_link"]], nan=0.0) > 0.5
    return np.where(linked, interaction, 0.0)


def builder_bootstrap(builder, values, rng):
    """95% interval for the mean of `values`, resampling whole builders because their segments are not independent."""
    ids, inverse = np.unique(builder, return_inverse=True)
    sums = np.bincount(inverse, weights=values)
    counts = np.bincount(inverse)
    draws = rng.integers(0, len(ids), size=(BOOT, len(ids)))
    means = sums[draws].sum(1) / counts[draws].sum(1)
    return [float(np.percentile(means, 2.5)), float(np.percentile(means, 97.5))]


def measure(pred, truth, mask, builder, attack, days, rng):
    err = pred[mask] - truth[mask]
    b = builder[mask]
    ids, inverse = np.unique(b, return_inverse=True)
    per_builder = np.bincount(inverse, weights=err * MINUTES) / days
    over = np.clip(err, 0, None)
    under = np.clip(-err, 0, None)
    out = {
        "segment_mae_minutes": float(np.abs(err).mean() * MINUTES),
        "segment_mae_ci95": [v * MINUTES for v in builder_bootstrap(b, np.abs(err), rng)],
        "signed_bias_minutes": float(err.mean() * MINUTES),
        "signed_bias_ci95": [v * MINUTES for v in builder_bootstrap(b, err, rng)],
        "builder_daily_abs_bias_minutes": float(np.abs(per_builder).mean()),
        # Time credited that was not there, and time that was there and was not credited, each as a share of true time.
        "overcredit_share": float(over.sum() / truth[mask].sum()),
        "undercredit_share": float(under.sum() / truth[mask].sum()),
        "attack_predicted_minutes": float(pred[mask & attack].mean() * MINUTES),
        "attack_truth_minutes": float(truth[mask & attack].mean() * MINUTES),
    }
    return out


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("dataset")
    parser.add_argument("--out", required=True)
    parser.add_argument("--lower", default="0.4,0.25,0.15", help="quantiles of the conservative bounds, comma separated")
    args = parser.parse_args()
    data = np.load(args.dataset, allow_pickle=False)
    x, y = data["X"], data["Y"]
    builder, split, attack = data["builder"], data["split"], data["attack"]
    names = [str(n) for n in data["feature_names"]]
    days = int(data["day"].max()) + 1
    truth = y[:, 0] + y[:, 1]
    fit, calibrate = split == "train", split == "calibration"
    # No builder may sit in two partitions: the first thing a result here depends on.
    assert all(len(set(split[builder == i])) == 1 for i in np.unique(builder)), "a builder is in two partitions"
    rng = np.random.default_rng(SEED)

    def hgb(**extra):
        return HistGradientBoostingRegressor(max_iter=70, max_leaf_nodes=15, random_state=7, **extra)

    mean_model = hgb().fit(x[fit], truth[fit])
    raw = np.clip(mean_model.predict(x), 0, 1)
    # Calibration is fitted on the calibration builders only, then applied unchanged everywhere.
    iso = IsotonicRegression(y_min=0, y_max=1, out_of_bounds="clip").fit(raw[calibrate], truth[calibrate])
    calibrated = iso.predict(raw)
    models = {
        "rules": rule_baseline(x, names),
        "boosted": raw,
        "boosted_calibrated": calibrated,
    }
    margins = {}
    for q in [float(v) for v in args.lower.split(",")]:
        lower = np.clip(hgb(loss="quantile", quantile=q).fit(x[fit], truth[fit]).predict(x), 0, 1)
        # A margin from the calibration builders so the bound does not over-credit there; none is taken from test or shift.
        margins[q] = float(np.clip(np.mean((lower - truth)[calibrate]), 0, None))
        models[f"conservative_q{int(q * 100):02d}"] = np.clip(lower - margins[q], 0, 1)

    pairs = data["ambiguity_pairs"]
    # Two worlds with the same observations and different true time: no estimator can tell them apart, so the best it
    # can do is the middle, and the error is half the gap. This is the floor under every number above.
    floor = float(np.abs(truth[pairs[:, 0]] - truth[pairs[:, 1]]).mean() / 2 * MINUTES)
    report = {"rows": int(len(x)), "builders": int(len(np.unique(builder))), "pair_floor_minutes": floor, "margins": {str(q): m for q, m in margins.items()}, "models": {}}
    for name, pred in models.items():
        report["models"][name] = {s: measure(pred, truth, split == s, builder, attack, days, rng) for s in ("calibration", "test", "shift")}
        on_pairs = np.concatenate([pairs[:, 0], pairs[:, 1]])
        report["models"][name]["paired_rows_mae_minutes"] = float(np.abs(pred[on_pairs] - truth[on_pairs]).mean() * MINUTES)
    with open(args.out, "w", encoding="utf-8") as handle:
        json.dump(report, handle, indent=1)
    print(f"{'model':28} {'split':6} {'MAE':>6} {'bias':>7} {'over%':>6} {'under%':>7} {'attack pred/true'}")
    for name, by in report["models"].items():
        for s in ("test", "shift"):
            m = by[s]
            print(f"{name:28} {s:6} {m['segment_mae_minutes']:6.3f} {m['signed_bias_minutes']:7.3f} {m['overcredit_share']*100:6.1f} {m['undercredit_share']*100:7.1f} {m['attack_predicted_minutes']:.2f}/{m['attack_truth_minutes']:.2f}")
    print(f"irreducible floor on identical-observation pairs: {floor:.3f} min per segment")


if __name__ == "__main__":
    sys.exit(main())
