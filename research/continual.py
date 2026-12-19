#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Local, experimental ten-minute classifier. Never writes to the recorder or the server."""

import argparse
import fcntl
import hashlib
import json
import os
from pathlib import Path
import shutil
import sqlite3
import time

import numpy as np

from personal import STRETCH_MS as STEP, consent, day_of, read_labels, split_of

CLASSES = ("eligible_human", "eligible_delegated", "other")
JOURNAL = Path.home() / ".local/share/tandem/state/recorder.sqlite3"
KINDS = ("human.prompt.submit", "human.intervention", "agent.run.start", "agent.tool.start",
         "agent.tool.end", "artifact.change", "test.result", "build.result")
WIDTH = 2 * (len(KINDS) + 4)


def aggregate(events):
    """Counts, occupied minutes and recency. No identifiers, payload text or paths."""
    slots = {}
    for at, kind, actor, result in events:
        if actor not in ("human", "agent"):
            continue
        start, offset = divmod(at, STEP)
        row = slots.setdefault(start * STEP, [0] * (WIDTH // 2))
        if kind in KINDS and (actor == "human" or not kind.startswith("human.")):
            row[KINDS.index(kind)] += 1
        if actor == "human":
            row[-4] |= 1 << (offset // 60_000)
            row[-3] = max(row[-3], offset + 1)
        else:
            row[-2] |= 1 << (offset // 60_000)
            row[-1] += kind == "agent.tool.end" and result == "error"
    for row in slots.values():
        row[-4] = row[-4].bit_count()
        row[-3] /= STEP
        row[-2] = row[-2].bit_count()
    return slots


def windows(slots):
    """A missing following window is censored. Neither features nor targets cross a day boundary."""
    for at, row in sorted(slots.items()):
        day = day_of(at)
        previous = slots.get(at - STEP) if day_of(at - STEP) == day else None
        following = slots.get(at + STEP) if day_of(at + STEP) == day else None
        x = np.log1p(row + (previous or [0] * len(row)))
        yield at, x, int(following[-4] > 0) if following else -1


def from_file(path):
    with path.open() as stream:
        for line in stream:
            e = json.loads(line)
            yield e["occurred_at_ms"], e["event_type"], e["actor"], e["payload"].get("result")


def synthetic(root):
    data = json.loads((root / "dataset.json").read_text())
    if data["data"] != "synthetic":
        raise ValueError("expected a generated dataset")
    rows = []
    splits = {}
    for s in data["sessions"]:
        if splits.setdefault(s["builder"], s["split"]) != s["split"]:
            raise ValueError("synthetic builder spans multiple splits")
        events, labels = [(root / s[k]).resolve() for k in ("events", "labels")]
        if any(p.parent != root.resolve() for p in (events, labels)):
            raise ValueError("session outside dataset")
        spans = json.loads(labels.read_text())
        for at, x, _ in windows(aggregate(e for e in from_file(events) if e[0] < s["cutoff_ms"])):
            if at + STEP > s["cutoff_ms"]:
                continue
            y = np.zeros(3)
            for span in spans:
                name = span["class"]
                if name == "unknown":
                    continue
                overlap = min(at + STEP, span["to_ms"]) - max(at, span["from_ms"])
                y[CLASSES.index(name) if name in CLASSES else 2] += max(0, overlap)
            if y.sum() >= 0.9 * STEP:
                rows.append((s["split"], x, y / y.sum()))
    return rows


def predict(weights, x):
    a, b, c, d = weights
    h = np.tanh(x @ a + b)
    z = h @ c + d
    p = np.exp(z[:, :3] - z[:, :3].max(axis=1, keepdims=True))
    return h, p / p.sum(axis=1, keepdims=True), 1 / (1 + np.exp(-z[:, 3]))


def fit(weights, x, y, future, steps, seed):
    """Masked multitask SGD. Missing labels supply no gradient to the corresponding head."""
    rng = np.random.default_rng(seed)
    a, b, c, d = weights
    for _ in range(steps):
        idx = rng.choice(len(x), min(128, len(x)), replace=False)
        h, p, q = predict(weights, x[idx])
        target = y[idx]
        dp = p * target.sum(axis=1, keepdims=True) - target
        dq = np.where(future[idx] < 0, 0, q - future[idx])
        dz = np.column_stack((dp, 0.35 * dq)) / len(idx)
        dh = (dz @ c.T) * (1 - h * h)
        for param, grad in zip(weights, (x[idx].T @ dh, dh.sum(0), h.T @ dz, dz.sum(0))):
            param -= 0.08 * np.clip(grad, -1, 1)
    if not all(np.isfinite(w).all() for w in weights):
        raise ValueError("nonfinite model")


def metrics(weights, x, y):
    _, p, _ = predict(weights, x)
    hits = (p.argmax(1) == 0)
    tp = y[hits, 0].sum()
    return dict(n=len(x), brier=float(((p - y) ** 2).sum(1).mean()),
                human_precision=float(tp / hits.sum()) if hits.any() else None,
                human_recall=float(tp / y[:, 0].sum()) if y[:, 0].sum() else None)


def labels_for(times, labels):
    lookup = {}
    for label in labels:
        at, name = label["from_ms"], label["class"]
        if name == "unknown":
            continue
        if at % STEP or label["to_ms"] != at + STEP or at in lookup:
            raise ValueError("expected unique, aligned ten-minute answers")
        if name not in (*CLASSES[:2], "routine", "absence", "unrelated"):
            raise ValueError("unknown class")
        lookup[at] = CLASSES.index(name) if name in CLASSES else 2
    return np.array([np.eye(3)[lookup[t]] if t in lookup else np.zeros(3) for t in times])


def gate(old, new, x, y, times):
    if len({day_of(int(t)) for t in times}) < 3 or np.any(y.sum(0) < 5):
        return False
    before, after = (metrics(w, x, y) for w in (old, new))
    return (after["brier"] < before["brier"] - 0.005
            and all(after[k] is not None and after[k] >= (before[k] or 0)
                    for k in ("human_precision", "human_recall")))


def quiet(db, now):
    if db.execute("SELECT 1 FROM meta WHERE key='paused'").fetchone():
        return False
    if db.execute("SELECT 1 FROM events WHERE sent=0 LIMIT 1").fetchone():
        return False
    recent = db.execute("SELECT occurred_at_ms FROM events ORDER BY seq DESC LIMIT 1").fetchone()
    if recent and now - recent[0] < 5 * 60_000:
        return False
    for resource, limit in (("cpu", 20), ("memory", 5), ("io", 5)):
        pressure = Path("/proc/pressure", resource).read_text().split()
        if float(pressure[2].split("=")[1]) >= limit:
            return False
    return True


def journal(db, start, end):
    return aggregate(db.execute("""
        SELECT occurred_at_ms,event_type,json_extract(body,'$.actor'),json_extract(body,'$.payload.result')
        FROM events WHERE occurred_at_ms>=? AND occurred_at_ms<? AND rejected IS NULL
    """, (start, end)))


def save(folder, state):
    path = folder / "neural.npz"
    with path.with_suffix(".part").open("wb") as out:
        np.savez_compressed(out, **state)
        out.flush()
        os.fsync(out.fileno())
    os.replace(path.with_suffix(".part"), path)


def initialize(folder, root):
    rng = np.random.default_rng(3127)
    rows = synthetic(root)
    x, y = map(np.array, zip(*[(x, y) for split, x, y in rows if split == "train"]))
    weights = [rng.normal(0, 0.15, (WIDTH, 16)), np.zeros(16), rng.normal(0, 0.15, (16, 4)), np.zeros(4)]
    fit(weights, x, y, np.full(len(x), -1), 500, 3127)
    sample = rng.choice(len(x), min(512, len(x)), replace=False)
    slots = aggregate(from_file(folder / "events.jsonl"))
    # Discard the final partial bucket before deriving future targets.
    last = max(slots)
    del slots[last]
    times, real, future = map(np.array, zip(*windows(slots)))
    # Never merge two sources for the same window. Begin live learning after the snapshot.
    if not any(q >= 0 and split_of(day_of(int(t))) == "train" for t, q in zip(times, future)):
        raise ValueError("need consecutive observed training windows")
    state = dict(times=times, x=real, future=future, sx=x[sample], sy=y[sample],
                 cursor=last + STEP, generation=0, labels="", updates=0, validation="",
                 online_n=0, online_loss=0.0, prior_loss=0.0,
                 prior=float(np.mean([q for t, q in zip(times, future)
                                      if q >= 0 and split_of(day_of(int(t))) == "train"])))
    for i, w in enumerate(weights):
        state[f"best{i}"] = w.copy()
        state[f"net{i}"] = w
    update(folder, state, np.ones(len(times), dtype=bool), 250)
    test_x, test_y = map(np.array, zip(*[(x, y) for split, x, y in rows if split == "test"]))
    print("Synthetic test", metrics(weights, test_x, test_y))
    return state


def update(folder, state, fresh, steps=20):
    labels = read_labels(folder)
    times, x, future = (state[k] for k in ("times", "x", "future"))
    y = labels_for(times, labels)
    splits = np.array([split_of(day_of(int(t))) for t in times])
    train = splits == "train"
    known = y.sum(1) > 0
    used = known & (splits != "test")
    digest = hashlib.sha256(times[used].tobytes() + y[used].tobytes()).hexdigest()
    if digest == str(state["labels"]) and not (fresh & train & (future >= 0)).any():
        return
    rng = np.random.default_rng(int(state["generation"]))
    def sample(mask, limit):
        idx = np.flatnonzero(mask)
        return rng.choice(idx, min(limit, len(idx)), replace=False)
    replay = sample(train & (future >= 0) & ~fresh, 512)
    recent = sample(train & (future >= 0) & fresh, 1024)
    answers = sample(train & known, 256)
    idx = np.concatenate((replay, recent, np.tile(answers, max(1, 256 // max(1, len(answers))))))
    net = [state[f"net{i}"] for i in range(4)]
    best = [state[f"best{i}"] for i in range(4)]
    fit(net, np.vstack((x[idx], state["sx"])), np.vstack((y[idx], state["sy"])),
        np.concatenate((future[idx], np.full(len(state["sx"]), -1))), steps, int(state["generation"]))
    valid = (splits == "calibration") & known
    # A fixed validation set must not become a repeated tuning signal.
    validation = hashlib.sha256(times[valid].tobytes() + y[valid].tobytes()).hexdigest()
    if validation != str(state["validation"]) and gate(best, net, x[valid], y[valid], times[valid]):
        for i, w in enumerate(net):
            state[f"best{i}"] = w.copy()
        state["updates"] += 1
    state["validation"] = validation
    state["generation"] += 1
    state["labels"] = digest


def tick(folder, state, db, now):
    if shutil.disk_usage(folder).free < 512 * 1024**2 or not quiet(db, now):
        return "busy, paused or low on disk space"
    # One full following window plus ten minutes of late-arrival grace.
    end = (now // STEP - 2) * STEP
    start = int(state["cursor"])
    if end <= start:
        return "waiting for closed windows"
    latest = db.execute("SELECT occurred_at_ms FROM events ORDER BY seq DESC LIMIT 1").fetchone()
    slots = journal(db, start - STEP, end + STEP) if latest and latest[0] >= start else {}
    incoming = [(t, x, q) for t, x, q in windows(slots) if start <= t < end]
    if incoming:
        for key, values in zip(("times", "x", "future"), zip(*incoming)):
            state[key] = np.concatenate((state[key], np.asarray(values)))
    generation = int(state["generation"])
    fresh = state["times"] >= start
    # Score each delayed outcome with the weights in force before this batch.
    observed = fresh & (state["future"] >= 0)
    if observed.any():
        q = predict([state[f"net{i}"] for i in range(4)], state["x"][observed])[2]
        actual = state["future"][observed]
        state["online_n"] += int(observed.sum())
        state["online_loss"] += float(((q - actual) ** 2).sum())
        state["prior_loss"] += float(((state["prior"] - actual) ** 2).sum())
    update(folder, state, fresh)
    if not incoming and generation == int(state["generation"]):
        return "no new evidence"
    state["cursor"] = end
    # Keep answered windows and at most 16,384 recent unlabelled windows.
    if len(state["times"]) > 16384:
        keep = labels_for(state["times"], read_labels(folder)).sum(1) > 0
        keep[-16384:] = True
        for k in ("times", "x", "future"):
            state[k] = state[k][keep]
    if not quiet(db, int(time.time() * 1000)) or not consent(folder, ask=False):
        return "deferred"
    save(folder, state)
    return f"{len(incoming)} new windows, generation {int(state['generation'])}"


def report(folder, state):
    times, x, future = (state[k] for k in ("times", "x", "future"))
    y = labels_for(times, read_labels(folder))
    test = np.array([split_of(day_of(int(t))) == "test" for t in times])
    known = test & (y.sum(1) > 0)
    observed = test & (future >= 0)
    out = dict(windows=len(times), generation=int(state["generation"]), promotions=int(state["updates"]),
               test_days=len({day_of(int(t)) for t in times[known]}), test_support=y[known].sum(0).tolist(),
               next_action_examples=int((future >= 0).sum()))
    if observed.any():
        out["constant_next_action_brier"] = float(((state["prior"] - future[observed]) ** 2).mean())
    n = int(state["online_n"])
    if n:
        out["live_pre_update"] = dict(n=n, brier=float(state["online_loss"]) / n,
                                      constant_brier=float(state["prior_loss"]) / n)
    for name in ("net", "best"):
        weights = [state[f"{name}{i}"] for i in range(4)]
        scores = metrics(weights, x[known], y[known]) if known.any() else {}
        if observed.any():
            q = predict(weights, x[observed])[2]
            scores["next_action_brier"] = float(((q - future[observed]) ** 2).mean())
        out[name] = scores
    return out


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--initialize", type=Path, metavar="SYNTHETIC_DATASET")
    mode.add_argument("--tick", action="store_true")
    args = parser.parse_args()
    folder = args.folder.resolve()
    if any((p / ".git").exists() for p in (folder, *folder.parents)):
        parser.error("choose a private folder outside the repository")
    os.umask(0o077)
    with (folder / ".neural.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        if not consent(folder, ask=False):
            if args.tick:
                return
            parser.error("personal training requires local consent")
        path = folder / "neural.npz"
        if args.initialize:
            if path.exists():
                parser.error("will not replace existing neural weights")
            state = initialize(folder, args.initialize)
            save(folder, state)
        else:
            with np.load(path, allow_pickle=False) as data:
                state = dict(data)
        if args.tick:
            db = sqlite3.connect(JOURNAL.as_uri() + "?mode=ro", uri=True, timeout=1)
            try:
                print(tick(folder, state, db, int(time.time() * 1000)))
            finally:
                db.close()
        else:
            print(json.dumps(report(folder, state), indent=2))


if __name__ == "__main__":
    main()
