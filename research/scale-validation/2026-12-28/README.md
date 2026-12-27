# Project evidence, upload outcomes and score freshness

**The large-project optimization matched the baseline ledger. The 10,000 and 15,000 sender workloads failed.** These are local synthetic results on 28 December 2026 Dubai time. No live policy, rate limit, database or recorder settings changed.

## Whole-engine replay

The baseline was commit `a937374`, the source immediately after beta.24. The projection in `ec03abc` groups findings and credited amounts by project for more than 12 projects. Smaller counts use contiguous scans and the same reason classifier. An entirely disputed ledger skips the span pass. This removes a scan of every span for each project on the large path. Expected projection cost is O(findings + spans + projects × log projects), with O(projects) scratch space. It preserves the reason order, the strict majority rule for weighted legacy credit, and the original set of project keys. No engine version bump or database migration is needed. Reverting the engine commit restores the previous calculation path.

The release-profile example constructs deterministic focus samples and 500 ms edits across projects, then adds contradictory event identities to selected projects. Each pair counts the same deliveries with strict-v5. Timings include the complete `compute` call, excluding fixture parsing and output serialization. The harness rejects any mismatch of SHA-256 over the entire serialized ledger, including the project evidence omitted from the engine's own digest. All 294 pairs in the two 6,000-event series matched. The 512 generated row-level cases separately compare weighted, unscoped, conflicting, irrelevant and out-of-set evidence against an independent scan. A checkpoint test replays a reversed suffix across 48 projects and requires byte-identical output. The existing stale-prefix and cross-cut rejection tests passed.

| Projects | Added contradictory deliveries | Baseline median ms | Candidate median ms | Median paired time change | Faster pairs of 42 |
|---:|---:|---:|---:|---:|---:|
| 1 | 0 | 12.935 | 13.061 | +0.6% | 20 |
| 8 | 0 | 9.392 | 9.427 | +1.5% | 15 |
| 64 | 0 | 10.297 | 10.341 | −1.1% | 24 |
| 256 | 0 | 11.363 | 10.616 | −6.9% | 34 |
| 512 | 0 | 12.649 | 11.064 | −13.6% | 37 |
| 256 | 128 | 10.797 | 10.885 | −2.9% | 30 |
| 512 | 512 | 10.878 | 10.898 | −0.3% | 22 |

The time change is the median of paired ratios minus one. The two absolute medians are separate summaries. The meaningful gains are concentrated at high project counts. Small-project timings and all-contradiction results vary between series. A common-case speedup is unestablished. Repeated runs on one shared machine sample runtime variation. Project frequencies are synthetic. The companion JSONL files preserve every pair in nanoseconds, the order seed, binary hashes and output identities.

A larger control in `paired-3.jsonl` used 24,000 base events, CPU 11, seed 60 and 11 pairs per case. All 77 pairs matched. Median paired runtime changed by −11.47% at 256 clean projects and −16.89% at 512. At one project it increased by 1.66% and at 512 disputed projects by 1.85%. The extra pass skips all span totals in the disputed case but does not remove grouping cost. Keep these negative controls when testing under less variable hardware.

To reproduce, compile `crates/engine/examples/project_evidence.rs` at both commits, copying this one example to the unmodified baseline source tree. Use `cargo build --release --locked -p tandem-engine --example project_evidence` and save each executable before the next build. Use the same CPU for both binaries in a series.

```sh
taskset -c 9 python3 research/scale-validation/project-evidence.py "$BASE" "$CANDIDATE" --pairs 21 --seed 24
taskset -c 11 python3 research/scale-validation/project-evidence.py "$BASE" "$CANDIDATE" --pairs 21 --seed 43
taskset -c 11 nice -n 10 python3 research/scale-validation/project-evidence.py "$BASE" "$CANDIDATE" --pairs 11 --seed 60 --events 24000
cargo test --locked -p tandem-engine --lib --test checkpoint
```

## Actual local HTTP server and PostgreSQL

The server stayed at `a937374` throughout so changes to the measuring instrument could be isolated from application changes. These are measurements of the current bottleneck. They do not measure server throughput gains from the separate pure-engine experiment. Each member has a single project. The process was a local release build from the source pin, separate from the published recorder tag. No production server was exercised.

We used Fedora Linux, rustc 1.99.1, the release profile, an i5-12400F with 12 logical CPUs and about 31 GiB shared RAM. The driver and server shared CPUs 0–3 at nice 8. PostgreSQL 17.12 on Alpine used a container on local disk capped at 2.5 CPUs and 1,536 MiB with 48 connections, 128 MiB shared buffers, 768 MiB max WAL, fsync, synchronous commit and full-page writes enabled. Other work shared the host. Neither the resource envelope nor the proxy is equivalent to Nest. No cost or production estimate follows.

The server had 12 DB connections, 2 workers, the example budget of 300 requests per second, and 500 synthetic members per forwarded address. The existing shared-upload switch was enabled except where marked off. We exercised authenticated recorder requests and signed-in project time probes. Offered density was 0.15 events/s per sender with staggered phases over 10-second cadences except the delayed run. 1,000-member runs had ten history rows per member. Larger runs had empty histories to bound disk use. Each stage used a fresh database on the same cluster. All stages except the natural-checkpoint control issued a checkpoint after seeding. The natural run left scheduling to PostgreSQL and does not prove a timed cycle occurred.

The four reported `base` runs used the original driver. The `fresh`, `ten` and `fifteen` runs used the occurrence-aware driver before adding per-second counters. The `series` and `delayed` runs used `40f7f45` with those counters. The first shared-on 500-member report could not be written because the temporary filesystem hit its quota. We moved the scratch space and retained the failed attempt in `runs.json`. The repeat is marked `base500on2`. Every report that could be written is included, with the temporary server path normalized. Synthetic UUIDs, credentials and sessions are ephemeral and intentionally regenerated. The timing schedule and event counts are deterministic.

ACK p95 below uses the full offered denominator. A dash means unbounded or unavailable. The original driver had no all-outcome percentile, so the table reports its ACK number only with complete coverage. The first four and the delayed control checked a historical five-second correction. Fresh probes checked five seconds on the first scheduled live edit, including its ten seconds waiting for upload. Probe age is the maximum among successful probes only. A refused request, wrong score or missing probe always fails. Queue depth counts due users only. Empty delay includes the statistics collection interval after the final HTTP outcome.

| Run | Gate | HTTP 202 / offered | HTTP 429 | Stored / planned events | ACK p95 ms | Exact probes | Probe age max ms | Due at end | Empty delay s |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| base20 | pass | 20 / 20 | 0 | 30 / 30 | 9.1 | 8 / 8 | — | 0 | — |
| base500off | fail | 499 / 1000 | 501 | 699 / 1500 | — | 3 / 8 | — | 0 | — |
| base500on2 | pass | 1000 / 1000 | 0 | 1500 / 1500 | 8.6 | 8 / 8 | — | 8 | — |
| base1000 | pass | 2000 / 2000 | 0 | 3000 / 3000 | 6.0 | 8 / 8 | — | 40 | — |
| fresh20 | pass | 20 / 20 | 0 | 30 / 30 | 8.9 | 8 / 8 | 13557.1 | 0 | 3.2 |
| fresh1000 | fail | 2000 / 2000 | 0 | 3000 / 3000 | 339.8 | 8 / 8 | 13557.2 | 249 | 4.2 |
| fresh1000b | pass | 2000 / 2000 | 0 | 3000 / 3000 | 6.5 | 8 / 8 | 13535.1 | 21 | 3.7 |
| fresh1000natural | fail | 1947 / 2000 | 53 | 2947 / 3000 | 1462.6 | 8 / 8 | 14759.5 | 2 | 3.2 |
| ten | fail | 11369 / 40000 | 28631 | 17061 / 60000 | — | 4 / 12 | 22553.7 | 4080 | 33.3 |
| fifteen | fail | 11999 / 60000 | 48001 | 17931 / 90000 | — | 3 / 12 | 19036.6 | 3889 | 30.3 |
| one-series | fail | 1923 / 2000 | 77 | 2923 / 3000 | 2083.1 | 12 / 12 | 15329.3 | 58 | 3.7 |
| ten-series | fail | 11791 / 40000 | 28209 | 17495 / 60000 | — | 1 / 12 | 14145.4 | 915 | 6.2 |
| fifteen-series | fail | 12106 / 60000 | 47894 | 18044 / 90000 | — | 5 / 12 | 32371.8 | 4729 | 29.9 |
| ten-delayed | fail | 9934 / 10000 | 66 | 59604 / 60000 | 101.7 | 12 / 12 | — | 1172 | 8.2 |

## Saturation and retries

The 500-member test reproduced 499/1,000 versus 1,000/1,000 uploads. This is an existing shared-address switch. The rate limit still charges process and credential budgets. Our repeated 1,000-member results ranged from passing to a 2,083 ms all-planned ACK p95. In `one-series`, 77 uploads were refused in the first ten seconds and none in the second ten seconds. The two fresh controls using the same settings differed substantially, so there is no repeatable 1,000-member capacity claim here. The 10k and 15k tests were bounded overload diagnostics against a fixed cap. Neither stage qualifies for deployment.

Below, each cell is **fully acknowledged / acknowledged within 250 ms** grouped by original due time. Each ten-second block offered exactly one request per sender. All requests in these two runs had an HTTP outcome. The other outcomes were 429s.

| Senders | 0–10 s | 10–20 s | 20–30 s | 30–40 s |
|---:|---:|---:|---:|---:|
| 10,000 | 3,090 / 2,884 | 2,938 / 2,938 | 2,830 / 2,353 | 2,933 / 2,678 |
| 15,000 | 3,175 / 2,345 | 2,963 / 1,404 | 2,978 / 2,440 | 2,990 / 2,990 |

- In `ten-series` and `fifteen-series`, 436 and 363 probe reads failed. At least one observed 15k answer exceeded 30 seconds from occurrence. The fast read percentile alone includes quickly refused requests. None of these rows shows passive projection speed. Server peak sampled RSS was about 38 and 50 MiB. Measured cluster WAL through reply collection was 91.0 and 68.4 MB. Lower WAL occurred with a different accepted mix. Compare server CPU, sampled queue age and all repeated measurements in the individual JSON reports before attributing an outlier.
- The first-attempt harness sends no retries. HTTP 429s leave work outstanding. Permanent loss at a recorder was not tested. If each refused batch were replayed unchanged after all arrivals stopped, with no new reads, no remaining burst and no further failures, even an ideal 300 requests/s gives 28,209 / 300 = 94.03 seconds and 47,894 / 300 = 159.65 seconds just to accept the outstanding requests. The server queue can empty while this separate client debt remains.
- Under continuing demand at ten-second cadence, a 300/s process can accept at most 300 of the 1,000 or 1,500 fresh batches each second in steady state. With immutable batches and no coalescing, pending work grows by at least 700 or 1,200 batches/s before sharing with reads. Retrying faster cannot close that deficit. Reserving 20% for reads leaves 240/s, requiring mean upload intervals of at least 41.67 or 62.5 seconds per sender to keep up, or a mean 6.25 or 9.375 events per accepted upload at 0.15 events/s per sender. Even ideal coalescing cannot guarantee a 30-second worst-case upload deadline for every continuously active member under those assumptions. The actual 40-second control had a 40,001 ms p95 from occurrence to ACK among fully accepted ordinary events. Delaying the whole fleet fails the freshness requirement.
- No queue, limiter, retry or deployment settings changed. Before a capacity decision, measure admissible traffic and costs at the actual ingress and database tiers. Under an approved budget, replay a recorder backlog with stable IDs, Retry-After and jitter, verify exactly-once recovery across forced disconnects, and mix independent cold/hot reads, claims, delayed imports and larger retained histories over several checkpoint cycles. Split driver and database resources. Measure sustained backlog endpoints and compare read-triggered catch-up with passive publication. Socket capacity, long-term retention cost, real-world behavior and recovered score parity after retries remain unverified.

## Reproduce the local stages

Use PostgreSQL 17.12 in a private loopback-only disposable cluster. The container image for this run was `postgres@sha256:526f86d93c6ea08fd3f1fe5605650cacc781b2c6013169a0ad8f42c7d3d84f32`. Supply a generated local password, keep the database URL outside source control and use the setup in [the runbook](../RUNBOOK.md). The per-run reports contain the settings, queue series and counters. The manifest `runs.json` records hashes, failures, and PostgreSQL deltas where available. Those whole-run database counters include fixture creation and teardown, unlike the narrower load-window WAL byte samples.

```sh
# Build and save the baseline release binaries at a937374.
cargo build -j3 --release --locked -p tandem-server -p tandem-loadtest
# Rebuild the instrumented driver at 40f7f45, keeping the saved server.
cargo build -j2 --release --locked -p tandem-loadtest
cargo test --locked -p tandem-loadtest
node --test research/scale-validation/check-load.test.mjs

: "${TANDEM_LOADTEST_DATABASE_URL:?private disposable instance required}"
: "${BASE_SERVER:?path to saved baseline server}"
export TANDEM_DB_CONNECTIONS=12 TANDEM_WORKERS=2
export TANDEM_SHARED_UPLOADS=true TANDEM_MAX_REQUESTS_PER_SECOND=300
run_stage() {
    out=$1
    shift
    taskset -c 0-3 nice -n 8 target/release/tandem-loadtest concurrent --bounded-local \
        --server-bin "$BASE_SERVER" --events-per-second 0.15 --peers-per-egress 500 \
        --credit-probes 12 --out "$out.json" "$@"
    node research/scale-validation/check-load.mjs "$out.json"
}
run_stage one-series --builders 1000 --seconds 20 --history-events 10 --fresh-credit-probes
# Each upper-bound diagnostic below is expected to fail the existing budget.
run_stage ten-series --builders 10000 --seconds 40 --history-events 0 --fresh-credit-probes
run_stage fifteen-series --builders 15000 --seconds 40 --history-events 0 --fresh-credit-probes
run_stage ten-delayed --builders 10000 --seconds 40 --history-events 0 --cadence-seconds 40
```

The driver extends local JSON only. No customer API, credential scope or production schema changed. A rollback can use the old driver. The updated gate still reads older reports and cannot infer occurrence or per-second observations that were never recorded.
