# SPDX-License-Identifier: AGPL-3.0-only
"""Offline pilot on consented, separately labelled one-second windows. Never changes credit."""
from collections import Counter, defaultdict
from random import Random

BINS = ("neither", "competitor_only", "tandem_only", "both")
LABELS = {"quiet_work", "away", "dictation", "typing", "multi_device", "project_switch", "uncertain"}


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
    Labels map timestamps to (class, project token). Predictions map to (weighted ms, project token).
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
        label, project = labels.get(start, ("uncertain", None))
        if group not in BINS or label not in LABELS:
            raise ValueError("invalid stratum or label")
        observed = [baseline.get(start), candidate.get(start)]
        paired = all(known(row) for row in observed)
        for name, observation in zip(("baseline", "candidate"), observed):
            totals = report.setdefault(group, {}).setdefault(name, dict(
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
                if project != predicted:
                    totals["wrong_project_ms"] += ms
    return report
