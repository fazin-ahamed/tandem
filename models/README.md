# Model bundles

`synthetic-v1` was trained on made-up days (`tandem-research model synthetic`, seed 11, 120 builders, 3 days) with
`research/train.py` (depth 3, rate 0.1). It shows the pipeline works and recovers the generator's own assumptions.
Nothing is known about its accuracy on real work. It expires 365 days after it was packaged; after that a server
using it falls back to the strict rules. The signing key is not here; `trust.json` holds only the public key.

[How bundles are trained, checked and served](../docs/model-pipeline.md).
