# Tandem validation · 27 December 2026

The local changes start at `87f7a62`. The public recorder feed still points at beta.22. No production data, release channel, installed recorder or scoring policy was changed in this exercise. The engine version is 1.5.1 because separating run issuers can affect replay. Compare the resulting ledgers before any rollout. Never rewrite a frozen measurement.

## What the checks cover

| Audit passes | Implemented and exercised locally | Still needs evidence |
| --- | --- | --- |
| 1–8, 41–43 | Scope runs and checks by issuer, device and known task. Keep ambiguous delegated ties independent of identifier order. Separate label windows from late evidence. Test local editor coverage, ordering, partial-credit bounds and unknown labels. | Blind comparison on independently labelled sessions. No accuracy or competitor ranking follows from synthetic data. |
| 9–16 | Timestamp adapter events before lookups. Keep machine-only child runs separate. Scope private T3 draft links by environment, selection and deliberate submission. Retry browser receipts briefly and show unconfirmed delivery. Tie manual reports to a recorded file change. | Installed host versions, real IME, dictation, remote and second-device workflows, crash recovery at every delivery boundary. A manual report cannot attest a running build. |
| 17–24 | Isolate shared upload reservations, preserve credential and process limits, reduce hidden tray refreshes and reconcile overlapping device activity. Measure first attempts, durable IDs, visible values and drain. | Sustained release-mode capacity, real disk and energy budgets, long histories, queue recovery, dashboards, socket and reconnect load. No speculative retention index or new persistent tray cache. |
| 25–32 | Freeze scoped direct support, separate sampling from findings, narrow requests to one grant, and bound two authorized allocations. Test refusal, revision and restart behavior. | Scoped support and time sampling are opt-in pilots. More than two allocations, an appeals workflow and blinded reviewer outcomes remain open. |
| 33–40, 44–45 | Preserve editor settings and backups. Bind setup to the approved device and its project activity. Retry failed reads. Explain weighted time, agent overlap and gaps at the selected revision. Test fixed example minutes, keyboard navigation, consent and API examples. | Native OS installer checks on Windows and macOS, assistive technology and independent comprehension tests. |
| 46–50 | Preserve failures, expose independent switches and separate measured results from predictions. | No successful 10k certification, participant study, fraud prevention rate or model promotion. |

See [capture coverage](harness-matrix.md), [recovery and file checks](recovery.md), [review permissions](requirement-review.md) and the [organizer guide](organizer-kit.md).

## Local service experiment

[Seven aggregate reports](../research/scale-validation/2026-12-27/) retain the complete load gate inputs. Local executable paths, database addresses, CPU model and kernel strings were removed. Use `node research/scale-validation/check-load.mjs REPORT.json` to evaluate each. A failure is expected for both 10k files and the switch-off control.

Linux debug builds, a separate local PostgreSQL 17 container, natural checkpoints, two workers, 12 database connections, three-second recount delay, 3,600-second full replay interval and 300 requests per second. This workstation also ran builds and tests. The harness used real HTTP with simulated client addresses. A healthy first response cannot establish the final credited value. Only the scheduled value probes check that.

| Run | HTTP 202 / planned | Stored / offered events | ACK p95 | Correct credit probes | Gate |
| --- | ---: | ---: | ---: | ---: | --- |
| 500, shared address, switch off | 499 / 1,000 | 699 / 1,500 | 18.64 ms¹ | 1 / 4 | Fail |
| 500, shared address, switch on | 1,000 / 1,000 | 1,500 / 1,500 | 181.19 ms | 4 / 4 | Pass |
| 500, distinct addresses, earlier candidate | 1,000 / 1,000 | 1,500 / 1,500 | 120.41 ms | 4 / 4 | Pass |
| 500, five addresses, earlier candidate | 1,000 / 1,000 | 1,500 / 1,500 | 21.42 ms | 4 / 4 | Pass |
| 500, shared address, earlier candidate | 1,000 / 1,000 | 1,500 / 1,500 | 8.45 ms | 4 / 4 | Pass |
| 10,000, empty history | 11,710 / 40,000 | 17,336 / 60,000 | 807.49 ms¹ | 3 / 12 | Fail |
| 10,000, empty history, +50% events | 10,963 / 40,000 | 24,527 / 90,000 | 4,818.69 ms¹ | 2 / 12 | Fail |

¹ ACK latency covers successful batches only. Every other response was HTTP 429. Failed runs did not verify the complete scheduled ID set. Accepted row counts reconciled by sender. The experiment does not demonstrate permanent loss or successful eventual retries.

The paired 500 runs used the same binary and workload settings, with fresh synthetic identities. Each lasted 20 seconds after loading 30 events per member. Every successful run verified all scheduled IDs. With sharing enabled, probe read p95 was 153.55 ms, the slowest correct visible value arrived in 4.26 seconds and the queue drained in 2.52 seconds. A separate integration test throttled one credential while another retried the same batch, and confirmed one durable row.

At 10k, a run with 10 prior events per member seeded 100,000 rows in 12 seconds and failed to drain within the 120-second preparation limit. The two empty-history diagnostics then ran for 40 seconds with 20 shared addresses. They recorded 277 and 244 probe errors and drained in 39.15 and 34.15 seconds. A ten-second upload cadence offers about 1,000 uploads/s before other traffic. The configured limit remains 300/s. Staging and 15k traffic require a separately approved environment.

### Reproduce the paired test

Use a disposable PostgreSQL instance on numeric loopback and set `TANDEM_LOADTEST_DATABASE_URL` to its admin database. The harness creates and removes test databases. Use a fresh output directory.

```sh
cargo build --locked -p tandem-server -p tandem-loadtest
export TANDEM_WORKERS=2 TANDEM_DB_CONNECTIONS=12 TANDEM_RECOUNT_SECONDS=3
export TANDEM_FULL_REPLAY_SECONDS=3600 TANDEM_MAX_REQUESTS_PER_SECOND=300
for mode in false true; do
  TANDEM_SHARED_UPLOADS="$mode" target/debug/tandem-loadtest concurrent \
    --bounded-local --natural-checkpoints --builders 500 --seconds 20 \
    --peers-per-egress 500 --history-events 30 --credit-probes 4 \
    --server-bin "$PWD/target/debug/tandem-server" --out "shared-$mode.json"
done
```

## Test record

- Rust workspace with disposable PostgreSQL passed 1,245 tests, with 15 ignored. The context shadow example passed 14 tests separately. The explicit beta.22 managed-plugin rehearsal passed for five released templates and preserved user edits and deletions.
- The dashboard passed type checks, 105 unit tests, a production build and 52 Chromium tests. The layout fixtures used 320, 390, 768 and 1,280 CSS pixels. The T3 fixture used trusted Chromium input and a simulated recorder.
- The SDK passed type checks, 92 unit tests and 15 real server contracts. Both API schemas were regenerated. Browser companion checks passed 48 tests and built Chrome and Firefox packages. VS Code and adapter fixtures passed 23 tests.
- The tray passed nine frontend tests, a build and the Linux Tauri custom-protocol test. The shell installer passed 18 local cases. The research suites passed 37 general, 20 paired-accounting and 16 scale-validation tests.

## Rollout and stop conditions

1. Rehearse migrations 0039 and 0040 on a restored copy. Keep the new nullable fields during rollback. Upgrade API readers before the dashboard. Confirm a pin still returns its original decision and sample after restart.
2. In isolated trials enable only one of `TANDEM_SHARED_UPLOADS=true` or `TANDEM_SCOPED_REVIEW_PILOT=true` at a time. Both default off. Unset the flag and restart to stop new use. Keep a reader that understands existing pilot pins. Roll back shared uploads for starvation, unintended admission or a durable ID discrepancy.
3. Validate recorder upgrades using clean and customized installs. Keep matching extension and T3 frontend versions. Test pause, lock, offline, remap and deletion. Restore the printed editor backup if needed. Use a disposable recorder state for downgrade testing.
4. Randomize baseline and candidate order with consenting participants. Sample both, neither and each tool alone. Label quiet reading versus away, dictation, task switches, concurrent agents and unobservable periods independently. Hold out people and scenario families. Report correct-project recovery, wrong-project seconds, false additions, missed time and unknown coverage separately.
5. Compare answer-only and narrow review with the existing flow on blinded, authorized cases. Measure correct decisions, false suspicion, abstentions, disclosure, refusals and time per correct decision. Stop for privacy leaks or harm to legitimate submissions. No release or scoring change follows automatically from these tests.
