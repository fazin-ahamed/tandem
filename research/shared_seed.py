#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Train the Nest next-window network on generator output only. Print weights to stdout."""
import json
import sys
from pathlib import Path

import numpy as np

STEP = 600_000


def examples(events):
    windows = {}
    for event in events:
        actor = event["actor"]
        if actor not in ("human", "agent"):
            continue
        slot, offset = divmod(event["occurred_at_ms"], STEP)
        row = windows.setdefault(slot, [0] * 6)
        row[int(actor == "agent")] += 1
        row[2] += event["event_type"] in ("human.prompt.submit", "human.intervention")
        row[3] += event["event_type"] == "agent.tool.start"
        if actor == "human":
            row[4] |= 1 << (offset // 60_000)
            row[5] = max(row[5], offset)
    for slot, row in sorted(windows.items()):
        if slot + 1 in windows:
            yield [*(np.log1p(row[:4]) / 8), row[4].bit_count() / 10, row[5] / STEP, 1], int(windows[slot + 1][0] > 0)


def dataset(root):
    manifest = json.loads((root / "dataset.json").read_text())
    if manifest["data"] != "synthetic":
        raise ValueError("requires generated days")
    groups = {}
    builders = {}
    for session in manifest["sessions"]:
        split = session["split"]
        if builders.setdefault(session["builder"], split) != split:
            raise ValueError("builder crosses splits")
        with (root / session["events"]).open() as stream:
            groups.setdefault(split, []).extend(examples(map(json.loads, stream)))
    return groups


def main(root, *extra):
    groups = dataset(root)
    for focus in extra:
        groups["train"].extend(dataset(focus)["train"])
    x, y = map(np.array, zip(*groups["train"]))
    rng = np.random.default_rng(3127)
    w = rng.normal(0, 0.25, (8, 7))
    v = np.zeros(9)
    for _ in range(1200):
        h = np.tanh(x @ w.T)
        d = (1 / (1 + np.exp(-(h @ v[:8] + v[8]))) - y) / len(y)
        w -= 0.3 * ((d[:, None] * v[:8] * (1 - h**2)).T @ x)
        v[:8] -= 0.3 * (d @ h)
        v[8] -= 0.3 * d.sum()
    xt, yt = map(np.array, zip(*groups["test"]))
    q = 1 / (1 + np.exp(-(np.tanh(xt @ w.T) @ v[:8] + v[8])))
    loss = np.mean((q - yt)**2)
    baseline = np.mean((y.mean() - yt)**2)
    print(f"{len(y)} train, {len(yt)} test, Brier {loss:.5f}, constant {baseline:.5f}", file=sys.stderr)
    if not loss < baseline:
        raise ValueError("no improvement over constant")
    print(json.dumps(dict(hidden=w.tolist(), output=v.tolist()), allow_nan=False))


if __name__ == "__main__":
    main(*map(Path, sys.argv[1:]))
