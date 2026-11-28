# ADR 0002: Call pinned Kairos credit_v9 directly

## Status

Accepted for Phase 0.

## Decision

Use a small Rust JSON runner with a Git dependency pinned to Kairos commit `088920197f5b08ea687ee98a5dc3925ca2a14b36`. It calls `kairos_core::credit::credit_v9` and serializes the returned spans.

## Why

`credit_v9` combines focus, presence, prompt and reply budgets, editor evidence, pauses and bounded bridges. A Python translation would create a second algorithm to debug and could silently diverge. Direct execution makes the baseline identical to the reviewed source and gives differential tests a fixed target.

## Rejected alternatives

A hand translation was rejected because exact behavior matters more than a single-language research tool. Vendoring the full Kairos workspace was rejected because the pinned Git dependency already identifies immutable source without duplicating it in this repository. A live Kairos server was rejected because replay must not depend on accounts, a database, wall-clock state or network requests.

## Consequences

The first build needs Rust and network access to fetch immutable dependencies. The built runner needs neither. Reports must name the Kairos commit. Updating the baseline requires a new pin, source review and report, never an unnoticed dependency update.
