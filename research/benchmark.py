# SPDX-License-Identifier: AGPL-3.0-only
"""Builder-disjoint benchmark on the fictional v3 research dataset (288,000 ten-minute segments, 2,400 builders).

It answers questions the dataset's own report left open, and nothing else:
  1. Does the reported error reproduce from the same data and settings?
  2. Does fitting the calibration partition (scored but never used in the report) help people the model never saw?
  3. Does a conservative lower bound reduce over-credit on the attack slice, and what does it cost in legitimate time?
  4. Does the preceding segment, which a live estimate has, tell apart rows that are identical on their own?
  5. At a stated false-credit risk, how much legitimate time can be credited by scaling, by a lower bound, or by
     crediting only where the estimate is narrow, and does the risk chosen on one set of builders hold on others?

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


def with_past(x, builder):
    """Appends the preceding ten-minute segment of the same builder. A live estimate has this; the next one it has not."""
    lag = np.roll(x, 1, axis=0)
    lag[builder != np.roll(builder, 1)] = np.nan
    return np.column_stack([x, lag])


def risk(credit, truth, builder, day, mask):
    """What a credit policy is judged by, each with its denominator named.

    risk_of_credited: credited time that was not there, over all credited time (a false-credit share of what is paid).
    coverage: true time that was credited, over all true time (how little legitimate work is left out).
    worst_day_risk: the 95th percentile of the same share over builder-days that were credited anything.
    """
    c, t = credit[mask], truth[mask]
    over, kept = np.clip(c - t, 0, None), np.minimum(c, t)
    cell = builder[mask].astype(np.int64) * 100 + day[mask]
    _, inverse = np.unique(cell, return_inverse=True)
    paid = np.bincount(inverse, weights=c)
    wrong = np.bincount(inverse, weights=over)
    paid_cells = paid > 0
    return {
        "risk_of_credited": float(over.sum() / max(c.sum(), 1e-9)),
        "coverage": float(kept.sum() / t.sum()),
        "worst_day_risk": float(np.percentile(wrong[paid_cells] / paid[paid_cells], 95)) if paid_cells.any() else 0.0,
        "credited_share_of_true": float(c.sum() / t.sum()),
    }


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

    # The preceding segment: what a live estimate can use. Alone it breaks some identical-row ambiguity.
    xp = with_past(x, builder)
    past = np.clip(hgb().fit(xp[fit], truth[fit]).predict(xp), 0, 1)
    models["boosted_past_segment"] = past
    iso_past = IsotonicRegression(y_min=0, y_max=1, out_of_bounds="clip").fit(past[calibrate], truth[calibrate])
    base = iso_past.predict(past)
    lo = np.clip(hgb(loss="quantile", quantile=0.2).fit(xp[fit], truth[fit]).predict(xp), 0, 1)
    hi = np.clip(hgb(loss="quantile", quantile=0.8).fit(xp[fit], truth[fit]).predict(xp), 0, 1)
    width = np.clip(hi - lo, 0, 1)
    day = data["day"]

    def largest(candidates, make, alpha):
        """The least cautious setting whose risk on the calibration builders is within alpha; nothing from test or shift."""
        best = None
        for c in candidates:
            if risk(make(c), truth, builder, day, calibrate)["risk_of_credited"] <= alpha:
                best = c if best is None or risk(make(c), truth, builder, day, calibrate)["coverage"] > risk(make(best), truth, builder, day, calibrate)["coverage"] else best
        return best

    policies = {}
    for alpha in (0.05, 0.10, 0.15):
        key = f"{int(alpha * 100):02d}"
        # Scale the estimate down by one factor.
        lam = largest(np.linspace(0.05, 1.0, 40), lambda v: base * v, alpha)
        # Credit only where the estimate is narrow, and keep the rest provisional (no credit until reviewed).
        tau = largest(np.quantile(width[calibrate], np.linspace(0.05, 1.0, 40)), lambda v: np.where(width <= v, base, 0.0), alpha)
        # Both: the lower bound of a narrow estimate.
        both = largest(np.quantile(width[calibrate], np.linspace(0.05, 1.0, 40)), lambda v: np.where(width <= v, np.minimum(base, lo + 0.5 * width), 0.0), alpha)
        made = {
            "scale": None if lam is None else base * lam,
            "narrow_only": None if tau is None else np.where(width <= tau, base, 0.0),
            "narrow_lower_bound": None if both is None else np.where(width <= both, np.minimum(base, lo + 0.5 * width), 0.0),
        }
        policies[key] = {
            name: None if credit is None else {sp: risk(credit, truth, builder, day, split == sp) for sp in ("calibration", "test", "shift")}
            for name, credit in made.items()
        }

    # SCoRE-style marginal risk control (Bai and Jin 2026, algorithm 1): credit a segment only when
    # (1 + sum of calibration over-credit at scores no higher than this one) / (n + 1) <= alpha. Under exchangeability of
    # calibration and new segments this keeps the expected over-credit per segment, counting uncredited ones as zero,
    # at or below alpha. Segments are not exchangeable across builders, and the shift partition breaks it on purpose.
    # The score that maximises power is the expected over-credit itself (their theorem 4.6), so it is learned: the
    # over-credit of out-of-fold predictions on the training builders, regressed on the observations.
    from sklearn.model_selection import GroupKFold

    train_ix = np.flatnonzero(fit)
    oof = np.zeros(len(x))
    for a, b in GroupKFold(n_splits=3).split(train_ix, groups=builder[train_ix]):
        oof[train_ix[b]] = hgb().fit(xp[train_ix[a]], truth[train_ix[a]]).predict(xp[train_ix[b]])
    over_model = hgb().fit(xp[fit], np.clip(np.clip(oof, 0, 1) - truth, 0, None)[fit])
    score = np.clip(over_model.predict(xp), 0, 1)
    over_cal = np.clip(base - truth, 0, None)[calibrate]
    order = np.argsort(score[calibrate], kind="stable")
    ranked_scores, running = score[calibrate][order], np.cumsum(over_cal[order])
    n = int(calibrate.sum())
    at = np.searchsorted(ranked_scores, score, side="right")
    seen = np.concatenate([[0.0], running])[at]
    mdr = {}
    for alpha in (0.005, 0.01, 0.02, 0.04):
        go = (1 + seen) / (n + 1) <= alpha
        credit = np.where(go, base, 0.0)
        mdr[str(alpha)] = {
            sp: {**risk(credit, truth, builder, day, split == sp), "marginal_overcredit_per_segment": float(np.clip(credit - truth, 0, None)[split == sp].mean()), "deployed_share": float(go[split == sp].mean())}
            for sp in ("calibration", "test", "shift")
        }
    policies["score_mdr"] = mdr
    # The same target met by one scale factor for everything, chosen on the calibration builders: the plain alternative.
    for alpha in mdr:
        best = max((v for v in np.linspace(0, 1, 201) if np.clip(base * v - truth, 0, None)[calibrate].mean() <= float(alpha)), default=0.0)
        credit = base * best
        mdr[alpha]["scale_instead"] = {
            sp: {**risk(credit, truth, builder, day, split == sp), "marginal_overcredit_per_segment": float(np.clip(credit - truth, 0, None)[split == sp].mean())}
            for sp in ("test", "shift")
        }

    pairs = data["ambiguity_pairs"]
    # Two rows with the same 20 features and different true time: an estimator that sees only those features must give
    # both the same answer, so its error on the pair is at least half the gap. That bounds this input, not the corpus.
    floor = float(np.abs(truth[pairs[:, 0]] - truth[pairs[:, 1]]).mean() / 2 * MINUTES)
    report = {"rows": int(len(x)), "builders": int(len(np.unique(builder))), "pair_floor_minutes": floor, "margins": {str(q): m for q, m in margins.items()}, "models": {}}
    report["policies_at_alpha"] = policies
    # Identical on one segment is not identical on the run: how many pairs stay identical once the preceding segment is seen.
    same_row = np.array([np.array_equal(x[i], x[j], equal_nan=True) for i, j in pairs])
    same_run = np.array([np.array_equal(xp[i], xp[j], equal_nan=True) for i, j in pairs])
    report["pairs_identical_on_row"] = float(same_row.mean())
    report["pairs_identical_with_preceding_segment"] = float(same_run.mean())
    report["pair_floor_with_preceding_segment_minutes"] = float(np.abs(truth[pairs[same_run, 0]] - truth[pairs[same_run, 1]]).mean() / 2 * MINUTES) if same_run.any() else None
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
    print(f"pairs identical on the row: {report['pairs_identical_on_row']:.0%}; still identical with the preceding segment: {report['pairs_identical_with_preceding_segment']:.0%}")
    print(f"half the truth gap, on pairs identical on the row: {floor:.3f} min per segment")
    print("SCoRE marginal risk control: target alpha vs realized over-credit per segment (fraction of a segment), deployed share, coverage")
    for alpha, by in policies["score_mdr"].items():
        print(f"  alpha {alpha:6} " + "  ".join(f"{sp}: {by[sp]['marginal_overcredit_per_segment']:.4f} dep {by[sp]['deployed_share']*100:4.1f}% cov {by[sp]['coverage']*100:4.1f}%" for sp in ("test", "shift")) + "   | one scale factor: " + "  ".join(f"{sp}: {by['scale_instead'][sp]['marginal_overcredit_per_segment']:.4f} cov {by['scale_instead'][sp]['coverage']*100:4.1f}%" for sp in ("test", "shift")))
    print("policy (chosen on calibration builders for risk_of_credited <= alpha)  split: risk, coverage")
    for alpha, by in policies.items():
        if alpha == "score_mdr":
            continue
        for name, res in by.items():
            if res is None:
                print(f"  alpha {alpha}% {name:20} no setting met it")
                continue
            print(f"  alpha {alpha}% {name:20} " + "  ".join(f"{sp}: {res[sp]['risk_of_credited']*100:4.1f}% {res[sp]['coverage']*100:4.1f}%" for sp in ("test", "shift")))


if __name__ == "__main__":
    sys.exit(main())
