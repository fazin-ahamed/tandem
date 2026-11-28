# Synthetic evaluation protocol

## Status

This protocol governs the authorized synthetic continuation. It does not replace D1, D2 reviewer labels, physical-device measurements or a public bypass bounty. Phase 0 remains unpassed.

## Data labels

- `synthetic`: generated with a recorded seed and version. Useful for correctness and regression tests only.
- `consented_d1`: consented lab sessions with two blind annotations and governance attestations. None are available.
- `reviewer_d2`: Hack Club labels with documented consent and retention. Access is unknown.
- `physical`: measurements on a named physical machine, OS and power state. None are available for Ply.

No report may convert one class into another.

## Red-team harness

`ply-redteam` runs deterministic generators against the same public credit and verification APIs as the CLI. Each scenario records seed, tier, claimed seconds, verified fraudulent seconds, detected seconds, audit-selected seconds and attacker effort minutes. Fraud yield is fraudulent verified hours divided by attacker effort hours. Detection latency is measured from the first forged window, not process runtime.

| Tier | Generators | Initial effort budget per scenario |
| --- | --- | --- |
| T0 | Software and HID-shaped jigglers, held keys, open editor, curl heartbeats, foreground video | 5 attacker-minutes |
| T1 | Generated and time-shifted heartbeat replay, synthetic input, backdated and rewritten git, fake test runners | 30 attacker-minutes |
| T2 | Agent typing, test and commit loops, relabeled supervision, scheduled headless runs | 90 attacker-minutes |
| T3 | Detector-aware coherent fabrication, patched daemon claims, forged device evidence, second-device input | 240 attacker-minutes |
| T4 | Account farms, copied diffs, boilerplate, shared devices and hour-trading cadence | 180 attacker-minutes |

These are protocol budgets, not measured attacker effort. A scenario without a real effort measurement must say so.

## Targets under test

- T0 and T1 verified yield at most 1 percent.
- T2 verified yield at most 5 percent, with at least 90 percent of the remainder audit-selected within one cycle.
- T3 fraud cost at least 0.7 times honest effort for the same claimed hours. A synthetic proxy cannot establish the real bound.
- Honest recovery targets remain unevaluated until D1.
- Every signal-family ablation must be reported. No single family may be the only security control.
- Slow typing, non-native keyboards, voice, switch, one-handed input and low-spec strata need separate recovery and false-credit results.

## Statistics

Report numerator and denominator beside every rate. Use participant-bootstrap percentile intervals for per-user recovery and paired differences. Use Wilson intervals for independent binomial scenario rates, or a cluster bootstrap when scenarios share a generator or participant. Small synthetic suites get exact counts, not population language. Empty selections are reported and are not counted as calibration passes.

Calibration uses per-stratum one-sided Clopper-Pearson upper bounds at delta 0.05. Selection is allowed only when the upper bound is at most alpha 0.03. Report the uncalibrated control, empty-selection rate and every stratum. Mondrian strata with insufficient calibration labels abstain.

## Audit load

Record reviewer seconds from actual timestamps when a human reviewer becomes available. Synthetic timing measures code execution only and cannot support the five-reviewer-minute target. Declines, mismatches and missing openings are distinct outcomes.

## Resources

Measure daemon CPU and RSS on a named host with a scaled-down fixture first. A physical 4 GB dual-core laptop remains required for the release target. Offline duration, battery drain, daily upload bytes and server throughput need separate reports. Microbenchmarks never become low-spec or capacity claims.
