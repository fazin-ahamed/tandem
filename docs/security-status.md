# Security and hardening status

## Scope

This record covers the synthetic continuation. Phase 0 is unpassed and no D1, physical low-spec or production deployment measurement exists. A green fixture suite is not a production security guarantee.

## Fixed during implementation

- Selective openings now require exact requested leaf identity. A same-count substitution regression passes in the rejection direction.
- Batch segment roots are derived from canonical windows rather than accepted as arbitrary client strings.
- Receipts bind account, device, sequence, previous receipt, algorithm and server key identity. Receipt signatures cover the computed receipt hash.
- Checkpoint hashing and signing use one canonical body type. Consistency verification is tied to the trusted checkpoint in the CLI.
- Verified credit requires server-derived collector provenance, a checkpoint, a valid device key, a human-origin family and artifact coupling. Self-asserted human or security flags cannot verify credit.
- Mixed-origin windows split before credit. Agent-only, contradictory, off-project and uncertain time remains visible and is not human verified.
- Heartbeat writes lock device state before insertion. Batch issuance locks the device row through signature, chain, cap, insert and head update.
- Reviewer access is assigned per audit and enforced on list, detail and decision queries. Owner declines remain unverified and are not called fraud.
- HTTP requests have body and schema limits. Service binding is loopback only behind an HTTPS reverse proxy. UI origins cannot contain header injection or insecure remote HTTP.
- Generated key files use owner-only permissions on Unix. Browser tokens remain in memory and are not persisted.
- Reviewer provisioning uses a separate administrator token and `POST /v1/admin/reviewers`; bootstrap callers cannot self-assign reviewer privileges.
- Checkpoint creation and verification require distinct parsed public keys for server and witness, not just different key IDs.
- Resolved audits reject late openings atomically. Opening and decision races cannot append evidence after resolution.
- Remote PostgreSQL uses a vendored TLS connector with `sslmode=require`, `verify-ca` or `verify-full`; only loopback development permits plaintext.

## Measured synthetic outcomes

- Evidence tests: 7 passing.
- Credit tests: 11 passing.
- Audit tests: 16 passing.
- Calibration tests: 10 passing.
- Smoothing tests: 6 passing.
- CLI tests: 3 passing.
- Real HTTP/Postgres integration: 1 passing end-to-end suite, including concurrent sequence submissions with exactly one success.
- Review model tests: 13 passing.
- Live review browser workflow: passing against the real API.
- Red-team package tests: 2 passing, with 100 scenarios per tier and zero verified fraud on the current generators.
- Static binary rebuilds: identical SHA-256 `a48118210ba84189d9d5b871f233f38ed3aeb2f901fb9a2506806bcb196a2fce`.

These are fixture and host results, not coverage or production-security rates.

## Independent review status

Two `security-reviewer` agent attempts failed with provider HTTP 400 before any code review. A general reviewer subsequently identified reviewer self-provisioning, witness-key independence, late openings and remote database TLS. All four findings were fixed and covered by tests. Manual review also found and fixed the selective-opening issue.

## Residual T3 and T4 risk

A root attacker can patch the daemon and fabricate coherent local signals. Device keys and attestations identify devices at most, not people. The remaining defense is server-held time, commitments, random openings, cross-signal cost, consented audits and revocation. Those mechanisms still cannot prove human authorship on a compromised machine.

Copied diffs, shared devices and correlated cadence are audit signals only. Templates, pair programming and shared environments can create false matches. No correlation alone revokes credit. Joint audits require both accounts' consent.

Static GNU builds have DNS/NSS caveats. Numeric-IP development and the 14-day offline path do not need a resolver, but production hostname resolution needs a documented glibc strategy or a musl build.

## Release blockers

- No consented D1 cohort or honest recovery result.
- No real fraud-yield or attacker-effort measurement.
- No physical 4 GB dual-core battery, CPU or offline-duration test.
- No production load test at the cost-model workload.
- No public bypass bounty or independent daemon security audit.
- Windows and macOS packages and OS-specific input collectors are not shipped.
- Weighted-projects formula, legal review for minors, reviewer-label access and product-name clearance remain open.
