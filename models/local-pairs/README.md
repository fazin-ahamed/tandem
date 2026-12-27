# Local counterfactual study

Offline retrospective estimates only. [Weights](retrospective.ubj) require XGBoost 3.2.0. They use later
observations and can assign probability to time beyond the official evidence window. Never use these estimates
for official hours, payment, or live credit. The server still uses its existing policy and signed reference.

## What changed

[The generator](../../research/local_pairs.py) uses the distribution of positive gaps up to ten minutes within
each of 145 [ABB Visual Studio logs](https://abb-iss.github.io/DeveloperInteractionLogs/) at
[revision 66ec725](https://github.com/abb-iss/DeveloperInteractionLogs/tree/66ec72511c4ea55f2184b058b77d220f1769d772).
5,661,655 gaps qualified. A scenario samples a profile uniformly within its split and draws eight pauses.
Only the pauses between synthetic editing and review actions use these timings. No raw IDE content, identity,
or work labels enter the model. See Damevski, Shepherd, Schneider and Pollock, *Mining Sequences of Developer
Interactions in Visual Studio for Usage Smells*, and Snipes, Nair and Murphy-Hill, *Experiences Gamifying
Developer Adoption of Practices and Tools*.

2,500 plans generate 10,000 sessions. Each plan has two alternative histories, each seen with original and
reduced telemetry. Correlated variants share one builder. The second history drops review or changes the
human activity. Human work takes precedence over concurrent agent activity. The sensor pass samples partial
observations from the planned phases. Durations, task outcomes and whether a run was useful are simulated.
No code was executed to verify the fictional tasks. Some variants become indistinguishable or completely empty.

The batch has 1,800 debugging, 1,800 delegation, 1,400 reading, 1,200 retry, 1,000 concurrent, 1,000 offline,
1,000 away and 800 ambiguous sessions. All concurrent plans are test-only. ABB profiles, builders and plan
groups are disjoint across 7,200 training, 900 calibration and 1,900 test sessions. The Rust exporter accepted
all sessions and emitted 205,458 rows. Dataset manifest SHA-256
`25a8e9d36a5ff4972986efbbc0ab7bb1ee12f7fb5fd227c4ee6b398b15ec72cc`.

[The estimator](../../research/retrospective.py) divides the observed timeline at 30-second intervals and event
boundaries. It uses elapsed and remaining times to human acts, prompts, interventions, presence changes and
agent events, plus human spans, overlapping runs, direction, task follow-up and failure. Later non-prompt
actions on the task are a proxy for review. Time since a prior prompt alone cannot prove useful delegation.
The three outputs are expected human, delegated and other occupancy. Labels weight training by milliseconds
of intersection. Unknown time is excluded. No session ID, builder, scenario, coverage flag or label boundary
is a feature. Empty evidence earns a zero estimate. Calibrating uses early stopping on separate builders.

## Results

Each cell gives mean absolute error in minutes for human time / human plus delegated time. The baseline
is a signed server replay on the same examples. The [report](report.json) also contains precision, recall,
bias, false minutes and uncertainty by cohort. Fractional occupancy contributes proportionally to overlap.

| Held-out data | Shipped | Mixed retrospective |
|---|---:|---:|
| 1,900 new sessions | 6.26 / 6.35 | 3.51 / 3.35 |
| 128 Rust days, seed 547013 | 39.61 / 95.09 | 21.02 / 16.92 |
| 281 Adaption v2 sessions | 7.37 / 11.26 | 7.09 / 11.63 |
| 240 final Rust days, seed 902107 | 30.69 / 80.84 | 21.32 / 19.68 |

The first three sets informed model choice. The last was generated after selection. All use synthetic truth.
Final error ratios were 1.44× for human time and 4.11× including delegation. Paired 95% bootstrap intervals
were 1.21–1.71 and 3.21–5.35, with 2,000 draws over 60 builders. The local bootstrap resamples plans and
does not account for reuse of timing profiles. The importer collapses the Adaption split to one source group,
so the report omits that interval. Shared simulator assumptions limit every result.

On the final set, human precision fell from 88.6% to 83.9% as recall rose from 74.2% to 81.8%. Inclusive
precision fell from 93.0% to 90.0% as recall rose from 59.7% to 87.3%. Agent-only human error improved from
98.7 to 59.3 minutes, while full coverage worsened from 7.8 to 8.0 and unlocked from 8.6 to 10.2. On the
70 original reading scenarios human recall was 88.7%, dropping to 38.0% under masking. This measures the
whole reading session, including setup and review. The earlier daily ridge forecast trained on the original
simulator scored 22.94 / 21.04 on these days using its own gross totals protocol.

### Training controls

Same retrospective architecture, different training sources. Modal received compressed synthetic numeric
training and calibration arrays. All replay tests stayed local.

| Training source | Local test | 128 Rust days | Adaption v2 |
|---|---:|---:|---:|
| Local only | 4.06 / 3.81 | 73.95 / 60.22 | 8.24 / 10.13 |
| Original simulator only | 5.32 / 6.55 | 21.33 / 16.92 | 6.58 / 9.92 |
| Both | 3.51 / 3.35 | 21.02 / 16.92 | 7.09 / 11.63 |

The new examples helped most on their own distribution. The large Rust inclusive gain came primarily from
retrospective inference. A separate signed native tree fit on local rows passed runtime parity but scored
5.5 / 8.2 locally and 41.9 / 103.6 on the 128 days. It stays out of production. No personal data collection,
online benchmark, representative real-world test, or official accounting change was performed.

## Reproduce locally

Use the [pilot build instructions](../adaption-v1/README.md#reproduce), NumPy and `xgboost-cpu==3.2.0`.
Set `archive` to the pinned ABB source ZIP and `batch` to the second Adaption export.

```sh
set -e
work=$(mktemp -d)
r=target/release/tandem-research
python research/local_pairs.py "$archive" "$work/local"
target/release/tandem-server export-features "$work/local" --out "$work/rows.jsonl"
"$r" model synthetic "$work/original" --seed 11 --builders 120 --days 3
"$r" model synthetic "$work/independent" --seed 547013 --builders 160 --days 4
"$r" model synthetic "$work/final" --seed 902107 --builders 300 --days 4
python research/adaption.py "$batch" "$work/external"
python research/retrospective.py "$work/mixed.ubj" --fit "$work/local" "$work/original"
python research/retrospective.py "$work/mixed.ubj" --compare \
  "$work/local" "$work/independent" "$work/external" "$work/final"
```
