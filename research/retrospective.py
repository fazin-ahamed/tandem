# SPDX-License-Identifier: AGPL-3.0-only
"""Offline occupancy estimates from past and future observations. Never exports credit."""

import argparse
from collections import defaultdict
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import subprocess

import numpy as np

from adaption import CLASSES as LABELS
from evaluate import ACTS, REPO, load

STEP = 30_000
LIMIT = 600_000
CLASSES = ("eligible_human", "eligible_delegated")


def features(events, cutoff):
    """Thirty-second grid plus observed boundaries. The grid never depends on annotations."""
    stream = sorted((e for e in events if e["occurred_at_ms"] < cutoff and
                     e["event_type"] != "agent.run.liveness"), key=lambda e: (e["occurred_at_ms"], e.get("sequence", 0), e.get("event_id", "")))
    if not stream:
        return np.empty((0, 2), dtype=np.int64), None
    times = defaultdict(list)
    spans, runs, completed, prompts, reviews = [], {}, [], set(), defaultdict(list)
    boundaries = set()
    for e in stream:
        a, kind = e["occurred_at_ms"], e["event_type"]
        b = min(cutoff, a + (e.get("duration_ms") or 0))
        task = e.get("project_id"), e.get("root_task_id")
        run = task, e.get("device_id"), e.get("source_id"), e.get("run_id")
        if e["actor"] == "human" and kind in ACTS:
            times["act"].append(a)
            times["end"].append(b)
            boundaries.update((a, b))
            if b > a:
                spans.append((a, b))
            if kind == "human.prompt.submit":
                times["prompt"].append(a)
                prompts.add(task)
            else:
                times["work"].append(a)
                if all(task):
                    reviews[task].append(a)
            if kind == "human.intervention":
                times["decision"].append(a)
        elif e["actor"] == "agent":
            times["agent"].append(a)
            if kind == "agent.run.start":
                runs[run] = a, all(task) and task in prompts
                boundaries.add(a)
            elif kind == "agent.run.end" and run in runs:
                start, directed = runs.pop(run)
                completed.append((start, a, task, directed, e["payload"]["status"] == "failed"))
                boundaries.add(a)
        elif kind == "presence.change":
            state = e["payload"]["state"]
            times["away" if state in ("lock", "idle", "suspend") else "back"].append(a)
            boundaries.add(a)
    first = max(0, stream[0]["occurred_at_ms"] - LIMIT)
    last = min(cutoff, max(stream[-1]["occurred_at_ms"], max(boundaries, default=0)) + LIMIT)
    edges = np.unique([*range(first, last, STEP), *boundaries, last])
    bins = np.stack((edges[:-1], edges[1:]), axis=1)
    t = (edges[:-1] + edges[1:]) // 2
    columns = []
    for name in ("act", "end", "work", "prompt", "decision", "agent", "away", "back"):
        marks = np.array([-10**15, *sorted(times[name]), 10**15], dtype=np.int64)
        j = np.searchsorted(marks, t, side="right")
        columns.extend([np.minimum(t - marks[j-1], 3600000), np.minimum(marks[j] - t, 3600000)])
    active = np.zeros(len(t))
    for a, b in spans:
        active[np.searchsorted(t, a):np.searchsorted(t, b)] = 1
    live, asked, checked, failed = np.zeros((4, len(t)))
    for a, b, task, directed, error in completed:
        window = slice(np.searchsorted(t, a), np.searchsorted(t, b))
        live[window] += 1
        asked[window] += directed
        checked[window] += directed and any(0 <= at - b <= 86400000 for at in reviews[task])
        failed[window] += error
    columns.extend([active, live, asked, checked, failed])
    return bins, np.column_stack(columns).astype("float32")


def records(root, split, extract=features):
    data = json.loads((root / "dataset.json").read_text())
    if data["schema"] != "tandem.dataset.v1" or data["data"] != "synthetic":
        raise ValueError("synthetic datasets only")
    builders = {}
    for s in data["sessions"]:
        if builders.setdefault(s["builder"], s["split"]) != s["split"]:
            raise ValueError("builder crosses splits")
        if any((root / s[k]).resolve().parent != root.resolve() for k in ("events", "labels")):
            raise ValueError("session outside dataset")
    for s in data["sessions"]:
        if s["split"] != split:
            continue
        events, labels = load(root, s)
        bins, x = extract(events, s["cutoff_ms"])
        # Compute overlap in milliseconds. Unknown time is excluded from fitting and evaluation.
        weights = np.zeros((len(bins), 3))
        truth = np.zeros(2)
        if not labels:
            raise ValueError("missing timeline")
        end = labels[0]["from_ms"]
        for label in labels:
            a, b, kind = label["from_ms"], label["to_ms"], label["class"]
            if kind not in LABELS or a != end or b <= a or b > s["cutoff_ms"]:
                raise ValueError("invalid timeline")
            end = b
            if kind == "unknown":
                continue
            lane = CLASSES.index(kind) if kind in CLASSES else 2
            if lane < 2:
                truth[lane] += b - a
            weights[:, lane] += np.maximum(0, np.minimum(bins[:, 1], b) - np.maximum(bins[:, 0], a))
        yield s, x, weights / 60000, truth / 60000


def matrix(root, split, extract=features):
    rows = []
    for _, x, mass, _ in records(root, split, extract):
        if x is not None and mass.sum():
            i, y = np.nonzero(mass)
            rows.append(np.column_stack((x[i], y, mass[i, y])).astype("float32"))
    return np.concatenate(rows)


def fit(train, calibration):
    import xgboost as xgb

    def table(a):
        return xgb.DMatrix(a[:, :-2], label=a[:, -2], weight=a[:, -1], nthread=4)

    params = dict(objective="multi:softprob", num_class=3, max_depth=6, eta=0.12,
                  min_child_weight=10, tree_method="hist", nthread=4, seed=21)
    model = xgb.train(params, table(train), 160, evals=[(table(calibration), "cal")],
                      early_stopping_rounds=12, verbose_eval=False)
    return model[:model.best_iteration + 1]


def comparison(root, sessions, errors):
    """Resample builders, keeping all days and counterfactuals together."""
    ref = REPO / "models/synthetic-v1"

    def baseline(item):
        session, _, _, truth = item
        path = root / session["events"]
        if not path.stat().st_size:
            return -truth.cumsum()
        result = json.loads(subprocess.check_output([
            REPO / "target/release/tandem-server", "replay", path, "--labels", root / session["labels"],
            "--cutoff-ms", str(session["cutoff_ms"]), "--model-dir", ref / "bundle", "--model-trust", ref / "trust.json"
        ]))
        lanes = [result[k] for k in ("learned_human", "learned_delegated")]
        if any(lane["broken"] or lane["fallback"] for lane in lanes):
            raise ValueError("invalid reference replay")
        return [(a["wrong_ms"] - a["missed_ms"]) / 60000 for a in (lane["against_labels"] for lane in lanes)]

    with ThreadPoolExecutor(4) as pool:
        before = np.abs(list(pool.map(baseline, sessions)))
    after = np.abs(errors)
    grouped = defaultdict(lambda: np.zeros((2, 2)))
    for item, a, b in zip(sessions, before, after, strict=True):
        grouped[item[0]["builder"]] += np.stack([a, b])
    stats = dict(reference_mae=before.mean(0).round(3).tolist(), groups=len(grouped))
    if len(grouped) > 1:
        rng = np.random.default_rng(73129)
        scores = np.array(list(grouped.values()))
        ratios = np.array([scores[rng.integers(len(scores), size=len(scores))].sum(axis=0) for _ in range(2000)])
        bounds = np.quantile(ratios[:, 0] / ratios[:, 1].clip(1e-9), [0.025, 0.975], axis=0)
        stats["ratio_ci95"] = bounds.T.round(3).tolist()
    return stats


def evaluate(model, root, compare=False):
    rows = list(records(root, "test"))
    if not rows:
        raise ValueError("empty test split")
    matrices = [x for _, x, *_ in rows if x is not None]
    p = model.inplace_predict(np.concatenate(matrices)) if matrices else np.empty((0, 3))
    groups = json.loads((root / "groups.json").read_text()) if (root / "groups.json").exists() else {}
    results = defaultdict(list)
    offset = 0
    for session, x, mass, truth in rows:
        # Score fractional occupancy just like expected minutes, with separate human and inclusive lanes.
        prob = p[offset:offset+len(mass), :2].astype(float).cumsum(axis=1)
        offset += len(mass)
        right = (prob * mass[:, :2].cumsum(axis=1)).sum(axis=0)
        counted = (prob * mass.sum(axis=1)[:, None]).sum(axis=0)
        builder = session["builder"]
        row = (counted - truth.cumsum(), right, counted, truth.cumsum())
        results["all"].append(row)
        results[groups.get(builder, builder.split("-")[-1])].append(row)
    report = {}
    for group, values in results.items():
        error, hit, counted, target = np.array(values).transpose(1, 0, 2)
        report[group] = dict(n=len(values), mae=np.abs(error).mean(0).round(3).tolist(),
                             bias=error.mean(0).round(3).tolist(),
                             precision=(hit.sum(0)/counted.sum(0).clip(1e-9)).round(3).tolist(),
                             recall=(hit.sum(0)/target.sum(0).clip(1e-9)).round(3).tolist(),
                             false_minutes=(counted-hit).mean(0).round(3).tolist())
    if compare:
        report["all"].update(comparison(root, rows, [v[0] for v in results["all"]]))
    return report


if __name__ == "__main__":
    import xgboost as xgb
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("model", type=Path)
    parser.add_argument("data", type=Path, nargs="+")
    parser.add_argument("--fit", action="store_true", help="fit on train and calibration splits and exit")
    parser.add_argument("--compare", action="store_true", help="replay the shipped model and bootstrap MAE ratios")
    args = parser.parse_args()
    if args.fit:
        train, calibration = (np.concatenate([matrix(d, split) for d in args.data])
                              for split in ("train", "calibration"))
        trained = fit(train, calibration)
        with args.model.open("xb") as out:
            out.write(trained.save_raw(raw_format="ubj"))
        raise SystemExit
    model = xgb.Booster(params={"nthread": 4})
    model.load_model(args.model)
    print(json.dumps({d.name: evaluate(model, d, args.compare) for d in args.data}, indent=2))
