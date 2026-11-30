# SPDX-License-Identifier: AGPL-3.0-only
"""Random traces and the PRD reference's answer to each. One unit is one millisecond in the Rust test.

Run from this folder to rebuild traces.json:  python3 generate.py > traces.json
"""
import json
import random

from reference import Human, Opportunity, compute


def trace(rng, length, dense):
    """Short, noisy runs of observations, including conflicts, blocks and ambiguous tasks."""
    human, opportunities, blocked = {}, {}, set()
    tasks = ["x", "y", "z", "w"] if dense else ["x", "y"] if rng.random() < 0.5 else ["x"]
    projects = "AB" if rng.random() < 0.5 else "A"
    noise = 0.0 if dense else 1.0
    state = None
    for s in range(length):
        # Runs of the same activity, so support and agent time form long stretches as real traces do.
        if state is None or rng.random() < (0.003 if dense else 0.2):
            state = (rng.random(), rng.choice(projects), rng.choice(tasks),
                     rng.choice(["direction", "evaluation", "other"]), rng.random() < 0.9)
        mix, project, task, role, qualified = state
        if mix < 0.35:
            human[s] = [Human(project, task if rng.random() >= 0.05 * noise else "", role, qualified)]
            if rng.random() < 0.05 * noise:
                human[s].append(Human(rng.choice(projects), rng.choice(tasks), role, True))
        elif mix < 0.9:
            opportunities[s] = [Opportunity(project, task, "waiting" if rng.random() < 0.3 else "agent")]
            if rng.random() < 0.03 * noise:
                opportunities[s].append(Opportunity(project, rng.choice(tasks), "agent"))
        if rng.random() < 0.02 * noise:
            blocked.add(s)
    closed = {(p, t) for p in projects for t in tasks if dense or rng.random() < 0.85}
    return human, opportunities, closed, blocked


def tasked(rng):
    """Several tasks in a row, each directed, run by an agent and then evaluated: long enough to reach the caps."""
    human, opportunities, closed, blocked = {}, {}, set(), set()
    at = 0
    for index in range(rng.randint(1, 6)):
        task, project = str(index), rng.choice("AB")
        phases = [("direction", rng.randint(50, 1500)), ("agent", rng.randint(100, 4000)),
                  ("other", rng.randint(0, 600)), ("waiting", rng.randint(0, 900)), ("evaluation", rng.randint(0, 1500))]
        if rng.random() < 0.3:
            rng.shuffle(phases)
        for kind, length in phases:
            if kind in ("agent", "waiting"):
                for s in range(at, at + length):
                    opportunities[s] = [Opportunity(project, task, kind)]
            else:
                for s in range(at, at + length):
                    human[s] = [Human(project, task, kind, True)]
            at += length
        if rng.random() < 0.9:
            closed.add((project, task))
        if rng.random() < 0.3:
            start = rng.randrange(max(1, at))
            blocked.update(range(start, start + rng.randint(1, 200)))
    return human, opportunities, closed, blocked


def runs(per_second):
    """Joins identical neighbouring seconds into [start, end, value] rows."""
    out = []
    for s in sorted(per_second):
        value = per_second[s]
        if out and out[-1][1] == s and out[-1][2] == value:
            out[-1][1] = s + 1
        else:
            out.append([s, s + 1, value])
    return out


rng = random.Random(7)
cases = []
for index in range(200):
    if index % 4 == 0:
        human, opportunities, closed, blocked = tasked(rng)
    else:
        human, opportunities, closed, blocked = trace(rng, rng.randint(20, 160), False)
    policy = rng.choice(["strict", "attended", "delegated", "delegated"])
    ledger = compute(human, opportunities, closed, blocked, policy)
    cases.append({
        "policy": policy,
        "human": [[a, b, [list(o) for o in v]] for a, b, v in runs({s: tuple((o.project, o.task, o.role, o.qualified) for o in v) for s, v in human.items()})],
        "opportunities": [[a, b, [list(o) for o in v]] for a, b, v in runs({s: tuple((o.project, o.task, o.lane) for o in v) for s, v in opportunities.items()})],
        "closed": sorted(closed),
        "blocked": [[a, b] for a, b, _ in runs({s: True for s in blocked})],
        "ledger": runs({s: list(v) for s, v in ledger.items()}),
    })
print(json.dumps(cases, separators=(",", ":")))
