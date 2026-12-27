# SPDX-License-Identifier: AGPL-3.0-only
"""Generate offline Tandem task histories, then project them through different sensors."""

import argparse
from collections import Counter
from datetime import datetime
import json
from pathlib import Path
from random import Random
from zipfile import ZipFile

from adaption import events
from paired import visible

FAMILIES = dict(debug=1800, delegation=1800, reading=1400, retry=1200,
                concurrent=1000, offline=1000, away=1000, ambiguous=800)
HUMAN, AGENT = "eligible_human", "eligible_delegated"


def timing(archive):
    """Equal weight per IDE log. Only second-resolution, positive within-burst gaps."""
    histograms = []
    with ZipFile(archive) as source:
        for name in sorted(source.namelist()):
            if not Path(name).name.startswith("BlazeData_Dev_"):
                continue
            gaps = Counter()
            last = None
            with source.open(name) as log:
                next(log)
                for line in log:
                    at = datetime.fromisoformat(line[:19].decode("ascii"))
                    if last is not None:
                        gap = int((at - last).total_seconds())
                        if 0 < gap <= 600:
                            gaps[gap] += 1
                    last = at
            if gaps:
                histograms.append(gaps)
    if not histograms:
        raise ValueError("no usable IDE logs")
    return histograms


def history(rng, family, profile, reviewed):
    """Latent phases in seconds. Reuse the random plan for the alternate decision."""
    gaps = rng.choices(list(profile), list(profile.values()), k=8)
    lead, run, delay, follow = (rng.randint(90, 420), rng.randint(180, 1400),
                                rng.choice([0, 20, 90, 360, 840]), rng.randint(100, 680))
    phases = [(0, lead, HUMAN, "edit", 1)]
    start = lead
    if family == "retry":
        for _ in range(rng.randint(1, 4)):
            end = start + rng.randint(40, 350)
            phases.append((start, end, "routine", "failed", 1))
            start = end + rng.randint(8, 50)
            phases.append((end, start, HUMAN, "fix", 1))
    end = start + run
    if family in ("debug", "reading", "away", "ambiguous"):
        kind = dict(debug="debug", reading="think", away="break", ambiguous="browse")[family]
        label = HUMAN if reviewed else rng.choice(["unrelated", "absence"])
        if family == "ambiguous":
            label = "unknown" if reviewed else "unrelated"
        phases.append((start, end, label, kind, 1))
    else:
        phases.append((start, end, AGENT if reviewed else "routine", "run", 1))
        if family == "concurrent":
            phases.append((start + run // 4, end - run // 5, "routine", "run", 2))
            phases.append((start + run // 3, end - run // 3, HUMAN, "edit", 2))
    if delay:
        phases.append((end, end + delay, rng.choice(["absence", "unrelated", HUMAN]), "wait", 1))
    phases.append((end + delay, end + delay + follow, HUMAN if reviewed else "absence",
                   "review" if reviewed else "break", 1))
    edges = sorted({t for p in phases for t in p[:2]})
    labels = []
    for a, b in zip(edges, edges[1:]):
        active = {label for x, y, label, *_ in phases if x <= a < y}
        label = HUMAN if HUMAN in active else AGENT if AGENT in active else next(iter(active))
        labels.append(dict(from_ms=a*1000, to_ms=b*1000, **{"class": label}))
    return phases, labels, gaps


def observe(phases, gaps, family, rng):
    raw = []

    def add(at, kind, actor="human", **extra):
        raw.append(dict(timestamp_ms=at*1000, actor=actor, event_type=kind,
                        project_id=str(project), task_id=f"task{project}", device_id=f"d{project}", **extra))

    for i, (a, b, label, kind, project) in enumerate(phases):
        if kind in ("run", "failed"):
            ok = kind == "run"
            add(a, "human_prompt")
            add(a + 1, "agent_run_start", "agent")
            add(a + 2, "agent_tool_start", "agent", operation_id=str(i))
            add((a+b)//2, "agent_file_change", "agent")
            add(b - 2, "agent_tool_end", "agent", operation_id=str(i), success=ok)
            add(b - 1, "test_end", "system", success=ok)
            add(b, "agent_run_end", "agent", success=ok)
        elif kind in ("edit", "review", "fix", "debug") and label == HUMAN:
            if kind == "review":
                add(a, "human_intervention")
            at = a
            while at < b:
                duration = min(b - at, rng.randint(6, 75))
                action = "human_review" if kind == "review" else rng.choice(["human_edit", "human_edit", "human_review"])
                if family != "offline" or rng.random() < 0.35:
                    add(at, action, duration_ms=duration*1000)
                at += duration + rng.choice(gaps)
            if kind == "debug":
                add(b-1, "human_test")
        elif kind == "browse":
            for t in range(a, b, 60):
                add(t, "project_focus")
        elif kind == "think" or kind == "wait":
            add(a, "project_focus")
        elif kind == "break" and label == "absence" and rng.random() < 0.75:
            add(a, "device_lock", "system")
            add(b-1, "device_unlock", "system")
        else:
            add(a, "project_blur")
    return sorted(raw, key=lambda e: e["timestamp_ms"])


def generate(out, profiles, seed, families=FAMILIES):
    out.mkdir()
    sessions, groups = [], {}
    rng = Random(seed)
    # Keep the timing source, plan and every variant in one split. Reserve concurrency as a transfer test.
    pools = dict(train=[p for i, p in enumerate(profiles) if i % 10 >= 2],
                 calibration=profiles[1::10], test=profiles[::10])
    if not all(pools.values()):
        raise ValueError("need at least three separate timing profiles")
    for family, count in families.items():
        for i in range(count // 4):
            split = "test" if family == "concurrent" or i % 10 == 0 else "calibration" if i % 10 == 1 else "train"
            plan = rng.getrandbits(64)
            builder = f"local-{seed}-{len(groups)}"
            groups[builder] = family
            profile = rng.choice(pools[split])
            for reviewed in (True, False):
                phases, labels, gaps = history(Random(plan), family, profile, reviewed)
                raw = observe(phases, gaps, family, Random(plan + 1))
                label_file = f"{len(sessions)}.labels.json"
                (out / label_file).write_text(json.dumps(labels))
                for sparse in (False, True):
                    n = len(sessions) + 1
                    observed = events({"events": raw}, n)
                    path = f"{n}.events.jsonl"
                    (out / path).write_text("".join(json.dumps(e, separators=(",", ":")) + "\n"
                                                   for e in observed if not sparse or visible(e)))
                    sessions.append(dict(builder=builder, split=split, events=path, labels=label_file,
                                         cutoff_ms=labels[-1]["to_ms"]))
    (out / "groups.json").write_text(json.dumps(groups))
    (out / "dataset.json").write_text(json.dumps(dict(schema="tandem.dataset.v1",
                                       name=f"local-{seed}", data="synthetic", sessions=sessions)))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--seed", default=73129, type=int)
    args = parser.parse_args()
    generate(args.out, timing(args.archive), args.seed)
