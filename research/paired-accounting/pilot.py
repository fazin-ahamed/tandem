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


def interval_bounds(start, end, truths, baseline, candidate):
    """Local paired improvement bounds on an exact [start, end) clock.

    Independent labels are (a, b, possible_projects), with None meaning away.
    Either ledger is a set of disjoint (a, b, project, weight_ppm) rows.
    A known uncredited row is (a, b, None, 0). Omitted coverage stays unknown.
    Weights share the existing ledger's original integer prefix, even across cuts.
    A misattributed millisecond costs one missed millisecond at most.
    """
    if type(start) is not int or type(end) is not int or start >= end:
        raise ValueError("invalid pilot window")
    ticks = {start, end}
    lanes = []
    for index, rows in enumerate((truths, baseline, candidate)):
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

    totals = dict(lower_ms=0, upper_ms=0, evaluated_ms=0, ambiguous_ms=0,
                  unlabelled_ms=0, unpaired_ms=0)
    boundaries = sorted(ticks)
    for left, right in zip(boundaries, boundaries[1:]):
        for lane in lanes:
            while lane and lane[-1][1] <= left:
                lane.pop()
        label, old, new = [lane[-1] if lane and lane[-1][0] <= left else None for lane in lanes]
        width = right - left
        if label is None:
            totals["unlabelled_ms"] += width
            continue
        if old is None or new is None:
            totals["unpaired_ms"] += width
            continue

        def loss(row, truth):
            origin, _, project, ppm = row
            amount = (right-origin)*ppm//1_000_000 - (left-origin)*ppm//1_000_000
            if truth is None:
                return amount
            return width - (amount if truth == project else 0)

        gains = [loss(old, g) - loss(new, g) for g in set(label[2])]
        totals["lower_ms"] += min(gains)
        totals["upper_ms"] += max(gains)
        totals["evaluated_ms"] += width
        if len(gains) > 1:
            totals["ambiguous_ms"] += width
    return totals
