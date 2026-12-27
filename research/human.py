# SPDX-License-Identifier: AGPL-3.0-only
"""Retrospective human time on synthetic sessions. No authority to award credit."""

import argparse
from collections import defaultdict
import json
from pathlib import Path

import numpy as np

from evaluate import ACTS
from retrospective import LIMIT, features, matrix, records

CHECKS = {"terminal.run.start", "test.result", "git.commit", "preview.activity", "research.activity"}


def context(events, cutoff):
    bins, raw = features(events, cutoff)
    if raw is None:
        return bins, None
    marks = defaultdict(list)
    prompted = set()
    last = None
    for e in sorted(events, key=lambda event: (event["occurred_at_ms"], event.get("sequence", 0), event.get("event_id", ""))):
        at, kind = e["occurred_at_ms"], e["event_type"]
        if at >= cutoff:
            break
        task = e.get("project_id"), e.get("root_task_id")
        if kind == "human.prompt.submit" and all(task):
            prompted.add(task)
            if last == task:
                marks["repeat"].append(at)
            last = task
        if kind == "human.activity.span":
            marks["edit" if e["payload"]["activity"] == "edit" else "read"].append(at)
        if kind in CHECKS and e["actor"] == "human":
            marks["check"].append(at)
        if kind == "focus.sample" and not e["payload"].get("focused"):
            marks["blur"].append(at)
        if kind in ("agent.run.start", "agent.run.end"):
            marks[kind].append(at)
            if task not in prompted:
                marks["scheduled"].append(at)

    t = bins.mean(axis=1)
    columns = [raw]
    for name in ("edit", "read", "check", "blur", "agent.run.start", "agent.run.end", "scheduled", "repeat"):
        times = np.array([-10**15, *marks[name], 10**15])
        i = np.searchsorted(times, t)
        columns.extend([np.minimum(t - times[i-1], 7200000), np.minimum(times[i] - t, 7200000)])
        if name in ("edit", "read", "agent.run.start"):
            columns.append(np.searchsorted(times, t + LIMIT) - np.searchsorted(times, t - LIMIT))
            columns.append(np.full(len(t), len(marks[name])))
    # Gaps between acts, prompts and agent activity, then proximity to a presence boundary.
    columns.extend([raw[:, 2] + raw[:, 1], raw[:, 6] + raw[:, 7], raw[:, 10] + raw[:, 11],
                    np.minimum(raw[:, 12], raw[:, 15])])
    return bins, np.column_stack(columns).astype("float32")


def fit(roots):
    import xgboost as xgb

    def data(split):
        rows = np.concatenate([matrix(root, split, context) for root in roots])
        return xgb.DMatrix(rows[:, :-2], label=rows[:, -2] == 0, weight=rows[:, -1], nthread=4)

    params = dict(objective="binary:logistic", max_depth=7, eta=0.12, min_child_weight=8,
                  tree_method="hist", nthread=4, seed=21)
    model = xgb.train(params, data("train"), 200, evals=[(data("calibration"), "cal")],
                      early_stopping_rounds=15, verbose_eval=False)
    return model[:model.best_iteration + 1]


def select(prob, duration, editor):
    """Use only predicted probabilities and observed durations. No annotations or cohort IDs."""
    if not np.isscalar(editor):
        # Only intervals directly covered by editor evidence can take that
        # route. A single edit cannot switch an unrelated terminal session.
        selected = np.zeros(len(prob))
        selected[editor] = prob[editor] >= .45
        selected[~editor] = select(prob[~editor], duration[~editor], False)
        return selected
    if editor:
        return prob >= 0.45
    # With sparse evidence, spend at most the expected minutes on the strongest intervals.
    # A 70% predicted average is a selection heuristic, not a guarantee of measured precision.
    if not len(prob):
        return np.zeros(0)
    # Equal predictions share one fraction, independent of row order.
    scores, group = np.unique(-prob, return_inverse=True)
    lengths = np.bincount(group, weights=duration)
    remaining = -scores @ lengths - lengths.cumsum()
    keep = ((-scores - 0.70) * lengths).cumsum() >= 0
    selected = (np.clip(1 + remaining / lengths, 0, 1) * keep)[group]
    return selected


def observed(events, cutoff):
    bins, x = context(events, cutoff)
    if x is None:
        return bins, None
    # Store the decoder inputs separately from the tree features. Labelled duration may be partial.
    human = any(e["occurred_at_ms"] < cutoff and e["actor"] == "human" and e["event_type"] in ACTS for e in events)
    coverage = np.zeros(len(bins) + 1, dtype=int)
    for e in events:
        a = e["occurred_at_ms"]
        if a >= cutoff or e["actor"] != "human" or e["event_type"] != "human.activity.span":
            continue
        b = min(a + (e.get("duration_ms") or 0), cutoff)
        if b > a:
            coverage[np.searchsorted(bins[:, 0], a)] += 1
            coverage[np.searchsorted(bins[:, 1], b, side="right")] -= 1
    editor = coverage[:-1].cumsum() > 0
    return bins, (x, np.diff(bins).ravel() / 60000, human, editor)


def evaluate(model, root):
    rows = list(records(root, "test", observed))
    if not rows:
        raise ValueError("empty test split")
    matrices = [obs[0] for _, obs, *_ in rows if obs is not None]
    probs = model.inplace_predict(np.concatenate(matrices)) if matrices else np.empty(0)
    groups = json.loads((root / "groups.json").read_text()) if (root / "groups.json").exists() else {}
    results = defaultdict(list)
    offset = 0
    for session, obs, mass, truth in rows:
        part = probs[offset:offset+len(mass)]
        offset += len(mass)
        selected = select(part, obs[1], obs[3]) if obs and obs[2] else np.zeros(len(mass))
        counted = selected @ mass.sum(axis=1)
        right = selected @ mass[:, 0]
        builder = session["builder"]
        row = (counted - truth[0], right, counted, truth[0])
        results["all"].append(row)
        results[groups.get(builder, builder.split("-")[-1])].append(row)
    report = {}
    for name, group in results.items():
        err, tp, got, actual = np.array(group).T
        report[name] = dict(n=len(group), mae=round(float(np.abs(err).mean()), 3),
                            precision=round(float(tp.sum()/got.sum()), 4) if got.sum() else None,
                            recall=round(float(tp.sum()/actual.sum()), 4) if actual.sum() else None,
                            false_minutes=round(float((got-tp).mean()), 3),
                            bias=round(float(err.mean()), 3))
    return report


if __name__ == "__main__":
    import xgboost as xgb
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("model", type=Path)
    parser.add_argument("data", type=Path, nargs="+")
    parser.add_argument("--fit", action="store_true")
    args = parser.parse_args()
    if args.fit:
        trained = fit(args.data)
        with args.model.open("xb") as out:
            out.write(trained.save_raw(raw_format="ubj"))
    else:
        model = xgb.Booster(params={"nthread": 4})
        model.load_model(args.model)
        print(json.dumps({d.name: evaluate(model, d) for d in args.data}, indent=2))
