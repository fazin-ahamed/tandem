# Agent-only human time

Signed synthetic model for the owner's experimental human estimate. Nest installs it
beside the primary bundle as `agent-only`. A pass needs a human prompt and an agent
run start before the cutoff. Editor, browser, presence or other independent activity
in that history keeps the primary model. The routing decision uses events only.
Delegation stays on the primary model. Official accounting is unchanged on Nest.

On synthetic seed 681711 (300 builders × 4 days), the test split contained 68
agent-only days from 17 builders. Whole-day strict replay on those days gave

| Model | Human precision | Human recall | Mean absolute minutes/day |
| --- | ---: | ---: | ---: |
| synthetic-v1 | 69.6% | 17.3% | 114.0 |
| agent-v1 | 76.7% | 21.3% | 109.6 |

These are duration-weighted precision and recall. Silent work is still frequently
missed. No real-world accuracy has been established. The packaged report measures
individual rows across all telemetry types, a different task. Unconditional use
increased daily error across all 240 test days from 38.3 to 39.1 minutes.

## Training

Generate 120 builders × 3 days each with `tandem-research model synthetic` for
seeds 631859 and 11. Export both with `tandem-server export-features`. Use the first
export with dataset name `agent-v1-balanced`, keeping train and test rows and the
calibration builders whose numeric ID ends in 3. Append only the second export's
calibration rows with builder prefix `second-` replacing `synthetic-`. Keep row order.
Development replay used a separate seed, 730189 (180 builders × 3 days).

```sh
python research/train.py balanced.jsonl --depth 4 --rate .22 --rounds 48 \
  --sparse-bins --split-quiet --score-scales 3 1.4 --out tree.json --parity parity.json
```

The first split separates quiet from observed segments. One ensemble contains
both experts with a zero contribution from the inactive branch. Calibration and
signing use `tandem-research model package` in strict mode. All 64 parity cases passed.

The specialist expires 2027-01-19 UTC. On expiry or failed verification the server
uses the valid primary model. Removing the sibling directory and refreshing models
also disables the specialist.
