# SPDX-License-Identifier: AGPL-3.0-only
"""Paired full-ledger timings, alternating in deterministic shuffled order on the same machine."""
import argparse
import hashlib
import json
import random
import statistics
import subprocess
from pathlib import Path


def measure(binary, projects, conflicts, events):
    out = subprocess.check_output([binary, str(projects), str(conflicts), str(events)])
    return json.loads(out)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--pairs", type=int, default=21)
    parser.add_argument("--events", type=int, default=6000)
    parser.add_argument("--seed", type=int, default=24)
    args = parser.parse_args()
    binaries = [args.baseline.resolve(), args.candidate.resolve()]
    print(json.dumps({"sha256": [hashlib.sha256(p.read_bytes()).hexdigest() for p in binaries],
                      "seed": args.seed, "pairs": args.pairs, "base_events": args.events}))
    rng = random.Random(args.seed)
    cases = [(1, 0), (8, 0), (64, 0), (256, 0), (512, 0), (256, 128), (512, 512)]
    timings = {case: [] for case in cases}
    identities = {}
    for _ in range(args.pairs):
        rng.shuffle(cases)
        for case in cases:
            order = [0, 1]
            rng.shuffle(order)
            pair = [None, None]
            for i in order:
                detail = measure(binaries[i], *case, args.events)
                pair[i] = detail.pop("ns")
                if identities.setdefault(case, detail) != detail:
                    raise ValueError(f"different serialized ledger or fixture for {case}: {detail}")
            timings[case].append(pair)
    for case, pairs in timings.items():
        before, after = map(statistics.median, zip(*pairs))
        # Descriptive across pairs of runs, not a sample of people.
        ratios = [a / b for a, b in pairs]
        print(json.dumps(dict(identities[case], before_ms=before / 1e6, after_ms=after / 1e6,
                              faster=sum(r > 1 for r in ratios), pairs_ns=pairs)))


if __name__ == "__main__":
    main()
