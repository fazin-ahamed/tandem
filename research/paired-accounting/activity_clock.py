# SPDX-License-Identifier: AGPL-3.0-only
"""Research-only account-wide activity geometry; not an official time estimator.

The caller supplies already-supported human interval extents and observed
agent-run interval extents of the same window. Neither the truth of the inputs
nor a person's absence is inferred here. Run extents do not prove machine CPU
usage, output quality, or agency. All intersections use one account clock.
"""
from compare import compare, PPM

def _union(spans, start, end):
    valid = []
    for a, b in spans:
        if type(a) is not int or type(b) is not int or a >= b:
            raise ValueError("invalid interval")
        a, b = max(a, start), min(b, end)
        if a < b:
            valid.append((a, b))
    merged = []
    for a, b in sorted(valid):
        if merged and a <= merged[-1][1]:
            merged[-1][1] = max(merged[-1][1], b)
        else:
            merged.append([a, b, PPM])
    return merged

def summarize(human, agent, start, end, *, budget_ms=None):
    if budget_ms is not None and (type(budget_ms) is not int or budget_ms < 0):
        raise ValueError("budget must be a nonnegative integer or None")
    # Supports geometry only (not weighted official time). Union both lanes
    # across all projects before computing a possible non-overlap.
    r = compare(_union(human, start, end), _union(agent, start, end), start, end)
    outside = r["b_only_ms"]
    return {
        "human_supported_ms": r["a_only_ms"] + r["both_ms"],
        "agent_wall_ms": r["b_only_ms"] + r["both_ms"],
        "overlap_ms": r["both_ms"],
        "combined_activity_ms": r["window_ms"] - r["neither_ms"],
        "agent_outside_human_support_ms": outside,
        "neither_observed_ms": r["neither_ms"],
        # Absolute ceiling IF there is a separate program-approved budget and
        # all the necessary eligibility evidence. Not a credit calculation.
        "hypothetical_delegated_ceiling_ms": (
            None if budget_ms is None else min(budget_ms, outside)
        ),
    }
