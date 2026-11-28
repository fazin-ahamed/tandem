# Ply Phase 0 plan

Scope note: ADR 0005 later authorized synthetic implementation of later-phase mechanisms. That authorization does not pass this Phase 0 measurement gate or permit population claims.

## Objective

Measure how much honestly engaged work the Hackatime two-minute rule and Kairos `credit_v9` recover on identical, consented sessions. Confirm or correct the claim that heartbeat tracking loses roughly one third of real work. Do not begin evidence-spine or credit-model implementation before the Phase 0 exit gate passes.

## Current constraints

The repository has pinned baseline code and one synthetic session. It has no consented D1 recordings or labels. The browser tests also reference a missing `web/model.js`. Synthetic results can establish replay correctness, never honest recovery.

## Execution checklist

1. Pin primary sources. Record repository commits and exact paths for archived Hackatime, WakaTime CLI and Kairos. Acceptance: `docs/source-pins.md` names the observed behavior and `cargo test --manifest-path phase0/kairos-replay/Cargo.toml` passes.
2. Correct replay and evaluation contracts. Cover threshold equality, duplicates, ordering, subsecond timestamps, two-annotator consensus, per-participant pooling, false credit on known non-engaged windows and deterministic intervals. Acceptance: `python -m unittest phase0.test_baselines phase0.test_evaluate -v` passes. The initial run showed two incorrect fixture expectations: 121 accepted Hackatime seconds and 120 excluded annotation seconds.
3. Build the local browser model and blind D1 labeler. Import schema-locked session JSON, reject private content fields, play a local recording without uploading it, collect complete one-minute engaged and struggle labels, and export a label-only sidecar. Hide baseline totals, Kairos output, evidence states and other annotations until both independent exports are locked. Disagreements and unseen windows leave both recovery and false-credit denominators. Acceptance: `node --test web/test_model.cjs` passes and a browser test completes synthetic import, two independent annotation passes and export.
4. Build the Signal session screen. Simple view shows tracked, engaged, verified, unseen, agent time, the braid and crux notes. Advanced view is a Preferences checkbox and adds receipts, invariant flags, evidence families, model version, audit history and working local replay and verification. Acceptance: keyboard browser checks cover both views, disagreement creates a local audit request, and no control claims a server result.
5. Document attacks and limits. Map T0 through T4 attacks to signals, countermeasures and residual risk. State that client-side evidence cannot make a user-controlled machine unfakeable. Acceptance: `docs/threat-model.md` covers every tier and the honest recovery, fraud-yield and audit limitations remain explicit.
6. Measure only real labels. Compute per-session recovery, false credit on known non-engaged windows, median and p10 across users, paired method differences and participant-bootstrap 95 percent confidence intervals. Keep synthetic fixtures out of real reports. Make the gate executable for provenance, complete blind labels, agreement, consent and deletion attestations, session duration, participant count and cohort coverage. Acceptance: the evaluation CLI rejects the current manifest without `--allow-synthetic`, writes a clearly synthetic correctness report with that flag, and gate fixtures prove synthetic or incomplete data cannot pass.
7. Verify the actual interface. Run focused model and replay tests, then Hallmark app-scope render checks at desktop and phone sizes. Acceptance: no open Floor or Reflex findings, all interactive controls have keyboard focus, no horizontal page overflow, and review findings are resolved or recorded.

## Data contract

Each session contains a schema version, synthetic or consented provenance, participant and device strata, heartbeat observations, Kairos observations and ground-truth annotation windows. Labels contain no key identity, typed text, source code, prompts, responses, screenshots, clipboard, window titles or URLs. Screen recordings used for annotation remain local and are deleted after both annotations are exported.

## Exit gate

Phase 0 passes only with a reproducible table comparing both baselines on D1 ground truth, false-credit measurements, 95 percent confidence intervals, and an explicit verdict on the one-third claim. The target dataset is at least 40 consented sessions of two hours or more from at least 20 independent participants. Cover Windows, macOS and Linux with at least four participants each, at least four low-spec participants, at least four accessibility participants, three harness classes including no agent, and novice and expert strata. Two blind annotators label identical complete windows. Target at least 0.80 observed agreement and 0.60 Cohen's kappa per cohort; disagreements and unseen windows are reported and excluded from both credit-error denominators. Source recordings require consent and deletion attestations.

The deflation estimand is one minus per-participant Hackatime honest recovery. The one-third claim is consistent when the participant-bootstrap 95 percent interval for median recovery contains 2/3, and inconsistent otherwise. A consistent result is not proof of the exact loss rate. If D1 is unavailable, the report stays open and later phases remain gated. These initial cohort thresholds are protocol choices, not measured results, and need human confirmation before recruitment.

## Delivery

Deliver pinned source notes, tested baselines, a local labeler, the Signal session prototype, threat model, evaluation CLI and a short report separating measured results from missing human decisions.

## Evidence

- Step 1 complete: `cargo test --manifest-path phase0/kairos-replay/Cargo.toml` passed 3 tests after correcting the runner error trait bounds. Source pins name all three upstream revisions.
- Step 2 complete: `python -m unittest phase0.test_baselines phase0.test_evaluate -v` passed 24 tests after adding false-credit, duration-weighted agreement, sidecar and gate coverage. The two incorrect fixture expectations were corrected before implementation.
- Step 3 complete: the local model passed 16 Node tests. The browser test completed two independent 12-window exports and verified label-only downloads.
- Step 4 complete: Simple and Advanced Signal views render from imported receipts. Keyboard preferences, replay, verification, local audit requests, empty/error recovery and five viewport widths passed in the real browser.
- Step 5 complete: `docs/threat-model.md` covers every tier, exact F1 through F10 definitions, privacy classes, invariants and residual risk. No security metric is claimed.
- Step 6 complete for available data: `python -m phase0.evaluate data/manifest.json --allow-synthetic --bootstrap 5000 --output docs/phase-0-report.md` produced Hackatime recovery 0.418 and Kairos recovery 1.000 on the synthetic fixture. These are correctness checks only. Phase 0 remains open with zero consented D1 sessions.
- Step 7 complete: 24 Python tests, 6 Rust tests, 16 model tests and the full browser workflow passed. Static Hallmark and served render checks are clean. Fresh-context finish review returned `fix` with three non-blocking findings; mobile scroll guidance, the clipped final timestamp and repeated contradiction copy were fixed and recaptured. All three are resolved.
- Independent plan critique: require false-credit measurement, blind annotations, an executable cohort gate, richer Kairos boundaries and a runnable browser flow. The Signal Advanced session is prototype UI only, not evidence-spine implementation. Kairos replay now has 6 passing tests, including the exact 180-second bridge and pause boundaries.
