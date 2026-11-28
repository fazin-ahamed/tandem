# ADR 0003: Blind label sidecars and a two-sided baseline gate

## Status

Accepted for Phase 0.

## Decision

Annotators work independently with local recordings and deterministic one-minute windows. The labeling route hides baseline totals, Kairos output, evidence states and the other annotator. Each person exports a label-only sidecar with one annotation. The evaluator merges exactly two sidecars whose session metadata matches.

Measure honest recovery and false credit separately. Both annotators must agree on `engaged` for ground-truth engagement and on `not_engaged` for known non-engagement. Disagreements and `unseen` windows are excluded from both denominators. Agreement marginals use seconds, not window counts.

Phase 0 requires an executable cohort gate for consent, deletion, blinding, complete labels, agreement, session duration, participant count, platform and accessibility coverage, and confidence intervals. Synthetic data can run correctness checks but can never pass.

## Why

A full-session export makes the other annotator's labels visible and mixes observations with labels. Recovery alone can reward a baseline that credits everything. An attested, executable gate prevents a small or synthetic fixture from being reported as a D1 result.

## Rejected alternatives

Full-session exports were rejected because they break blinding and duplicate observations. Recall-only evaluation was rejected because it has no overcrediting penalty. Unweighted Cohen's kappa was rejected because unequal windows would distort agreement. A human-only checklist was rejected because its conditions cannot be reproduced in CI.

## Consequences

Two sidecars and an annotation-free base session are required for the preferred manifest path. Participants must review every window before export, including explicit `unseen` choices. The initial cohort thresholds remain protocol choices and need human confirmation before recruitment. Real recovery and fraud-resistance claims remain unavailable until consented D1 data exists.
