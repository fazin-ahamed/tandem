# Second Adaption Labs batch

Both signed drafts are offline. Keep the shipped reference. These sessions and the simulator days are fictional.

## Data audit

Input SHA-256 `7fb50a7fc45f243308e08c3cbd7c17c7283719169cafbc9700e6c9e3243624c7`.
Of 1,078 rows, 19 failed validation, 561 overlapped a higher-priority split and 130 reused a session ID within a split.
The [importer](../../research/adaption.py) kept 69 train, 18 calibration and 281 test sessions. Training contains
33.9 labelled hours, about 37% human and 26% delegated. All 462 retained edit and review events lack `duration_ms`.
They remain point observations. No duration was inferred from the answers.

The generator supplied no calibration split. In that case only, reserve training builders whose SHA-256 first
byte is below 51. Test still has priority over calibration and training. Builder, session, group and mapped
event-type sequences cannot cross retained splits. These filters discard some genuinely different timelines.
Test rows come from 234 builder IDs and are not necessarily independent.

Among the 1,059 valid rows, no two records in a named group shared builder, split and end time with distinct
session IDs. All start at zero. Instead, [paired replay](../../research/paired.py) removes human observations
except prompt submissions and interventions. Agent, system and presence events stay. It keeps the same labels,
builder and cutoff. Two test sessions were unchanged, leaving 279 pairs.

## What the sensors miss

On those pairs, 24.1% of labelled human minutes fell outside ten minutes of any human act, rising to 54.8%
under masking. Measured using [the replay act list](../../research/evaluate.py) and the
[projection window](../../crates/server/src/projection.rs). Extra trees cannot credit time outside that window.
The mask simulates lost observations. It cannot tell us what a real person did.

| Human recall, 279 pairs | Original | Masked |
|---|---:|---:|
| Shipped | 41.3% | 18.1% |
| Direct fit | 40.5% | 15.3% |
| Compact without masking | 43.1% | 18.9% |
| Paired compact | 43.9% | 20.4% |

## Model choice

The [direct fit](report.json) adds 1,734 training rows to the quiet and observed specialists. We tried 0.1%, 1%
and 5% of fitting weight per specialist. The 1% run led on delegation-inclusive F1 over 24 selection days
(seed 2000), 0.8035 versus 0.7991 shipped and 0.8021 without the upload. The gain missed the 0.005 threshold.
The 5% run looked strongest on 18 imported calibration sessions but worsened inclusive test error to 11.7 minutes.
The simulator alone controlled early stopping and probability calibration.

[Paired compact](paired-compact/report.json) learns from 108 simulator training days plus 83 masked copies with
useful remaining events. It uses the upload for evaluation only. This experiment adapts the idea of dropping
input channels from [Neverova et al.](https://arxiv.org/abs/1501.00102) by recomputing features after removal.
Each builder keeps its total weight. We chose this experiment after inspecting the imported test errors, so
those results are diagnostic. The final 128 simulator days were unseen by both experiments.

Mean absolute error in minutes. Each cell shows human only / including delegated work.

| Model | 281 imported sessions | 60 days, seed 829371 | 128 days, seed 947613 |
|---|---:|---:|---:|
| Shipped | 7.4 / 11.3 | 16.5 / 76.2 | 49.1 / 108.5 |
| Specialists without upload | 7.3 / 11.1 | 16.3 / 74.9 | — |
| Direct fit | 7.6 / 11.6 | 16.4 / 75.6 | 48.5 / 107.8 |
| Compact without masking | 7.2 / 11.1 | 16.1 / 75.3 | 48.4 / 107.3 |
| Paired compact | 7.1 / 10.9 | 15.8 / 77.1 | 47.4 / 107.7 |

On 281 imported sessions, human precision moved from 64.6% to 66.7% for the direct fit and 61.6% for paired
compact. The [cycle checks](../../research/cycle.py) found 6, 4 and 14 lane failures respectively, including
increases in credit after removing late human evidence. Each had zero failures on the 24 selection and 60
simulator days. Neither draft should change official time.

| Local measurement | Shipped | Paired compact |
|---|---:|---:|
| Distinct labelled fitting and calibration hours | 1,806 | 882 |
| Trainer wall time, one run, including loading rows and parity export | 25.64 s | 9.49 s |
| Tree bytes | 100,883 | 41,209 |
| Tree score, every feature set to one | 1.20 µs | 0.39 µs |
| Tree score, every feature missing | 0.98 µs | 0.25 µs |

The [speed test](../../crates/inference/tests/speed.rs) reports tree scores only, median of five release runs here.
Training excludes feature generation. Compact without masking already used 43,466 bytes and required fewer
training rows. Most speed gains come from fewer trees. No end-to-end or real-work improvement was measured.

## Reproduce

Use the [pilot recipe](../adaption-v1/README.md#reproduce) with the new input, keeping the same simulator base.
For the direct fit use the dataset suffix `-adaption2` and add `--split-quiet` with `--share adaption-train=0.01`.
For the compact fit, the following starts from the pilot's exported directories.

```sh
cp -r "$work/base" "$work/half"
jq '.name += "-alternate" | .sessions |= [to_entries[] | select(.key % 2 == 0 or .value.split == "test") | .value]' \
  "$work/base/dataset.json" > "$work/half/dataset.json"
python3 research/paired.py "$work/half" "$work/augmented" augment
target/release/tandem-server export-features "$work/augmented" --out "$work/paired.jsonl"
python3 research/train.py "$work/paired.jsonl" --sparse-bins --depth 4 --rate 0.21 --rounds 48 \
  --out "$work/compact.json" --parity "$work/compact-parity.json"
for mode in original masked; do
  python3 research/paired.py "$work/import" "$work/$mode" "$mode"
  for model in models/synthetic-v1 models/compact-v1 models/adaption-v2 models/adaption-v2/paired-compact; do
    python3 research/evaluate.py "$work/$mode" --bundle "$model/bundle" --trust "$model/trust.json"
  done
done
```

The compact report used a separate export of masked training rows appended after the originals.
The single augmented export reproduced the exact same tree and parity cases. For the two simulator evaluations,
generate 100 builders over three days and 160 builders over four days respectively, then replay their test splits.
