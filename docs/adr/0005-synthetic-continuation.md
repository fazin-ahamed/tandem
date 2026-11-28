# ADR 0005: Synthetic continuation without a Phase 0 pass

## Status

Accepted by the human on 2026-11-26.

## Decision

Continue implementing Phases 1 through 5 with synthetic fixtures while Phase 0 remains unpassed and no D1 data is available.

## Why

The human explicitly selected this scope after being told that it overrides the earlier prohibition on starting later phases before Phase 0 passes. Mechanism implementation and correctness testing can proceed independently of population measurement.

## Rejected alternative

Waiting for D1 would preserve the original sequence but would not satisfy the new instruction to continue.

## Consequences

Every later-phase report must name its fixture count and say `synthetic`. No recovery, fraud-yield, calibration, audit-load, hardware-resource, capacity or cost number may be presented as a real-world guarantee. D1, legal, reviewer-access, weighted-project and physical-hardware decisions remain open release gates.
