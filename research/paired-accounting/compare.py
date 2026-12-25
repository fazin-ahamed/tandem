#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Local, aggregate-only comparison of two *already normalized* human-credit ledgers.

No collector, credentials, network calls, or writes. Each input span is
[start_ms, end_ms, weight_ppm]. Spans are half-open, account-wide, and disjoint
for a tracker. Compare matching times, filters, policy and metric independently;
the fact that totals differ does not identify ground truth.
"""
import argparse
from decimal import Decimal
import json
from pathlib import Path

PPM = 1_000_000

def _events(spans, start, end):
    normalized = []
    for span in spans:
        if (not isinstance(span, (list, tuple)) or len(span) != 3
                or any(type(x) is not int for x in span)):
            raise ValueError("expected integer [start_ms, end_ms, weight_ppm]")
        a, b, w = span
        if a >= b or not 0 <= w <= PPM:
            raise ValueError("invalid span or weight")
        a, b = max(start, a), min(end, b)
        if a < b and w:
            normalized.append((a, b, w))
    normalized.sort()
    previous_end = start
    for a, b, w in normalized:
        if a < previous_end:
            raise ValueError("overlapping credit; normalize to one account-wide ledger first")
        previous_end = b
        yield a, w
        yield b, -w

def compare(a, b, start, end):
    if type(start) is not int or type(end) is not int or end <= start:
        raise ValueError("invalid half-open comparison window")
    events = {start: [0, 0], end: [0, 0]}
    for lane, spans in enumerate((a, b)):
        for at, delta in _events(spans, start, end):
            events.setdefault(at, [0, 0])[lane] += delta
    both = a_only = b_only = neither = 0
    aw = bw = a_excess = b_excess = 0
    wa = wb = 0
    prev = start
    for at, (da, db) in sorted(events.items()):
        dt = at - prev
        if wa and wb:
            both += dt
        elif wa:
            a_only += dt
        elif wb:
            b_only += dt
        else:
            neither += dt
        aw += dt * wa
        bw += dt * wb
        a_excess += dt * max(wa - wb, 0)
        b_excess += dt * max(wb - wa, 0)
        wa, wb = wa + da, wb + db
        prev = at
    exact = {
        "a": aw, "b": bw, "a_excess": a_excess,
        "b_excess": b_excess, "net_b_minus_a": bw - aw,
    }
    return {
        "window_ms": end - start,
        "a_only_ms": a_only, "b_only_ms": b_only,
        "both_ms": both, "neither_ms": neither,
        **{k + "_ms": v / PPM for k, v in exact.items()},
        "exact_ppm_ms": exact,
    }

# Accept only known human classes. A future report format must never silently
# fold agent runtime or an unfamiliar kind of activity into the comparison.
HUMAN_CLASSES = frozenset({
    "typing", "reading", "trip", "bridge", "editing", "testing", "terminal",
    "making", "docs", "web_agent", "remote",
})


def compare_kairos(tandem, rows, start, end):
    """Accept local 'kairos report --json --spans' rows. Ignore all identifiers."""
    classes = {}
    sub_ms = 0
    for row in rows:
        if not isinstance(row, dict) or not isinstance(row.get("class"), str) or row["class"] not in HUMAN_CLASSES:
            raise ValueError("expected a known human activity class")
        x, y = row.get("start"), row.get("end")
        if any(type(t) not in (int, float, Decimal) for t in (x, y)):
            raise ValueError("expected numeric epoch seconds")
        x, y = Decimal(str(x)), Decimal(str(y))
        if not x.is_finite() or not y.is_finite() or x >= y:
            raise ValueError("invalid timestamps")
        a, b = round(x * 1000), round(y * 1000)
        if a == b:
            sub_ms += 1
            continue
        classes.setdefault(row["class"], []).append((a, b, PPM))
    # Reject cross-class overlap before computing any per-class diagnostic.
    result = compare(tandem, [s for series in classes.values() for s in series], start, end)
    result["below_ms_resolution"] = sub_ms
    result["by_class"] = {}
    for name, spans in sorted(classes.items()):
        r = compare(tandem, spans, start, end)
        result["by_class"][name] = {k: r[k] for k in ("b_ms", "both_ms", "b_excess_ms")}
    return result


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("a", type=Path, help="JSON array of A's disjoint human-credit spans")
    p.add_argument("b", type=Path, help="JSON array of B's disjoint human-credit spans")
    p.add_argument("--start-ms", required=True, type=int)
    p.add_argument("--end-ms", required=True, type=int)
    p.add_argument("--kairos", action="store_true", help="read B as Kairos human span rows in epoch seconds")
    args = p.parse_args()
    try:
        a = json.loads(args.a.read_text())
        b = json.loads(args.b.read_text(), parse_float=Decimal)
        if not isinstance(a,list) or not isinstance(b,list):
            raise ValueError("both inputs must be arrays")
        measure = compare_kairos if args.kairos else compare
        print(json.dumps(measure(a, b, args.start_ms, args.end_ms), indent=2))
    except (ValueError, OSError, TypeError) as e:
        p.error(str(e))

if __name__ == "__main__":
    main()
