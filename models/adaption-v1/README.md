# Adaption Labs activity pilot

Research draft, 2026-12-20. The deployment still uses `synthetic-v1`. No real work was evaluated.

## What changed

[The importer](../../research/adaption.py) reads the synthetic v1 activity export, checks that prompt and completion
describe the same session, and requires ordered events, contiguous labels and exact class totals. It kept 279 of 673
records. It rejected 276 invalid records, 12 without translatable events, 51 with cross-split overlap and 55 with a
reused session ID. The 258 totals mismatches in the initial audit overlap these exclusions.

Test has priority over calibration, then training. A builder ID, session ID, counterfactual group or sequence of
mapped event types cannot appear in two retained splits. This conservative check can discard distinct sessions.
A unique ID does not guarantee independent examples. The importer replaces IDs and leaves out text, token counts,
confidence and label explanations. It maps duration-bearing edits and reviews to spans, point reviews to interventions,
and associates agent events with the latest run for their project and task. Concurrent runs on one task are ambiguous.
Heartbeats, retries and responses alone produce no evidence. The Rust server computes all features.

Training used 3,043 additional feature rows from 246 sessions. Absence occupies 84% of their labelled time.
All imported training sessions share 0.1% of the training weight. This caps their contribution to the loss,
though their values still affect split points. Six imported calibration sessions helped compare weights.
The original simulator calibration set controls early stopping and probability calibration.
The opt-in `--sparse-bins` setting keeps missing values and zeros separate and uses up to 64 cuts to resolve
positive counts and durations. Existing training commands keep their defaults.

## Replay results

Mean absolute error in minutes, shown as person only / person plus delegated work. The control uses the candidate's
trainer settings and only the original synthetic data. The [packaging report](report.json) instead scores individual
rows from the seed 11 test builders.

| Replay | Shipped | Control | Candidate |
|---|---:|---:|---:|
| Selection, 24 days, seed 2000 | 17.7 / 51.5 | 17.8 / 51.0 | 17.5 / 50.9 |
| Reserved, 24 days, seed 3000 | 52.1 / 114.2 | 51.8 / 114.1 | 51.9 / 113.7 |
| Fresh, 192 days, seed 227193 | 51.4 / 101.9 | 51.1 / 101.8 | 51.1 / 101.8 |
| Adaption, 27 short sessions | 2.8 / 2.5 | 2.7 / 2.4 | 1.8 / 1.9 |

Selection F1 including delegation rose from 0.7991 to 0.8015, below the required gain of 0.005.
The control also reached 0.8015. On the fresh set the upload had no measurable effect on error at this precision.
On Adaption sessions, person-only precision rose from 30.3% to 43.9% while recall fell from 49.7% to 33.2%.
Including delegation, precision rose from 45.2% to 61.6% while recall fell from 55.6% to 35.9%.
Smaller total errors conceal missed work. The short-session and reserved sets were reviewed before reducing the
weight from 1% to 0.1%, so treat them as diagnostics. The 192 fresh days were generated after that choice.

Extra agent liveness events or removing human evidence must never increase credit. Across the 24 selection days,
the candidate failed zero of these lane checks and the shipped model failed four. Both failed two on the 24 reserved
days. Neither failed on the 27 imported sessions. Empty event variants count as zero.

## Reproduce

Use the original file (SHA-256 `b90e702c61b85963f900403da3d9f7c604a0119c09e0ac67d96b97aaf65fa203`).
From the repository root, set `input` to its path. The commands use Bash, jq and the release binaries.

```sh
set -e
work=$(mktemp -d)
cargo build --release --locked -p tandem-server -p tandem-research
r=target/release/tandem-research
python3 research/adaption.py "$input" "$work/import"
"$r" model synthetic "$work/base" --seed 11 --builders 120 --days 3
for data in base import; do
  target/release/tandem-server export-features "$work/$data" --out "$work/$data.jsonl"
done
sed '1s/synthetic-11-120x3/synthetic-11-120x3-adaption/' "$work/base.jsonl" > "$work/mixed.jsonl"
jq -c 'select(.split == "train")' "$work/import.jsonl" >> "$work/mixed.jsonl"
python3 research/train.py "$work/mixed.jsonl" --depth 5 --rate 0.14 --sparse-bins \
  --share adaption-train=0.001 --out "$work/tree.json" --parity "$work/parity.json"
"$r" model verify models/adaption-v1/bundle --trust models/adaption-v1/trust.json
"$r" model synthetic "$work/fresh" --seed 227193 --builders 240 --days 4
for model in synthetic-v1 adaption-v1; do
  for data in import fresh; do
    python3 research/evaluate.py "$work/$data" --bundle "models/$model/bundle" --trust "models/$model/trust.json"
  done
done
```

For a new experiment, follow the [packaging instructions](../../docs/model-pipeline.md#from-labelled-sessions-to-a-signed-bundle)
with a fresh research key. Only the public verification key is included here.
