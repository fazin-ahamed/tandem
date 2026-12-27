# SPDX-License-Identifier: AGPL-3.0-only
"""Recreate the supplied 100-pass claim distributions. Run pnpm --dir sdk/typescript build first."""
import json
import random
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def windows(n):
    return [(a, b) for a in range(n) for b in range(a + 1, n + 1)]


def observed(clock, bounds):
    a, b = bounds
    return clock & ((1 << b) - (1 << a))


def scenario(rng, clock, prior, current):
    unused = clock
    for window in prior:
        unused &= ~observed(clock, window)
    rows = [[a, b, observed(clock, (a, b)).bit_count()] for a, b in [*prior, current]]
    required = rng.randint(1, max(1, rows[-1][2]))
    return [rows, required, observed(unused, current).bit_count()]


def overlapping():
    rng = random.Random(20261227)
    choices = windows(10)
    for _ in range(4000):
        *prior, current = rng.choices(choices, k=rng.randrange(3, 8))
        yield scenario(rng, rng.randrange(1 << 10), prior, current)


def disjoint():
    rng = random.Random(2048)
    choices = windows(18)
    for _ in range(3000):
        clock = rng.randrange(1, 1 << 18)
        order = choices.copy()
        rng.shuffle(order)
        target = rng.randint(2, 5)
        prior, spent = [], 0
        for window in order:
            credit = observed(clock, window)
            if credit and not spent & credit:
                prior.append(window)
                spent |= credit
                if len(prior) == target:
                    break
        if len(prior) >= 2:
            yield scenario(rng, clock, prior, rng.choice(choices))


if __name__ == "__main__":
    scenarios = dict(overlap=list(overlapping()), disjoint=list(disjoint()))
    subprocess.run(
        ["node", "research/reviewer-gauntlet/joint.mjs"],
        input=json.dumps(scenarios), text=True, check=True, cwd=ROOT,
    )
