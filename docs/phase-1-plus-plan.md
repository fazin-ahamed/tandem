# Ply synthetic continuation plan

## Scope

The human explicitly authorized later-phase implementation with synthetic fixtures on 2026-11-26. Phase 0 remains unpassed. This authorization permits mechanism implementation and synthetic correctness tests, not population claims, production security claims, or claims that D1 exit criteria passed.

## Contracts

1. Build a schema-locked Rust evidence library and CLI. Acceptance: `cargo test --manifest-path ply/Cargo.toml` passes and `ply explain-upload` emits only declared C0, C1 and C2 fields.
2. Implement device keys, signed hash-chained batches, server receipts, nonces, offline brackets, commit receipts and transparency proofs. Acceptance: tampering, replay, reordering, bad signatures and excessive offline claims fail; `ply verify` detects a changed historical batch.
3. Implement deterministic credit, origin tagging, I1 through I10, bounded bridges and per-window receipts. Acceptance: identical inputs produce byte-identical JSON; T0 and T1 synthetic verified yield is at most 1 percent, with the generator and sample size published.
4. Implement struggle features, S1 through S5 labels, a small native boosted-stump model, HSMM smoothing, Mondrian conformal risk control, abstention and active learning. Acceptance: synthetic coverage, empty-selection, per-stratum, ablation and fairness reports are reproducible; T2 synthetic results are labeled non-generalizing.
5. Implement commit-and-open audits, trust policy, comprehension receipts, collusion screening and reviewer controls. Acceptance: valid openings verify, changed leaves and declined openings are recorded, fabricated logs fail at the measured synthetic rate, and no correlation alone revokes credit.
6. Implement the centralized Postgres receipt service and reviewer UI paths without changing legacy Tangle routes. Acceptance: account, device, WakaTime-claim, batch, commit-receipt, stats, transparency and audit endpoints pass integration tests against a disposable database; the UI uses real local responses.
7. Run red-team tiers T0 through T4, resource microbenchmarks and a cost model. Acceptance: every generator runs in CI, outputs include effort budgets and synthetic sample sizes, T3 limits remain explicit, and no $500 or low-spec claim is made without a physical measurement.
8. Run focused Rust, Python, Node, service and browser checks, Hallmark sweeps and an independent security review. Acceptance: all observed checks pass or the exact remaining defects are recorded.

## Evidence policy

Synthetic metrics answer whether the implementation behaves as specified on its fixtures. They do not estimate honest recovery, real-world fraud yield, calibration coverage, audit load, hardware resource use, production capacity or the one-third deflation claim. D1 and physical low-spec measurements remain external release gates.

## Completed evidence

- Evidence, credit, audit, calibration, smoothing, CLI, service and red-team checks: 57 passing tests across the Rust packages, including real HTTP/Postgres integration and concurrent sequence handling.
- Model and review-model checks: 29 passing tests. Live session and review browser workflows pass against the real service.
- Hallmark static and rendered app checks: 0 FAIL and 0 REFLEX. One recorded video-poster waiver for the local recording flow.
- Red-team generators: 100 scenarios per tier with zero verified fraud on these fixtures and full honest-control credit. Results remain generator-specific.
- Resource microbenchmark: credit-only p50 166 microseconds and p95 180 microseconds per 100-window batch, peak RSS 3,448,832 bytes, checksum 600,000 seconds. No low-spec or idle-daemon claim.
- Static container: key generation works as an unprivileged user with a labeled writable mount. Two final builds produced identical binary SHA-256 `a48118210ba84189d9d5b871f233f38ed3aeb2f901fb9a2506806bcb196a2fce`.
- Independent general review found reviewer self-provisioning, witness-key identity, late-opening and remote-TLS defects. All were fixed and covered by tests. Two earlier specialist attempts failed at provider level before review.
- Remaining release gates are listed in `release-checklist.md`: D1, physical hardware, real attacker effort, production load, public bypass bounty, OS collectors and legal/product decisions.
