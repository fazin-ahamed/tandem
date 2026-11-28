# Phase 0 baseline report

Status: **not passed**. D1 and release gates remain open.

Dataset: 1 sessions, 1 participants, 0 consented D1 sessions.

The available data is synthetic or mixed. Values below are correctness checks only. They are not honest-recovery estimates and cannot confirm or correct the one-third claim.

Recovery is matched credited seconds divided by consensused engaged seconds. False credit is credited seconds on known non-engaged windows divided by all credited seconds on known labels. Disagreements and unseen windows are excluded from both denominators.

| Comparison | Median recovery | Median 95% interval | p10 recovery | p10 95% interval |
|---|---:|---:|---:|---:|
| hackatime | 0.418 | [0.418, 0.418] | 0.418 | [0.418, 0.418] |
| kairos | 1.000 | [1.000, 1.000] | 1.000 | [1.000, 1.000] |
| paired Kairos minus Hackatime | +0.582 | [0.582, 0.582] | +0.582 | [0.582, 0.582] |

| Method | Median false credit | Median 95% interval | p10 false credit | Participants measured |
|---|---:|---:|---:|---:|
| hackatime | 0.000 | [0.000, 0.000] | 0.000 | 1 |
| kairos | 0.000 | [0.000, 0.000] | 0.000 | 1 |

Intervals are deterministic participant-bootstrap percentile intervals. Small samples and synthetic fixtures do not support population claims.

One-third deflation verdict: `unresolved_without_consented_d1`. The estimand is one minus per-participant Hackatime recovery; consistency uses whether the median recovery interval contains 2/3.

## Exit review

- linux needs 4 participants, found 1.
- macos needs 4 participants, found 0.
- needs 4 accessibility participants, found 0.
- needs 4 low-spec participants, found 0.
- needs at least 20 participants, found 1.
- needs at least 40 sessions, found 1.
- needs novice and expert participants.
- needs three harness classes including no agent.
- synthetic or mixed data cannot pass Phase 0.
- synthetic-session: Cohen's kappa is undefined.
- synthetic-session: missing governance attestation consent_confirmed.
- synthetic-session: missing governance attestation independent_annotations.
- synthetic-session: missing governance attestation labeling_blinded.
- synthetic-session: missing governance attestation recordings_deleted.
- synthetic-session: missing harness stratum.
- synthetic-session: missing novice or expert skill stratum.
- synthetic-session: session is shorter than 7200 seconds.
- windows needs 4 participants, found 0.

## Reproduce

```sh
cargo build --release --manifest-path phase0/kairos-replay/Cargo.toml
python -m phase0.evaluate data/manifest.json --bootstrap 5000 --allow-synthetic
```

Source pins: [pinned upstream behavior](source-pins.md). Human decisions: [open questions](open-questions.md).
