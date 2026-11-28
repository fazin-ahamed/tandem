# ADR 0004: Rust for the Ply evidence engine

## Status

Accepted for the synthetic continuation.

## Decision

Implement the production-shaped evidence library and CLI in Rust under `ply/`. Keep Phase 0 research replay in Python and the prototype browser interface in vanilla JavaScript. Do not alter the legacy Tangle recorder or server routes.

## Why

The brief prefers a single static binary per operating system with no runtime dependency. Rust provides deterministic integer arithmetic, schema-checked serialization and straightforward static packaging. A shared library lets the CLI, service integration and red-team harness exercise the same credit function.

## Rejected alternatives

Python would reuse Phase 0 tooling and the existing Tangle packager, but would make the production-shaped credit engine depend on bundled interpreter behavior and would weaken the single-static-binary goal. Browser JavaScript is retained only for interface and local research workflows, not as the security engine.

## Consequences

All credit inputs use integer seconds and integer counts. Floating-point model outputs are serialized explicitly and compared exactly by replay tests. The first build fetches pinned crates; release builds must be reproducible and offline after dependencies are fetched. D1 and physical-platform validation remain external gates.
