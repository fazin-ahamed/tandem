# ADR 0001: Python for Phase 0 replay and labeling

## Status

Accepted for Phase 0 only.

## Decision

Use the Python standard library for deterministic baseline replay, fixture evaluation and the local label-export command. Use HTML, CSS and JavaScript without a framework for the local labeling interface.

## Why

Phase 0 compares changing upstream algorithms and needs a reviewable research tool, not a shipped collector. The current repository already tests Python replay code. Standard-library code avoids a runtime service, package install and supply-chain additions.

## Rejected alternative

Writing the Phase 0 tooling in Rust would match the preferred production daemon but add build and serialization work before the measurement contract is settled. This choice does not authorize a Python production daemon. Revisit the daemon language in a Phase 1 ADR.

## Consequences

Baseline behavior must be pinned to upstream commits and covered by boundary tests. Production credit code must be reimplemented or formally wrapped with differential tests before it can affect submitted hours.
