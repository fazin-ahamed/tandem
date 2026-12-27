#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Recompute paired synthetic totals. Reads data only from the exact study."""
from collections import defaultdict
from hashlib import file_digest
import json
from random import Random
from statistics import mean
import sys
from zipfile import ZipFile

STUDY = 'd59e55330777e4fdb82727ce8acb18e026ce45b41ffc5c09bf26b18413bd38c2'
FIELDS = ('truth_work_ms', 'missed_ms', 'missed_correct_ms', 'wrong_project_ms',
          'unassigned_ms', 'false_ms', 'truth_watch_ms', 'watch_credited_ms', 'stacked_ms')


def read(path):
    with open(path, 'rb') as stream:
        if file_digest(stream, 'sha256').hexdigest() != STUDY:
            raise ValueError('expected original research archive')
        stream.seek(0)
        groups = defaultdict(dict)
        with ZipFile(stream) as study:
            for member in ('calculation/recovery_base', 'calculation/recovery_bridge',
                           'calculation/recovery_run_bridge', 'judge/recovery_fixed'):
                for raw in study.open('Tandem_100_Pass_Research/' + member + '.jsonl'):
                    row = json.loads(raw)
                    key = row['absent'], row['set'], row['family'], row['seed']
                    # These are exact only for the supplied, nonstacked projections.
                    if row['stacked_ms'] != 0 or row['tool'] in groups[key]:
                        raise ValueError('stacked or repeated score')
                    row['missed_correct_ms'] = row['missed_ms'] + row['wrong_project_ms'] + row['unassigned_ms']
                    if row['missed_correct_ms'] > row['truth_work_ms']:
                        raise ValueError('invalid project allocation')
                    groups[key][row['tool']] = row
    if len(groups) != 136:
        raise ValueError('wrong corpus size')
    for group in groups.values():
        if set(group) != {'base','bridge','run_bridge','Kairos v18','Hindsight 0.2.0 effort'}:
            raise ValueError('missing scorer')
        for metric in ('truth_watch_ms','truth_work_ms','wall_ms'):
            if len({row[metric] for row in group.values()}) != 1:
                raise ValueError('unmatched truth')
    return groups


def summary(groups, absent):
    clusters = defaultdict(list)
    for (no_work, bank, family, seed), scores in sorted(groups.items()):
        if absent == no_work:
            clusters[bank, family].append(scores)
    if len(clusters) != 17 or {len(v) for v in clusters.values()} != {4}:
        raise ValueError('unbalanced histories')
    rows = [row for family in clusters.values() for row in family]
    rng = Random(49211)
    resamples = [rng.choices(range(17), k=17) for _ in range(4000)]
    report = {}
    for tool in sorted(rows[0]):
        totals = {key:sum(row[tool][key] for row in rows) for key in FIELDS}
        def delta(row):
            def loss(name):
                return row[name]['missed_correct_ms'] + row[name]['false_ms']
            return loss(tool)-loss('base')
        changes = [mean(map(delta, family)) for family in clusters.values()]
        bootstrap = sorted(sum(changes[i] for i in indices)/17 for indices in resamples)
        report[tool] = dict(totals_ms=totals,
            family_means_below_base=sum(d < 0 for d in changes),
            delta_error_ms_per_history=round(mean(changes), 2),
            resampled_family_range_ms=[round(bootstrap[i], 2) for i in (99, 3899)])
    return report


if __name__ == '__main__':
    scores = read(sys.argv[1])
    print(json.dumps(dict(archive_sha256=STUDY, work=summary(scores, False),
                          no_work=summary(scores, True)), indent=2))
