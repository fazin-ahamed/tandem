# SPDX-License-Identifier: AGPL-3.0-only
"""Check two policy versions before rounding. Exit nonzero on any regression."""
from concurrent.futures import ThreadPoolExecutor
import json
import math
import os
from pathlib import Path
import subprocess
import sys

HERE = Path(__file__).resolve().parent
BINARY = HERE / "target" / "release" / "peer-benchmark"
SETS = ("tuning", "held-out", "blind", "fresh", "sealed")


def measure(day, group, options, policy):
    command = [BINARY, "25", f"start-day={day}", group, policy, "metrics", *options]
    env = os.environ.copy()
    env.pop("POLICY_EDIT", None)
    result = subprocess.check_output(command, cwd=HERE, env=env, text=True)
    metrics = json.loads(next(s[8:] for s in result.splitlines() if s.startswith("metrics ")))
    if not metrics or not all(math.isfinite(v) for v in metrics.values()):
        raise ValueError(f"Missing or invalid figures for {command}")
    return metrics


def compare(case):
    day, group, options = case
    old, new = (measure(day, group, options, v) for v in versions)
    if old.keys() != new.keys():
        raise ValueError("Mismatched measurement sets")
    worse = [k for k in old if (new[k] < old[k] if k == "loop_f1" else new[k] > old[k])]
    return dict(start_day=day, group=group, options=options, regressions=worse, **dict(zip(versions, (old, new))))


if __name__ == "__main__":
    versions = tuple(sys.argv[1:]) or ("v2", "v4")
    if versions not in (("v2", "v4"), ("v2", "v5"), ("v4", "v5")):
        sys.exit("usage: compare.py [v2 v4 | v2 v5 | v4 v5]")
    subprocess.run(["cargo", "build", "--locked", "--release"], cwd=HERE, check=True)
    cases = [(day, group, options) for day in (0, 100, 300)
             for options in [(), ("windows", "browser")] for group in SETS]
    failures = 0
    # Run independent replays concurrently. Report in stable order and fail on any raw delta.
    with ThreadPoolExecutor(max_workers=min(6, os.cpu_count() or 1)) as pool:
        for row in pool.map(compare, cases):
            print(json.dumps(row), flush=True)
            failures += len(row["regressions"])
    print(f"{failures} regressions across {len(cases)} comparisons", file=sys.stderr)
    sys.exit(int(failures > 0))
