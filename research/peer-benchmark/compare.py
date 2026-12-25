# SPDX-License-Identifier: AGPL-3.0-only
"""Check v4 against v2 before rounding. Exit nonzero on any regression."""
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


def compare(day):
    regressions = 0
    for options in [(), ("windows", "browser")]:
        for group in SETS:
            old, new = (measure(day, group, options, v) for v in ("v2", "v4"))
            if old.keys() != new.keys():
                raise ValueError("Mismatched measurement sets")
            worse = [k for k in old if (new[k] < old[k] if k == "loop_f1" else new[k] > old[k])]
            regressions += len(worse)
            print(json.dumps(dict(start_day=day, group=group, options=options,
                                  v2=old, v4=new, regressions=worse)), flush=True)
    return regressions


if __name__ == "__main__":
    subprocess.run(["cargo", "build", "--locked", "--release"], cwd=HERE, check=True)
    failures = sum(compare(day) for day in (0, 100))
    print(f"{failures} regressions across 20 comparisons", file=sys.stderr)
    sys.exit(int(failures > 0))
