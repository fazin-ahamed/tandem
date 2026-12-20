# SPDX-License-Identifier: AGPL-3.0-only
"""Offline trainer: duration-weighted multiclass gradient boosting over oblivious trees.

Uses NumPy when installed for faster histograms, with a standard-library fallback.
It reads feature rows written by `tandem-server export-features` and writes a
`tandem.tree-ensemble.v1` file for the Rust runtime. It never sees events, so it cannot read them differently
from the server. Nothing here runs in production.

    python3 research/train.py rows.jsonl --out model.json --parity parity.json
"""

import argparse
import bisect
import json
import math
import sys

try:
    import numpy as np
except ImportError:
    np = None

MISSING = -1.0  # every observed feature is a count, a flag or a duration, so none is negative
MAX_BINS = 16


def load(path):
    with open(path, encoding="utf-8") as handle:
        header = json.loads(handle.readline())
        if header.get("schema") != "tandem.rows.v1":
            sys.exit("not a tandem.rows.v1 file")
        rows = [json.loads(line) for line in handle if line.strip()]
    return header, rows


def thresholds(values):
    """Up to MAX_BINS split points between distinct observed values."""
    distinct = sorted(set(values))
    if len(distinct) < 2:
        return []
    middles = [(a + b) / 2 for a, b in zip(distinct, distinct[1:])]
    if len(middles) <= MAX_BINS:
        return middles
    ordered = sorted(values)
    picked = set()
    for i in range(1, MAX_BINS + 1):
        at = ordered[(len(ordered) - 1) * i // (MAX_BINS + 1)]
        picked.add(middles[min(bisect.bisect_left(middles, at), len(middles) - 1)])
    return sorted(picked)


def softmax(scores):
    top = max(scores)
    exps = [math.exp(s - top) for s in scores]
    total = sum(exps)
    return [e / total for e in exps]


def probabilities(scores):
    exps = np.exp(scores - scores.max(axis=1, keepdims=True))
    return exps / exps.sum(axis=1, keepdims=True)


def group_weights(rows, shares=None):
    """Labelled time, scaled so one builder with a very long day does not outvote the others. `shares` gives a named
    builder that fraction of the whole; the rest split what is left equally."""
    totals = {}
    for row in rows:
        totals[row["builder"]] = totals.get(row["builder"], 0) + row["weight_ms"]
    everything = sum(totals.values())
    named = {b: s for b, s in (shares or {}).items() if b in totals}
    others = len(totals) - len(named)
    left = 1.0 - sum(named.values()) if others else 0.0
    share = {b: named.get(b, left / others if others else 0.0) for b in totals}
    scale = everything / sum(share.values())
    return [row["weight_ms"] / totals[row["builder"]] * share[row["builder"]] * scale / 60000.0 for row in rows]


def fit_tree(bins, cuts, grad, hess, depth, classes, l2):
    n = len(grad)
    if np is not None:
        leaf = np.zeros(n, dtype=np.intp)
        columns = np.ascontiguousarray(np.concatenate((grad, hess), axis=1).T)
    else:
        leaf = [0] * n
    splits = []
    for level in range(depth):
        leaves = 1 << level
        best = None
        for feature, points in enumerate(cuts):
            if not points:
                continue
            width = len(points) + 1
            column = bins[feature]
            if np is not None:
                # Flatten (leaf, bin) so each class needs only one histogram, in row order.
                index = leaf * width + column
                hist = np.stack([np.bincount(index, c, minlength=leaves * width) for c in columns])
                g, h = hist.T.reshape(leaves, width, 2, classes).transpose(2, 0, 1, 3).reshape(2, leaves, -1).tolist()
            else:
                g = [[0.0] * (width * classes) for _ in range(leaves)]
                h = [[0.0] * (width * classes) for _ in range(leaves)]
                for i in range(n):
                    gl, hl = g[leaf[i]], h[leaf[i]]
                    at = column[i] * classes
                    gi, hi = grad[i], hess[i]
                    for k in range(classes):
                        gl[at + k] += gi[k]
                        hl[at + k] += hi[k]
            gain = [0.0] * len(points)
            for gl, hl in zip(g, h):
                total_g = [sum(gl[k::classes]) for k in range(classes)]
                total_h = [sum(hl[k::classes]) for k in range(classes)]
                left_g = [0.0] * classes
                left_h = [0.0] * classes
                for cut in range(len(points)):
                    for k in range(classes):
                        left_g[k] += gl[cut * classes + k]
                        left_h[k] += hl[cut * classes + k]
                        right_g = total_g[k] - left_g[k]
                        right_h = total_h[k] - left_h[k]
                        gain[cut] += left_g[k] ** 2 / (left_h[k] + l2)
                        gain[cut] += right_g**2 / (right_h + l2)
            for cut, value in enumerate(gain):
                if best is None or value > best[0] + 1e-12:
                    best = (value, feature, cut)
        if best is None:
            break
        _, feature, cut = best
        splits.append((feature, cut))
        if np is not None:
            leaf = (leaf << 1) | (bins[feature] > cut)
        else:
            for i in range(n):
                leaf[i] = (leaf[i] << 1) | (1 if bins[feature][i] > cut else 0)
    count = 1 << len(splits)
    if np is not None:
        g, h = np.stack([np.bincount(leaf, c, minlength=count) for c in columns]).reshape(2, classes, count)
        return splits, (-g.T / (h.T + l2)).tolist(), leaf
    g = [[0.0] * classes for _ in range(count)]
    h = [[0.0] * classes for _ in range(count)]
    for i in range(n):
        for k in range(classes):
            g[leaf[i]][k] += grad[i][k]
            h[leaf[i]][k] += hess[i][k]
    values = [[-g[a][k] / (h[a][k] + l2) for k in range(classes)] for a in range(count)]
    return splits, values, leaf


def log_loss(scores, sums, weights):
    """`sums` holds each group's weighted labels, `weights` its total weight."""
    total = 0.0
    for s, t in zip(scores, sums):
        p = softmax(s)
        total -= sum(share * math.log(max(q, 1e-12)) for share, q in zip(t, p) if share > 0)
    return total / max(sum(weights), 1e-12)


def gather(columns, targets, weights):
    """Rows that fall in the same bin of every feature always get the same score, so they can be summed once and
    trained as one. Exact, and several times faster."""
    merged = {}
    for key, y, w in zip(zip(*columns), targets, weights):
        entry = merged.get(key)
        if entry is None:
            entry = merged[key] = [0.0, [0.0] * len(y)]
        entry[0] += w
        for k, share in enumerate(y):
            entry[1][k] += w * share
    bins = [list(column) for column in zip(*merged)]
    return bins, [e[0] for e in merged.values()], [e[1] for e in merged.values()]


def train(header, rows, rounds, depth, rate, l2, shares=None, patience=0):
    train_rows = [r for r in rows if r["split"] == "train"]
    check_rows = [r for r in rows if r["split"] == "calibration"]
    if not train_rows:
        sys.exit("no training rows")
    # A class nobody labelled gets no output at all, rather than a guessed one.
    present = [k for k in range(len(header["classes"])) if any(r["y"][k] > 0 for r in train_rows)]
    classes = len(present)
    filled = [[MISSING if v is None else float(v) for v in r["x"]] for r in train_rows]
    columns = list(zip(*filled))
    cuts = [thresholds(column) for column in columns]
    used = [f for f, points in enumerate(cuts) if points]
    cuts = [cuts[f] for f in used]
    def binned(table):
        return [[bisect.bisect_left(cuts[j], row[f]) for row in table] for j, f in enumerate(used)]

    targets = [[r["y"][k] for k in present] for r in train_rows]
    bins, totals, sums = gather(binned(filled), targets, group_weights(train_rows, shares))
    if np is not None:
        bins = np.asarray(bins, dtype=np.intp)
    # The calibration builders say when another tree stops helping people the trees never saw.
    held = None
    if check_rows and patience:
        unseen = [[MISSING if v is None else float(v) for v in r["x"]] for r in check_rows]
        held = gather(binned(unseen), [[r["y"][k] for k in present] for r in check_rows], group_weights(check_rows))

    share = [sum(t[k] for t in sums) for k in range(classes)]
    base = [math.log(max(s / sum(share), 1e-6)) for s in share]
    scores = [list(base) for _ in totals]
    held_scores = [list(base) for _ in held[1]] if held else []
    if np is not None:
        scores = np.array(scores)
        totals = np.asarray(totals)[:, None]
        sums = np.asarray(sums)
        if held:
            held_scores = np.array(held_scores)
            held_bins, held_weights, held_sums = map(np.asarray, held)
    trees, best = [], (math.inf, 0)
    for _ in range(rounds):
        if np is not None:
            p = probabilities(scores)
            grad = totals * p - sums
            hess = totals * np.maximum(p * (1 - p), 1e-6)
        else:
            grad, hess = [], []
            for s, t, w in zip(scores, sums, totals):
                p = softmax(s)
                grad.append([w * p[k] - t[k] for k in range(classes)])
                hess.append([w * max(p[k] * (1 - p[k]), 1e-6) for k in range(classes)])
        splits, values, leaf = fit_tree(bins, cuts, grad, hess, depth, classes, l2)
        if not splits:
            break
        values = [[round(v * rate, 6) for v in row] for row in values]
        if np is not None:
            scores += np.asarray(values)[leaf]
        else:
            for s, a in zip(scores, leaf):
                for k in range(classes):
                    s[k] += values[a][k]
        trees.append(
            {
                "kind": "oblivious",
                "splits": [{"feature": f, "threshold": cuts[f][c]} for f, c in splits],
                "leaves": values,
            }
        )
        if held:
            if np is not None:
                indices = np.zeros(len(held_scores), dtype=np.intp)
                for f, c in splits:
                    indices = (indices << 1) | (held_bins[f] > c)
                held_scores += np.asarray(values)[indices]
                loss = float(-(held_sums * np.log(np.maximum(probabilities(held_scores), 1e-12))).sum()
                             / max(held_weights.sum(), 1e-12))
            else:
                for i, s in enumerate(held_scores):
                    a = 0
                    for f, c in splits:
                        a = (a << 1) | (1 if held[0][f][i] > c else 0)
                    for k in range(classes):
                        s[k] += values[a][k]
                loss = log_loss(held_scores, held[2], held[1])
            if loss < best[0] - 1e-5:
                best = (loss, len(trees))
            elif len(trees) - best[1] >= patience:
                break
    if held:
        del trees[best[1] :]

    model = {
        "schema": "tandem.tree-ensemble.v1",
        "feature_schema_version": header["feature_schema_version"],
        "features": [header["features"][f] for f in used],
        "classes": [header["classes"][k] for k in present],
        "missing_default": [MISSING] * len(used),
        "base": [round(b, 6) for b in base],
        "trees": trees,
    }
    report = {
        "train_rows": len(train_rows),
        "calibration_rows": len(check_rows),
        "distinct_train_rows": len(totals),
        "features_used": len(used),
        "trees": len(trees),
    }
    if held:
        report["calibration_log_loss"] = round(best[0], 6)
    return model, report


def predict(model, header, x):
    """What this model file says about one row, read the way the format is documented and not from training
    state, so the runtime can be held to it."""
    at = {name: i for i, name in enumerate(header["features"])}
    values = []
    for name, default in zip(model["features"], model["missing_default"]):
        value = x[at[name]]
        values.append(default if value is None else float(value))
    scores = list(model["base"])
    for tree in model["trees"]:
        leaf = 0
        for split in tree["splits"]:
            leaf = (leaf << 1) | (1 if values[split["feature"]] > split["threshold"] else 0)
        scores = [s + v for s, v in zip(scores, tree["leaves"][leaf])]
    shares = dict(zip(model["classes"], softmax(scores)))
    return [shares.get(name, 0.0) for name in header["classes"]]


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("rows")
    parser.add_argument("--out", required=True)
    parser.add_argument("--parity", help="where to write predictions the runtime must reproduce")
    parser.add_argument("--rounds", type=int, default=200)
    parser.add_argument("--depth", type=int, default=3)
    parser.add_argument("--rate", type=float, default=0.2)
    parser.add_argument("--l2", type=float, default=1.0)
    parser.add_argument("--patience", type=int, default=15,
                        help="stop after this many trees that do not help the calibration builders; 0 never stops")
    parser.add_argument("--share", action="append", default=[], metavar="BUILDER=FRACTION",
                        help="give one builder this fraction of the training weight")
    args = parser.parse_args()
    if not (1 <= args.rounds <= 512 and 1 <= args.depth <= 8):
        sys.exit("rounds must be 1 to 512 and depth 1 to 8")
    shares = {name: float(value) for name, _, value in (s.rpartition("=") for s in args.share)}
    if not (all(v > 0 for v in shares.values()) and sum(shares.values()) < 1):
        sys.exit("shares must be positive and add to less than 1")
    header, rows = load(args.rows)
    model, report = train(header, rows, args.rounds, args.depth, args.rate, args.l2, shares, args.patience)
    with open(args.out, "w", encoding="utf-8") as handle:
        json.dump(model, handle, separators=(",", ":"))
    if args.parity:
        held = [r for r in rows if r["split"] == "test"]
        sample = held[:: max(len(held) // 64, 1)][:64]
        cases = [{"x": r["x"], "p": predict(model, header, r["x"])} for r in sample]
        with open(args.parity, "w", encoding="utf-8") as handle:
            json.dump(cases, handle)
    print(json.dumps(report))


if __name__ == "__main__":
    main()
