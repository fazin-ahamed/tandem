# Scoped review and full allocations

## Window continuity

The pilot checks whether an existing direct credit has contemporaneous support.
A fresh grant with `evidence:continuity` allows up to 60 seconds of context before the left bound.
Web sessions, pre-existing grants and ordinary pilot use start at the bound. Grant access is checked
and locked in the pin transaction. The threshold answer still needs separate owner approval.
Only the supported credited milliseconds are frozen. No timeline, new hour or exception to a policy is created.

The state machine reads one device at a time up to the pinned ledger cutoff. A native device-key
observation on a bound project requires the same observer, boot, adapter version, surface, session and
task, increasing sequence and timestamps, and agreement within 1 ms when monotonic times exist.
Focus supplies zero duration. VS Code records editor focus with unknown actor and basis, which can
only serve as state. Human activity requires observed interaction. Focus expires after 60 seconds.
A source, project or presence break, ambiguous order, expired state, failed provenance or clock mismatch
interrupts the chain. An interruption on another device does not cancel this one. Other project activity
can interrupt a device without disclosing its identity. The clipped union, less excluded intervals,
is intersected with existing weighted direct credit. Missing signals remain uncertain. This check
cannot establish physical attention, detect an unreported suspension or authenticate a user's intent.

No schema or policy change is required. Leave `TANDEM_SCOPED_REVIEW_PILOT` off for ordinary behavior.
Turning it off stops new pilot computations and new continuity authorizations. Already frozen pins are
immutable. Use normal expiry and revocation controls. No production flags or grants were changed here.

## Local reproduction

The supplied `fraud/window_probe.py` (SHA-256
`5373de9814fa059edf57f932e6c6610ceec346fedb5166f7eb693ecd4efc19b1`) ran against the attested
`nest-20261227-a937374c` release and a local candidate build using fresh PostgreSQL 17.12 databases
on loopback. The extra grant run added only the new scope and changed the two expected answers.
The question required 1,000 ms. E means established and U means unresolved.

| Synthetic case | Official ms in every run | Release default | Candidate default | Release pilot | Candidate pilot | Candidate pilot with scope |
|---|---:|---|---|---|---|---|
| Focus 1 ms before | 10000 | E | E | U | U | E |
| Focus 1 ms after | 10000 | E | E | E | E | E |
| Edit straddles start | 5000 | E | E | U | U | E |
| Inside focus | 10000 | E | E | E | E | E |
| Inside plus old unrelated run | 10000 | U | U | E | E | E |
| No focus | 10000 | U | U | U | U | U |
| Only 36-hour-old focus | 10000 | E | E | U | U | U |

The ordinary path still has its existing stale-focus and old-run behavior. The grant applies only to
new pilot pins. The Rust regression also compares 10,000 generated split-window queries against
an independent per-tick oracle (seed 27191). These synthetic checks measure boundary handling only.

## Joint decisions

Each exact full pin constrains the difference of cumulative credited milliseconds at two sorted endpoints.
Neighboring differences are nonnegative and bounded by elapsed time. Shortest paths detect infeasibility.
The dual of maximizing the uncovered sum sends one unit from each uncovered start to an end.
Matching with shortest path costs is exact by integral network flow. Reverse the endpoints for the
minimum. At most ten windows bound the cost. One and two windows use direct formulas.
Only the threshold result leaves the SDK. The program must know the complete prior set.

Node 22.23.1, Python 3.14.10, one shared-host run of the SDK arithmetic alone.
The comparator conservatively combines independent pair bounds. Neither method made an incorrect
determinate decision against the generated clocks.

| Synthetic workload | Joint established / short / unresolved | Pair established / short / unresolved | Joint median / p95 µs |
|---|---|---|---|
| Overlap, 4,000 | 444 / 3411 / 145 | 302 / 3239 / 459 | 12.38 / 29.33 |
| Positive disjoint allocations, 2,929 qualifying of 3,000 attempts | 350 / 2293 / 286 | 343 / 1886 / 700 | 11.51 / 30.66 |

Most additional disjoint decisions were shortfalls. There is no field accuracy, fraud rate, end-to-end
latency or reviewer burden estimate here. The SDK tests enumerate 16,000 three-window worlds
(9,330 observed tuples) and 331,776 two-window worlds, including impossible combinations.
The PostgreSQL example tests racing full holds, replay, conflicts, rollback and revocation.
Program-side holds serialize locally. Remote authorization and program approval remain independent.

Run against a disposable PostgreSQL service with a role allowed to create test databases.

```sh
cargo test --locked -p tandem-server --lib time::continuity
DATABASE_URL="$TEST_PG" cargo test --locked -p tandem-server --test evidence_requests --test access_log
pnpm --dir sdk/typescript test
pnpm --dir sdk/typescript build
python3 research/reviewer-gauntlet/joint.py
TANDEM_TEST_DATABASE_URL="$TEST_PG" pnpm --dir sdk/typescript test:contract
```
