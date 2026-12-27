# Human-time study

[Human-only weights](human.ubj) for [offline replay](../../research/human.py). The estimator uses later
events, so these measurements apply to retrospective analysis only. No recorder settings, official
credit or deployment configuration changed.

## Results

The target was to halve mean absolute human-time error relative to the shipped model, with no loss
of human precision. Each row uses the same 400 test days from 80 previously unseen simulated builders.
The editor condition adds simulated editor activity spans to the 100 days originally limited to agent
telemetry. Labels, cutoff and scenario assignments matched across all 400 pairs. The 300 remaining
days already had editor coverage. The cohort called `agent` keeps its original name in both reports.

| Evidence | Model | Error, min/day | Precision | Recall |
|---|---|---:|---:|---:|
| Original | Shipped | 33.1 | 88.4% | 73.8% |
| Original | Previous retrospective | 21.37 | 83.9% | 81.7% |
| Original | Human-only | 19.08 | 91.81% | 84.35% |
| Editor added | Shipped | 9.0 | 89.4% | 90.1% |
| Editor added | Previous retrospective | 10.64 | 90.2% | 92.7% |
| Editor added | Human-only | 5.90 | 95.86% | 96.08% |

The same-input gain was 1.73×. The model missed the 2× target. With additional editor evidence
the combined change reached 5.61× relative to the original shipped setup. The model alone contributed
1.53× versus the shipped model with the same additional observations. All labels were synthetic.

Resampling whole builders together with their five days, 5,000 paired draws with seed 991 gave a 95%
interval of 1.60–1.93 for the same-input MAE ratio and +2.0 to +4.8 percentage points for the precision
difference. For model plus editor coverage versus original shipped, the intervals were 4.10–7.24 and
+6.6 to +8.6 points. Uncertainty about real developers and different simulators is outside these intervals.

On the agent-only cohort, error fell from 105.5 to 60.48 minutes with unchanged signals, but precision
was only 67.67% versus 67.4% shipped. Editor spans brought this cohort to 7.76 minutes and 93.73%.
Across all days, false human minutes fell from 24.38 for the prior retrospective model to 11.74.
On the previously inspected Adaption v2 sessions, human-only error was 6.89 versus 7.37 minutes shipped,
and precision was 70.14% versus 64.6%. On 1,900 local synthetic test sessions the figures were
3.56 versus 6.26 minutes and 88.48% versus 57.5%. See the [group results](report.json).

## Method

The binary XGBoost estimator adds editing, navigation, task repeats, checks, focus loss, and directed
versus unprompted runs to the earlier time-gap features. Training weights are minutes of overlap with
known classes. Builder identity, coverage tag, event IDs and ground truth never enter the predictor.
Calibration builders govern early stopping. The 200-day development replay used seed 761039.
With editor activity spans, the model selects intervals at probability 0.45 or above. Otherwise it ranks
intervals by human probability, caps the total at the expected human minutes, and stops when the average
predicted probability drops below 0.70. This threshold does not guarantee observed precision. Sessions
with no human acts receive zero. Minutes outside annotated intervals or marked unknown do not affect scores.

A separate agent-only fit with simulator seeds 327701–327703 reached 69.07% precision on the sparse
development cases at the same 0.70 rule, below the shipped 69.3%. Lowering the threshold reduced error
at further cost to precision. The additional specialist was discarded.

## Reproduce

Build both release binaries and use NumPy plus xgboost-cpu 3.2.0. Set `local` to the
[10,000-session dataset](../local-pairs/README.md#reproduce) and `batch` to the second Adaption JSONL.

```sh
set -e
work=$(mktemp -d)
r=target/release/tandem-research
"$r" model synthetic "$work/train" --seed 56347 --builders 250 --days 5
python research/human.py "$work/retrained.ubj" --fit "$work/train" "$local"
"$r" model synthetic "$work/test" --seed 418299 --builders 400 --days 5
"$r" model synthetic "$work/editor" --seed 418299 --builders 400 --days 5 --editor-spans
python research/adaption.py "$batch" "$work/external"
python research/human.py "$work/retrained.ubj" "$work/test" "$work/editor" "$work/external" "$local"
for data in test editor; do
  python research/evaluate.py "$work/$data" --bundle models/synthetic-v1/bundle --trust models/synthetic-v1/trust.json
done
python research/retrospective.py models/local-pairs/retrospective.ubj "$work/test" "$work/editor"
```

Local retraining reproduced SHA-256 `488276005e8c27bcfaecf663b24b7f2f3981b93a48e82e2547d3cfd6f75c6249`.
