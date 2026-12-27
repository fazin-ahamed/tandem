# SPDX-License-Identifier: AGPL-3.0-only
"""Offline pilot on consented, separately labelled one-second windows. Never changes credit."""
from collections import Counter, defaultdict
from random import Random

BINS = ("neither", "competitor_only", "tandem_only", "both")
LABELS = {"quiet_work", "away", "dictation", "typing", "uncertain"}
CONTEXT = {"multi_device", "project_switch", "ime", "assistive_input"}


def sample(windows, *, per_bin, seed):
    """Reservoir sample by baseline and competitor presence. Never select by candidate score.
    Input rows are (start_ms, baseline_present, competitor_present), sorted and disjoint.
    Only shuffled timestamps go to the independent labeler. Keep the key local.
    """
    if type(per_bin) is not int or per_bin < 1:
        raise ValueError("invalid quota")
    rng = Random(seed)
    seen = Counter()
    groups = defaultdict(list)
    end = 0
    for start, baseline, competitor in windows:
        if type(start) is not int or start < end or type(baseline) is not bool or type(competitor) is not bool:
            raise ValueError("expected ordered disjoint windows with known presence")
        end = start + 1000
        group = BINS[2 * baseline + competitor]
        seen[group] += 1
        bucket = groups[group]
        if len(bucket) < per_bin:
            bucket.append(start)
        else:
            slot = rng.randrange(seen[group])
            if slot < per_bin:
                bucket[slot] = start
    key = {t: group for group, times in groups.items() for t in times}
    blind = list(key)
    rng.shuffle(blind)
    return blind, key, {name: seen[name] for name in BINS}


def evaluate(key, labels, baseline, candidate):
    """Report sampled totals per stratum. No extrapolation or imputation.
    Labels map timestamps to (verdict, project token[, context tags]). Predictions map to (weighted ms, project token).
    Missing, uncertain or unassignable labels and unavailable measurements stay unknown.
    """
    def known(observation):
        if observation is None:
            return False
        ms, assigned = observation
        if type(ms) is not int or not 0 <= ms <= 1000:
            raise ValueError("expected exact credited milliseconds on one account clock")
        return not ms or bool(assigned)

    report = {}
    for start, group in key.items():
        label, project, *tags = labels.get(start, ("uncertain", None))
        if tags and (len(tags) != 1 or not isinstance(tags[0], (list, set, tuple)) or not set(tags[0]) <= CONTEXT):
            raise ValueError("invalid context tags")
        if label in CONTEXT:
            # Legacy context-only labels never establish whether the person worked.
            label = "uncertain"
        if group not in BINS or label not in LABELS:
            raise ValueError("invalid stratum or label")
        observed = [baseline.get(start), candidate.get(start)]
        paired = all(known(row) for row in observed)
        for name, observation in zip(("baseline", "candidate"), observed):
            totals = report.setdefault(group, {}).setdefault(name, dict(
                correct_project_ms=0, missed_correct_project_ms=0,
                missed_ms=0, incorrect_addition_ms=0, wrong_project_ms=0,
                unknown_label_ms=0, unknown_capture_ms=0, unpaired_ms=0, evaluated_ms=0))
            if label == "uncertain" or (label != "away" and not project):
                totals["unknown_label_ms"] += 1000
                continue
            if not paired:
                totals["unpaired_ms" if known(observation) else "unknown_capture_ms"] += 1000
                continue
            ms, predicted = observation
            totals["evaluated_ms"] += 1000
            if label == "away":
                totals["incorrect_addition_ms"] += ms
            else:
                totals["missed_ms"] += 1000 - ms
                correct = ms if project == predicted else 0
                totals["correct_project_ms"] += correct
                totals["missed_correct_project_ms"] += 1000 - correct
                if project != predicted:
                    totals["wrong_project_ms"] += ms
    return report


def by_context(key, labels, baseline, candidate):
    """Overlapping diagnostic groups. Never add their totals together."""
    result = {"overall": evaluate(key, labels, baseline, candidate)}
    for tag in sorted(CONTEXT):
        selected = {t: group for t, group in key.items()
                    if t in labels and len(labels[t]) == 3 and tag in labels[t][2]}
        result[tag] = evaluate(selected, labels, baseline, candidate)
    return result


def _cells(start, end, truths, *ledgers):
    """Split all methods together and keep the original weight origin at every cut."""
    if type(start) is not int or type(end) is not int or start >= end:
        raise ValueError("invalid pilot window")
    ticks = {start, end}
    lanes = []
    for index, rows in enumerate((truths, *ledgers)):
        lane = []
        for row in rows:
            if len(row) != (3 if index == 0 else 4):
                raise ValueError("invalid row")
            a, b, project, *weight = row
            if type(a) is not int or type(b) is not int or b <= a:
                raise ValueError("invalid interval")
            if index == 0:
                if not isinstance(project, (set, list, tuple, frozenset)) or not project:
                    raise ValueError("expected independent label alternatives")
                choices = project
            else:
                if type(weight[0]) is not int or not 0 <= weight[0] <= 1_000_000 or (weight[0] and not project):
                    raise ValueError("invalid ledger allocation")
                choices = (project,)
            if any(x is not None and (not isinstance(x, str) or not x) for x in choices):
                raise ValueError("unknown project token")
            if a < end and start < b:
                ticks.update((max(start, a), min(end, b)))
                lane.append(row)
        lane.sort(key=lambda x: x[0])
        if any(x[1] > y[0] for x, y in zip(lane, lane[1:])):
            raise ValueError("overlap on one account clock")
        lanes.append(list(reversed(lane)))

    boundaries = sorted(ticks)
    for left, right in zip(boundaries, boundaries[1:]):
        for lane in lanes:
            while lane and lane[-1][1] <= left:
                lane.pop()
        label, *rows = [lane[-1] if lane and lane[-1][0] <= left else None for lane in lanes]
        yield right - left, set(label[2]) if label else set(), [
            _allocation(row, left, right) if row else None for row in rows
        ]


def _allocation(row, left, right):
    origin, _, project, ppm = row
    return project, (right-origin)*ppm//1_000_000 - (left-origin)*ppm//1_000_000


def _loss(width, allocation, truth):
    project, amount = allocation
    if truth is None:
        return amount
    return width - (amount if truth == project else 0)


def interval_bounds(start, end, truths, baseline, candidate):
    """Local paired improvement bounds on an exact [start, end) clock.

    Independent labels are (a, b, possible_projects), with None meaning away.
    Either ledger is a set of disjoint (a, b, project, weight_ppm) rows.
    A known uncredited row is (a, b, None, 0). Omitted coverage stays unknown.
    Weights share the existing ledger's original integer prefix, even across cuts.
    A misattributed millisecond costs one missed millisecond at most.
    """
    totals = dict(lower_ms=0, upper_ms=0, evaluated_ms=0, ambiguous_ms=0,
                  unlabelled_ms=0, unpaired_ms=0)
    for width, choices, (old, new) in _cells(start, end, truths, baseline, candidate):
        if not choices:
            totals["unlabelled_ms"] += width
            continue
        if old is None or new is None:
            totals["unpaired_ms"] += width
            continue

        gains = [_loss(width, old, g) - _loss(width, new, g) for g in choices]
        totals["lower_ms"] += min(gains)
        totals["upper_ms"] += max(gains)
        totals["evaluated_ms"] += width
        if len(gains) > 1:
            totals["ambiguous_ms"] += width
    return totals


def threefold_gate(start, end, truths, *, baseline, candidate, kairos, hindsight,
                   min_work_ms, min_away_ms, min_reference_error_ms, excluded_ms):
    """Descriptive test on one complete, independently labelled clock. See interval_bounds.

    Fix minimum durations before collecting data. A nonzero exclusion, unmeasured
    interval or insufficient reference error prevents a claim about this window.
    """
    for n in (min_work_ms, min_away_ms, min_reference_error_ms):
        if type(n) is not int or n < 1:
            raise ValueError("prespecify positive minimum durations in milliseconds")
    if type(excluded_ms) is not int or excluded_ms < 0:
        raise ValueError("invalid excluded duration")

    coverage = dict(evaluated_ms=0, work_ms=0, away_ms=0, ambiguous_ms=0,
                    unlabelled_ms=0, unpaired_ms=0, excluded_ms=excluded_ms)
    methods = ("baseline", "candidate", "kairos", "hindsight")
    margins = ("kairos_margin", "hindsight_margin", "work_gain", "away_gain", "wrong_project_gain")
    bounds = {name: [0, 0] for name in (*methods, "gain", *margins)}
    for width, choices, rows in _cells(start, end, truths, baseline, candidate, kairos, hindsight):
        if not choices:
            coverage["unlabelled_ms"] += width
            continue
        if None in rows:
            coverage["unpaired_ms"] += width
            continue
        coverage["evaluated_ms"] += width
        if len(choices) > 1:
            coverage["ambiguous_ms"] += width
        else:
            coverage["away_ms" if None in choices else "work_ms"] += width

        # Compare all methods against the SAME alternative before bounding.
        # Combining separate best/worst losses would allow contradictory labels.
        alternatives = []
        for truth in choices:
            old, new, k, h = (_loss(width, row, truth) for row in rows)
            gain = old - new
            wrong = [ms if truth is not None and p != truth else 0 for p, ms in rows[:2]]
            alternatives.append(dict(
                baseline=old, candidate=new, kairos=k, hindsight=h, gain=gain,
                kairos_margin=k - 3 * new, hindsight_margin=h - 3 * new,
                work_gain=gain if truth is not None else 0,
                away_gain=gain if truth is None else 0,
                wrong_project_gain=wrong[0] - wrong[1]))
        for key, interval in bounds.items():
            values = [alt[key] for alt in alternatives]
            interval[0] += min(values)
            interval[1] += max(values)

    reasons = [key for key in ("excluded_ms", "unlabelled_ms", "unpaired_ms") if coverage[key]]
    if coverage["work_ms"] < min_work_ms:
        reasons.append("insufficient_work")
    if coverage["away_ms"] < min_away_ms:
        reasons.append("insufficient_away")
    for name in ("baseline", "kairos", "hindsight"):
        if bounds[name][0] < min_reference_error_ms:
            reasons.append("insufficient_" + name + "_error")
    status = "inconclusive"
    if not reasons:
        # Positive improvement over shipped. Peer margins and safety margins may tie.
        thresholds = {"gain": 1, **dict.fromkeys(margins, 0)}
        reasons = [key for key, limit in thresholds.items() if bounds[key][0] < limit]
        if not reasons:
            status = "met_on_window"
        elif any(bounds[key][1] < thresholds[key] for key in reasons):
            status = "missed_on_window"
    return dict(status=status, reasons=reasons, coverage=coverage, bounds_ms=bounds)


def constrained_bounds(start, end, truths, baseline, candidate, *, max_switches):
    """Conditional min/max gain across independent, constant-label slots.

    The switch limit is independently established for this entire contiguous
    session. Never infer it from a recorder, UI focus or a prevailing project.
    Missing pairs, gaps and infeasible constraints yield no bound.
    """
    if type(max_switches) is not int or max_switches < 0:
        raise ValueError("invalid switch limit")
    truths = list(truths)
    # We must not allow a change of label at a scorer's own span boundary.
    boundaries = {min(b, end) for a, b, _ in truths if a < end and start < b}
    at, costs, states = start, {}, None
    budget = 2_000_000
    for width, choices, (old, new) in _cells(start, end, truths, baseline, candidate):
        if not choices or old is None or new is None:
            return None
        for label in choices:
            costs[label] = costs.get(label, 0) + _loss(width, old, label) - _loss(width, new, label)
        at += width
        if at not in boundaries:
            continue
        if states is None:
            states = {(g, 0): (cost, cost) for g, cost in costs.items()}
        else:
            budget -= len(states) * len(costs)
            if budget < 0:
                return None
            updated = {}
            for (last, k), (lo, hi) in states.items():
                for g, cost in costs.items():
                    used = k + (last != g)
                    if used <= max_switches:
                        key = g, used
                        low, high = updated.get(key, (lo + cost, hi + cost))
                        updated[key] = min(low, lo + cost), max(high, hi + cost)
            if not updated:
                return None
            states = updated
        costs = {}
    if not states:
        return None
    return min(lo for lo, _ in states.values()), max(hi for _, hi in states.values())


def design_weighted(key, population, labels, baseline, candidate):
    """Expansion estimates for sample() with a fixed equal-probability design per bin.

    Counts are exact fractions of milliseconds. Unknown and unpaired coverage
    remain separate. No dropping rows after label return or estimation of their
    missing outcomes. Never use on convenience samples or as a credit ledger.
    """
    from fractions import Fraction
    if set(population) != set(BINS) or any(type(n) is not int or n < 0 for n in population.values()):
        raise ValueError("expected original frame sizes")
    sizes = Counter(key.values())
    if any(sizes[g] > population[g] or (population[g] and not sizes[g]) for g in BINS):
        raise ValueError("missing or inconsistent stratum")
    report = evaluate(key, labels, baseline, candidate)
    estimates = {method: Counter() for method in ("baseline", "candidate")}
    for group, metrics in report.items():
        expansion = Fraction(population[group], sizes[group])
        for method, totals in metrics.items():
            for field, value in totals.items():
                estimates[method][field] += expansion * value
    return estimates
