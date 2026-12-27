# Separating missed work from unsupported credit

These are offline experiments on generated days. No account, recorder, official total or release pointer changed.

## What went wrong

On 35 nonempty agent-only test days (seed 735821), the reference missed 97.4 minutes of labelled human activity
per day. Of those, 50.4 minutes were outside the ten-minute reach of any recorded human act. On 32 full-telemetry
days, only 0.2 minutes were outside reach. A better classifier still cannot credit those missing intervals.
The 36th agent-only day had no events and remains in the aggregate error figures.

Developer observations across applications can capture reading and comprehension work that an IDE alone misses
([Xia et al.](https://research.monash.edu/en/publications/measuring-program-comprehension-a-large-scale-field-study-with-pro/)).
[Che et al.](https://arxiv.org/abs/1606.01865) use observation masks and elapsed time in irregular time series.
We tested the underlying idea here by splitting on available human evidence and measuring gaps.
Neither paper validates Tandem's estimates.

Another error was avoidable. Repeated liveness messages changed the segment boundaries. The server now keeps the first
ping within the policy tolerance for a device, source, project, task and run. The execution clock still reads every
original event. Across the 24 selection days and 96 days from seed 735821, adding a duplicate one millisecond later
increased credit beyond the cycle tolerance in 14 lane checks before the fix and zero after. Empty traces have zero
credit and skip replay. This check covers rapid repeats, not sustained forged activity.

## Interval experiment

The signed draft here uses the normal six-class trainer with extra retry-heavy training sessions. A rapid follow-up
is a human prompt within a minute after a directed run closes on that project and task. In research replay only,
use the draft for the whole session when at least three such follow-ups constitute more than half of all human prompts.
This can confuse legitimate back-and-forth with retries. No prompt contents enter the decision.

Mean absolute error in minutes over labelled time. Each cell shows reference → optional routing.

| Test mix | Routed | Person | Including delegation |
|---|---:|---:|---:|
| 70% retry focus, 324173 | 30/30 | 84.4 → 13.9 | 51.5 → 29.5 |
| 25% retry focus, 610751 | 34/48 | 37.7 → 34.8 | 66.9 → 71.3 |
| Ordinary, 617821 | 0/36 | 21.4 → 21.4 | 83.1 → 83.1 |

On the retry-heavy sample, human precision rose from 39.1% to 78.9% and recall from 80.0% to 82.3%.
That sample informed the routing design. The mixed and ordinary samples followed the choice of threshold.
Using the draft on every selection day reduced human precision from 87.7% to 85.4%. Keep the reference in service.

## Daily estimate experiment

[day_estimate.py](../../research/day_estimate.py) fits two small ridge regressions to errors in the reference's
daily totals. One handles days with only prompts and interventions as human evidence. The other handles richer days.
Inputs include replay totals, activity gaps, directed and automatic run lengths and fast follow-ups.
No builder ID, simulator persona, session cutoff, label boundary or judgement enters the regression.
The estimate is bounded by the observed time span. With no human activity it retains the reference.
It does not allocate time to intervals, prove a run useful or award credit.

The comparison uses the signed replay's displayed totals, rounded to hundredths of an hour, against the full
labelled day. Unlike interval evaluation, this includes any reported time beyond the last label.
Each row shows mean absolute error in minutes, reference → estimate.

| Test set | Days | Person | Including delegation |
|---|---:|---:|---:|
| Ordinary, 735821 | 96 | 36.44 → 24.63 | 78.74 → 22.65 |
| Ordinary, 66017 | 60 | 37.32 → 18.63 | 89.54 → 19.74 |
| Ordinary, 617821 | 36 | 21.06 → 12.04 | 81.61 → 14.14 |
| Mixed, 610751 | 48 | 38.76 → 21.99 | 66.09 → 21.47 |
| Retry-heavy, 324173 | 30 | 86.27 → 14.18 | 52.85 → 15.19 |
| All ordinary | 192 | 33.83 → 20.39 | 82.65 → 20.14 |
| All sets | 270 | 40.53 → 19.99 | 76.40 → 19.83 |

Pooled results weight days equally and include the two deliberately difficult mixes.
On ordinary days average positive error, counting underestimates as zero, rose from 3.18 to 10.89 minutes
for human time and from 0.25 to 9.19 including delegation. These forecasts are unsuitable for official hours.
All data come from one simulator. Real rates of silent work, absence, retries and unavailable sensors are unknown.

## Repeat the checks

Use fresh scratch space. From the repository root run the following in Bash.

```sh
set -e
cargo build --locked --release -p tandem-research -p tandem-server
work=$(mktemp -d)
r=target/release/tandem-research
"$r" model synthetic "$work/base" --seed 254376 --builders 180 --days 4
"$r" model synthetic "$work/loops" --seed 37083 --builders 30 --days 2 --focus retry --focus-percent 65
"$r" model synthetic "$work/idle" --seed 42002 --builders 30 --days 2 --focus unattended --focus-percent 70
"$r" model synthetic "$work/test" --seed 735821 --builders 120 --days 4
"$r" model synthetic "$work/mixed" --seed 610751 --builders 80 --days 3 --focus retry --focus-percent 25
python3 research/day_estimate.py "$work/base" "$work/loops" "$work/idle" "$work/test"
"$r" model verify models/recovery-v1/bundle --trust models/recovery-v1/trust.json
python3 research/evaluate.py "$work/mixed" --bundle models/synthetic-v1/bundle \
  --trust models/synthetic-v1/trust.json --retry-model models/recovery-v1
```

For the other test sets, use 100 builders × 3 days for 66017, 60 × 3 for 617821 and 50 × 3 with
`--focus retry --focus-percent 70` for 324173. The daily experiment uses training splits only for fitting.
For the signed draft export base and loops separately with the server. Keep every base row. Append only the
loops training rows, prefixing their builder names with `retry-`. Set the header dataset name to
`synthetic-254376-retry37083`. Use `research/train.py` with `--depth 5 --rate 0.14 --sparse-bins` and
the [standard packaging procedure](../../docs/model-pipeline.md#from-labelled-sessions-to-a-signed-bundle).
The server matched all 64 parity vectors. The [packaging report](report.json) scores rows, not whole days.
