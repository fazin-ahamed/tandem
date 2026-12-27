# Model bundles

`synthetic-v1` was trained on made-up days (`tandem-research model synthetic`, seed 11, 120 builders, 3 days) with
`research/train.py` (depth 3, rate 0.1). It shows the pipeline works and recovers the generator's own assumptions.
Nothing is known about its accuracy on real work. It expires 365 days after it was packaged; after that a server
using it falls back to the strict rules. The signing key is not here; `trust.json` holds only the public key.

A larger run on 2026-12-13 (`research/cycle.py`, 150 builders, 4 days, four rounds aimed at the weakest kind of day)
did not replace it. No later round beat the first by the cycle's margin, and the first round's model was no clear
improvement on `synthetic-v1` on the same made-up days:

| 24 days, person only | Minutes off per day | F1 | Precision | Recall |
|---|---|---|---|---|
| Reserved set, `synthetic-v1` | 52.1 | 0.637 | 0.832 | 0.516 |
| Reserved set, new | 47.4 | 0.649 | 0.802 | 0.545 |
| Selection set, `synthetic-v1` | 17.7 | 0.868 | 0.877 | 0.859 |
| Selection set, new | 20.2 | 0.862 | 0.854 | 0.871 |

The new model counts more time that was not work (lower precision), so the shipped one stays.

[How bundles are trained, checked and served](../docs/model-pipeline.md).

## December 20 evaluation

A new synthetic cycle used 180 builders over four days and two additional hands-on rounds. Selection F1 for the delegated lane was 0.7948, 0.7938 and 0.7942 respectively. Neither focused round cleared the 0.005 improvement threshold. On the 24 reserved days the first candidate reduced person-only daily error from 52.1 to 47.5 minutes and improved recall from 0.516 to 0.547, but precision fell from 0.832 to 0.805. Delegated precision also fell from 0.898 to 0.868. We retained the signed bundle.

The [shared neural experiment](../docs/continual-learning.md#shared-learning-on-nest) predicts subsequent human activity separately. Its checkpoint has no authority to change counted time.

## Adaption Labs pilot

[adaption-v1](adaption-v1/README.md) is a signed research draft trained with 246 additional synthetic sessions.
It missed more work on short sessions and did not clear the selection threshold. Keep `synthetic-v1` as the reference.

## Evidence and efficiency experiments

Both drafts keep the current time limits, task checks and overlap rules. Neither is enabled in deployment.
The runtime now looks up each declared feature once per score and reuses those values in every tree.
The [next generation prompt](adaption-v1/next-batch.md) requests one event stream and label endpoints.
The importer reconstructs interval starts and computes durations locally. Earlier exports still require matching totals.

| Draft | Training design | Model bytes | Human error | Error including delegation |
|---|---|---:|---:|---:|
| [Shipped reference](synthetic-v1/report.json) | 190 depth-3 trees | 100,883 | 26.3 | 77.4 |
| [Compact](compact-v1/report.json) | 46 depth-4 trees, half the fitting and calibration sessions | 43,466 | 26.1 | 77.2 |
| [Specialists](specialists-v1/report.json) | 74 quiet trees, 26 observed trees and one routing tree | 226,674 | 25.9 | 76.8 |

Errors are mean absolute minutes per day on 80 synthetic test days (seed 81357, 100 builders, four days).
The two specialists learn different features, class priors and stopping points. The first split of each tree
uses reporting source count to select its contribution. A single signed ensemble and calibration map serve both.
The larger file includes zero leaves for the inactive branch. A single depth-5 model with otherwise identical
settings scored 25.9 and 77.3 minutes. The second specialist mainly helped delegation in this run.

On 64 of those same days with editor evidence available, restricting the shipped model to agent harness logs
gave errors of 116.0 and 185.2 minutes. Adding the editor reduced them to 8.8 and 83.0. Using all available
sources yielded 7.7 and 51.7. The masks kept source IDs `claude`, then `claude` plus `vscode`, then all.
These comparisons change available evidence. They're not model-only improvements. The next batch should
pair full and partial records of the same work to separate visibility from inferred activity.

Training used the original seed 11, 120 builders and three days. To reproduce the specialists, add
`--split-quiet --sparse-bins --depth 5 --rate 0.14` to the [trainer](../research/train.py).
For compact, keep every test session and zero-based even indices of the original dataset's sessions array,
append `-alternate` to the dataset name, export features and use `--sparse-bins --depth 4 --rate 0.21 --rounds 48`.
This used 882 labelled hours for fitting and calibration versus 1,806. Each draft passed 64 Python/Rust
parity checks. On 24 selection days (seed 2000), adding agent chatter or removing evidence increased
credit in four checks for the reference, three for compact and one for specialists. Both drafts fell short
of the 0.005 selection F1 improvement required for promotion.

One local run of the trainer including row loading and parity export took 24.05 seconds for the reference
and 6.60 for compact. The reference tree reproduced byte for byte. On the reference model the median of
five release runs of [the speed test](../crates/inference/tests/speed.rs) fell from 4.38 to 1.18 microseconds
with all 38 features set to one, and from 1.06 to 0.96 with all missing. Compact took 0.38 and 0.24 on the
new runtime. These are tree scores only. Whole-server latency and real user accuracy remain unmeasured.

A separate check after choosing both drafts used 120 test days (seed 610317, 150 builders, four days).
Human / inclusive errors were 41.1 / 92.0 for the reference, 40.6 / 91.6 for compact and 40.4 / 91.2 for
specialists. Person-only precision was 87.6%, 87.0% and 87.7%, respectively. On the earlier 27 imported
sessions, specialists increased both errors by 0.1 minutes relative to the reference. No model halved error.

## Retry and missing-evidence research

[Recovery experiments](recovery-v1/README.md) compare an optional signed retry specialist with the reference and measure a separate estimate of whole-day totals. Neither replaces the deployed model. The server and feature exporter now coalesce rapid liveness repeats before segmenting the model input.

## Second activity batch

[Imported sessions and paired replay](adaption-v2/README.md) compare training on 69 additional sessions
with simulating missing observations locally. Paired compact scored faster and lost precision. Both drafts stay offline.

## Local counterfactual sessions

[Retrospective study](local-pairs/README.md) uses ABB timing distributions and 10,000 fictional sessions.
It improved synthetic daily totals while reducing precision. It has no effect on official credit.

## Human-only retrospective estimates

[Human-time study](human-v1/README.md) separates model changes from the effect of adding editor observations.
The same-input model reduced human error by 42% while improving precision on 400 simulated days.
