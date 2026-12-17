# SPDX-License-Identifier: AGPL-3.0-only
"""Questions about the evidence ledger in adversarial.py, one at a time, each against the plain version.

1. Does it reproduce? The adversarial benchmark is run twice and compared.
2. Does treating the client's evidence as one origin (instead of independent witnesses) help or hurt?
3. How sensitive is it to the saturation constant?
4. Are hand-set evidence strengths better or worse than strengths fitted on training builders?
5. Does reading an unobserved workflow as unavailable (middle confidence) rather than unsupported (zero) help the
   legitimate work that few sources can see?

All of it on the fictional world in adversarial.py. A result here says how the ledger behaves when that generator is true
and nothing about real builders. Needs numpy and scikit-learn.

    python research/ledger_study.py --out ledger_study.json
"""

import argparse
import json
import sys
from pathlib import Path

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
import adversarial as adv  # noqa: E402

ALPHA = 0.02


def study(x, truth, builder, day, family, attack, parts, cols, label, holds, options, kind="ledger"):
    fit0, cal0, test = parts
    rows = {}
    for out in holds:
        gone = family == (adv.LEGIT + adv.ATTACK).index(out) if out else np.zeros(len(x), bool)
        credit = adv.make_estimator(kind, x, truth, builder, fit0 & ~gone, cal0 & ~gone, cols, (ALPHA,), options=options)
        c = credit(x, ALPHA)
        m = adv.metrics(c, truth, family, attack, test)
        legit_by_family = {n: m["families"][n] for n in adv.LEGIT}
        atk = np.flatnonzero(test & attack)
        atk = atk[np.random.default_rng(3).permutation(len(atk))[:600]]
        pool = x[fit0 & ~attack]
        probed = adv.adaptive_attacker(lambda r: credit(r, ALPHA), x, atk, pool, 100, np.random.default_rng(5))
        rows[out or "none"] = {
            "legit_recall": m["legit_recall"], "unattended_recall": m["unattended_recall"], "attack_credit": m["attack_unsupported_share"],
            "worst_legit_family": m["worst_legit_family_recall"], "unfamiliar_workflow": legit_by_family["unfamiliar_workflow"],
            "held_out_family_credit": m["families"][out] if out else None, "attacker_100_probes": float(probed.mean()),
        }
    return label, rows


def fitted_quality(x, truth, fit, cols, tries=150):
    """Evidence strengths fitted on the training builders only: a random search around the hand-set values that minimises
    the mean absolute error of the calibrated credit. Crude on purpose: a fit that needs more machinery than this is a
    fit that has begun to learn the generator."""
    from sklearn.isotonic import IsotonicRegression
    rng = np.random.default_rng(11)
    base = {name: q for name, q, *_ in adv.LEGIT_QUALITIES} if hasattr(adv, "LEGIT_QUALITIES") else {name: q for name, q, *_ in adv.LEDGER}
    z, t = x[fit][:, cols], truth[fit]

    def error(q):
        c = adv.ledger(z, cols, quality=q)
        return float(np.abs(IsotonicRegression(y_min=0, y_max=1, out_of_bounds="clip").fit(c, t).predict(c) - t).mean())

    best, score = dict(base), error(base)
    for _ in range(tries):
        trial = {k: float(np.clip(v * np.exp(rng.normal(0, .5)), .02, .99)) for k, v in best.items()}
        e = error(trial)
        if e < score:
            best, score = trial, e
    return best, score


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--out", required=True)
    args = parser.parse_args()
    rng = np.random.default_rng(adv.SEED)
    x, truth, builder, day, family, attack, has_ci = adv.world(rng, 900)
    again = adv.world(np.random.default_rng(adv.SEED), 900)
    same = all(np.array_equal(a, b, equal_nan=True) if a.dtype.kind == "f" else np.array_equal(a, b) for a, b in zip((x, truth, builder, day, family, attack, has_ci), again))
    print(f"1. Same seed gives the same world: {same}")
    part = np.select([builder < 540, builder < 720], ["train", "cal"], "test")
    parts = (part == "train", part == "cal", part == "test")
    index = {n: i for i, n in enumerate(adv.NAMES)}
    cols = [index[c] for g in adv.GROUPS for c in adv.GROUPS[g]]
    holds = [None, "heartbeat_spam", "forged_client"]
    configs = [("independent noisy-or, tau 5 (the benchmark's ledger)", {})]
    configs += [(f"independent, tau {t}", {"tau": t}) for t in (1, 2, 10, 20)]
    configs += [("client evidence is one origin, tau 5", {"combine": "origin"}),
                ("client evidence is one origin, tau 2", {"combine": "origin", "tau": 2}),
                ("unobserved workflow read as unavailable", {"blind": "middle"})]
    quality, fit_error = fitted_quality(x, truth, parts[0], cols)
    configs.append(("strengths fitted on training builders", {"quality": quality}))
    configs.append(("fitted strengths, client one origin", {"quality": quality, "combine": "origin"}))
    results = {}
    print(f"\n{'configuration':56} {'held out':16} {'legit':>6} {'unatt':>6} {'attack':>7} {'family':>7} {'worst legit':>11} {'unfamiliar':>10} {'attacker':>8}")
    for label, options in configs:
        _, rows = study(x, truth, builder, day, family, attack, parts, cols, label, holds, options)
        results[label] = rows
        for out, r in rows.items():
            fam = r["held_out_family_credit"]
            print(f"{label:56} {out:16} {r['legit_recall']*100:5.1f}% {r['unattended_recall']*100:5.1f}% {r['attack_credit']*100:6.1f}% "
                  f"{(fam*100 if fam is not None else float('nan')):6.1f}% {r['worst_legit_family']*100:10.1f}% {r['unfamiliar_workflow']*100:9.1f}% {r['attacker_100_probes']:8.3f}")
    print("\nFitted strengths against the hand-set ones:")
    for name, q, *_ in adv.LEDGER:
        print(f"  {name:26} set {q:.2f}  fitted {quality[name]:.2f}")
    results["fitted_quality"] = quality
    results["reproduces"] = bool(same)
    with open(args.out, "w", encoding="utf-8") as handle:
        json.dump(results, handle, indent=1)


if __name__ == "__main__":
    main()
