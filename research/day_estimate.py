# SPDX-License-Identifier: AGPL-3.0-only
"""Estimate daily totals on simulated days. No intervals, credits or production inputs."""

import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import subprocess

import numpy as np

from adaption import CLASSES
from evaluate import REPO, acts, load, run_history

REFERENCE = REPO / "models/synthetic-v1"
MINUTE = 60000


def features(events, base):
    """Only observed inputs and the signed replay. No labels, split, persona or simulation cutoff."""
    times = acts(events)
    if not times:
        return None
    _, tasks, execution, quick_repeats, repeated_minutes = run_history(events)
    gaps = np.zeros((2, 4))
    first = last = events[0]["occurred_at_ms"]
    sparse = True
    for e in events:
        at, kind = e["occurred_at_ms"], e["event_type"]
        prompt = kind == "human.prompt.submit" and e["actor"] == "human"
        if e["actor"] == "human" and kind not in ("human.prompt.submit", "human.intervention"):
            sparse = False
        # A gap before submitting a prompt may include unobserved composition.
        gap = max(0, at - last) / MINUTE
        if gap:
            for j, (low, high) in enumerate(((0, 2), (2, 10), (10, 30), (30, 1440))):
                gaps[int(prompt), j] += max(0, min(gap, high) - low)
        last = max(last, at + (e.get("duration_ms") or 0))
    extent = (last - first) / MINUTE
    pauses = np.array([max(0, c - b) / MINUTE for (_, b), (c, _) in zip(times, times[1:])])
    x = np.array([*base, *execution, quick_repeats, repeated_minutes, extent, len(times), tasks,
                  sum(b - a for a, b in times) / MINUTE,
                  pauses.clip(0, 10).sum(), np.maximum(pauses - 10, 0).sum(), 1, *gaps.flat])
    return sparse, extent, x


def baseline(path, cutoff):
    result = json.loads(subprocess.check_output([
        REPO / "target/release/tandem-server", "replay", path, "--cutoff-ms", str(cutoff),
        "--model-dir", REFERENCE / "bundle", "--model-trust", REFERENCE / "trust.json",
    ]))
    human, both = result["learned_human"], result["learned_delegated"]
    if human["fallback"] or both["fallback"] or human["broken"] or both["broken"]:
        raise ValueError("need a valid signed replay")
    return np.array([human["credit_hours"], both["credit_hours"], both["delegated_hours"],
                     result["strict-v1"]["counted_hours"], result["delegated-v2"]["counted_hours"]]) * 60


def labelled_minutes(labels, session):
    # The synthetic generator leaves a day for late evidence after work ends.
    cutoff = session["cutoff_ms"]
    start, stop = session.get("label_window_ms", [0, cutoff])
    if any(type(t) is not int for t in (start, stop, cutoff)) or not 0 <= start < stop <= cutoff:
        raise ValueError("invalid label window")
    totals = Counter()
    end = start
    for span in labels:
        a, b, kind = span["from_ms"], span["to_ms"], span["class"]
        if (type(a) is not int or type(b) is not int or a != end or not a < b <= stop
                or kind not in CLASSES or kind == "unknown"):
            raise ValueError("need contiguous, fully labelled days")
        totals[kind] += (b - a) / MINUTE
        end = b
    if end != stop:
        raise ValueError("incomplete label window")
    return totals


def dataset(root, split):
    manifest = json.loads((root / "dataset.json").read_text())
    if manifest["schema"] != "tandem.dataset.v1" or manifest["data"] != "synthetic":
        raise ValueError("only generated days are supported")
    builders = {}
    for s in manifest["sessions"]:
        if builders.setdefault(s["builder"], s["split"]) != s["split"]:
            raise ValueError("builder crosses splits")
        if any((root / s[k]).resolve().parent != root.resolve() for k in ("events", "labels")):
            raise ValueError("session outside dataset")

    def example(s):
        events, labels = load(root, s)
        totals = labelled_minutes(labels, s)
        events = sorted((e for e in events if e["occurred_at_ms"] < s["cutoff_ms"]),
                        key=lambda e: (e["occurred_at_ms"], e["event_id"]))
        base = baseline(root / s["events"], s["cutoff_ms"]) if events else np.zeros(5)
        observed = features([e for e in events if e["event_type"] != "agent.run.liveness"], base)
        h = totals["eligible_human"]
        return observed, base[:2], np.array([h, h + totals["eligible_delegated"]])

    with ThreadPoolExecutor(4) as pool:
        return list(pool.map(example, (s for s in manifest["sessions"] if s["split"] == split)))


def fit(days):
    """Two ridge regressions on signed estimate errors, one per observation pattern."""
    weights = []
    for sparse in (False, True):
        rows = [(obs[2], target - base) for obs, base, target in days if obs and obs[0] == sparse]
        if not rows:
            raise ValueError("need both sparse and rich training days")
        x, y = map(np.array, zip(*rows))
        scale = x.std(axis=0).clip(1)
        x /= scale
        w = np.linalg.solve(x.T @ x + 3 * np.eye(x.shape[1]), x.T @ y)
        weights.append(w / scale[:, None])
    return np.array(weights)


def predict(weights, obs, base):
    if obs is None:
        return base
    sparse, extent, x = obs
    return np.maximum.accumulate(np.clip(base + x @ weights[int(sparse)], 0, extent))


def report(weights, days):
    def metrics(errors):
        return dict(mae=np.abs(errors).mean(axis=0).round(2).tolist(),
                    bias=errors.mean(axis=0).round(2).tolist(),
                    over=np.maximum(errors, 0).mean(axis=0).round(2).tolist())

    before, after = [], []
    for obs, base, target in days:
        before.append(base - target)
        after.append(predict(weights, obs, base) - target)
    return dict(days=len(days), baseline=metrics(np.array(before)), forecast=metrics(np.array(after)))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("training", type=Path, nargs="+")
    parser.add_argument("evaluation", type=Path)
    args = parser.parse_args()
    weights = fit([day for root in args.training for day in dataset(root, "train")])
    test = dataset(args.evaluation, "test")
    if not test:
        raise ValueError("empty test split")
    results = {"minutes": ["human", "including_delegation"], "all": report(weights, test)}
    for flag, name in enumerate(("rich", "sparse")):
        group = [row for row in test if row[0] and row[0][0] == flag]
        if group:
            results[name] = report(weights, group)
    print(json.dumps(results, indent=2))


if __name__ == "__main__":
    main()
