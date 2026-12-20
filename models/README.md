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
