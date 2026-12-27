# Reproduce the authenticated ingest capacity check

Use a **disposable local PostgreSQL 17 cluster** and synthetic fixtures only. The driver starts its own real `tandem-server` on a random loopback port, creates a randomly named database, migrates it, generates unique device keys, and removes that database on normal completion. Do not pass production credentials, point at a forwarded production cluster, or run against another person's hardware. Only the test state is written; no existing account signs in. Use an otherwise idle host, without active builds, and note if the driver and database share its CPU.

## Define the workload before measuring

At a ten-second flush cadence and 10,000 *distinct people*, nominal means **1,000 batch requests/s and 1,500 events/s**. The headroom stage increases events to **2,250/s**, while preserving the same 10,000 people and **1,000 requests/s**. It is a 50% increase in event density, not 50% idle CPU, 15,000 users, or 10,000 open sockets. A separate test is needed for more clients, more frequent flushes, or persistent web connections. Per-user fractional credit is carried forward and spread across people; the offered schedule is smooth by design. Each client sends at most one request at a time: a slow preceding response can delay its next dispatch or leave it unsent. Offered requests/s is not measured on-the-wire throughput. Real traffic can be burstier.

## Local commands

From the repository root (use the same Rust compiler/profile and PostgreSQL settings on both sides):

```sh
cargo build --release --locked -p tandem-server -p tandem-loadtest
cargo test --locked -p tandem-loadtest bounded_tests
# Set TANDEM_LOADTEST_DATABASE_URL to your private test cluster, e.g.
# postgresql://bench@127.0.0.1:55443/postgres; a numeric loopback address is required.
: "${TANDEM_LOADTEST_DATABASE_URL:?use a fresh, local test cluster, never a live database}"
mkdir -p capacity-runs/local-check
run_case() {
    # case label, distinct users, load seconds, events per person per second, history rows per user
    TANDEM_WORKERS=8 TANDEM_MAX_REQUESTS_PER_SECOND=2000 \
      target/release/tandem-loadtest concurrent --bounded-local \
        --server-bin "${TANDEM_BENCH_SERVER:-target/release/tandem-server}" \
        --builders "$2" --seconds "$3" --cadence-seconds 10 \
        --events-per-second "$4" --history-events "$5" \
        --out "capacity-runs/local-check/$1.json"
}

# Run one stage at a time; inspect its results before progressing.
run_case smoke 20 20 0.15 0
node research/scale-validation/check-load.mjs capacity-runs/local-check/smoke.json
# Then, only after the previous stage passes:
# run_case one-k 1000 30 0.15 10
# run_case ten-k 10000 60 0.15 100
# run_case ten-k-density-150pct 10000 60 0.225 100
```

Set `TANDEM_BENCH_SERVER` to the *baseline* binary and rerun with new file names before measuring the candidate binary. Use the **same driver and settings for both**, alternate order and repeat on fresh databases. Keep the JSON, compiler version, profile, core/memory limits and PostgreSQL version. Record if CPU figures were unavailable. For limited resources, use 10 history rows for **both** 10k stages as a separate light-history experiment; do not compare it to the 100-row stage. An intentionally higher global request budget is a fixture setting, not a safe default tuning prescription; validate the shipped limits separately. A failed small gate is useful evidence and is not permission to scale the traffic up.

The offline gate exits with status 1 if these ingest checks fail. It is not a certificate of end-to-end capacity. A stage that clears it still needs inspection of the queue time series and repeated runs.

## How to read each JSON

- `requests_planned`, `scheduled_events` count the entire offered workload, even if tasks never send it. `distinct_senders` counts uploaders who attempted a request; `fully_acknowledged_senders` counts the members with the full expected accepted-event total. A seeded identity is **not** by itself a tested sender.
- `accounting_matches` requires planned, sent, fully accepted and database counts to agree per user; no unfinished driver tasks or missing requests. For these full-window stages additionally require **all** requested builders to participate, no refused/timed-out HTTP requests, and all responses to be HTTP 202. Bounded runs require `durable_ids_match`. After drain the driver compares the whole multiset of submitted member, device and event IDs against stored rows, so substitutions fail even at equal counts. The check does not establish power-loss durability or visible credit. A committed event whose HTTP acknowledgement timed out is ambiguous to the client, not necessarily a lost event.
- `ingest.p95_ms` measures dispatch to completed response. `scheduled_to_ack.p95_ms` additionally includes waiting for the scheduled client to run and generate its request, and is conditional on a fully accepted response. Read the sample count and `accounting_matches` first: there is no quiet exclusion of missed uploads. `scheduled_to_reply` also includes failed responses. For the reference stage the proposed normal-batch p95 gate is **250 ms**, including scheduled-to-ack.
- Queue age and eventual drain are separate from HTTP acceptance. The legacy `drain_seconds` stopwatch starts when polling begins, after collection of DB counters and a fixed statistics delay; it is not end-to-end from the last upload. A value under 30 seconds is a necessary check here, **not proof** of recovery within 30 seconds from last acknowledgement; a null value means no empty observation within the polling budget. Missing sampler observations or a growing/unresolved backlog mean **inconclusive or fail**, not zero. Queue age is **not** time until a user's revised hours become visible. Use the repository's separate API/read/stream workload to measure end-to-end visibility (30 s) and hot reads (300 ms), plus independent recovery, cost and socket tests, before making a whole-app support claim. `socket_connections_measured: null` is intentional: pooled HTTP workers do not prove established member connections.
- This is bounded: no new catch-up sends after the test window; at most 15,000 builders, 120 measured seconds, one million seeded historical events, 200,000 upload slots and 500,000 planned live events. Zero work cannot pass. History backfill has up to 120 seconds, post-load drain 60, and the total measurement window is capped. A timeout or report with partial evidence is not a capacity win.

See the existing [reference model and historical numbers](../../docs/capacity.md) and [acceptance plan](PLAN.md). Rate arithmetic and unit tests are not a measured server result.

## Separate storage, scheduling and publication

Use the same isolated cluster with fsync, full-page writes and synchronous commit enabled. Record the PostgreSQL checkpoint counters before and after each run. By default the driver forces a checkpoint after seeding. Repeat with `--natural-checkpoints` to leave checkpoint scheduling to PostgreSQL. Verify a timed checkpoint actually occurred before interpreting the result as a cycle. Preserve every run, including failed and incomplete attempts.

- At 1,000 builders and 40 seconds, hold the cadence at ten seconds and compare 0.15 and 0.225 events per second. Then compare 10 and 20 seconds at 0.15. The latter pair offers the same 6,000 events across 4,000 and 2,000 uploads. Changing the cadence changes visibility delay too. Use it only to diagnose commit costs.
- `driver_lag` measures scheduling through request preparation. `cluster_wal_bytes` covers all writers from the measured start through the last replies and collection of database counters, before final drain. Do not treat it as retained data size.
- Set `RUST_LOG=warn,tandem_upload_profile=debug,tandem_checkpoint_profile=debug` and a fresh `--server-log` path for per-batch microseconds. The device step includes the locking query, and the batch step includes validation and SQL. Compare with PostgreSQL lock waits and WAL sync counters. Run without debug logging for the capacity check.
- Add `--credit-probes 20` on a separate bounded run. Each selected member gets one isolated five-second edit in place of one ordinary event, at the original batch size and deadline. Synthetic sessions poll project time every 500 ms. Each must return exactly 5,000 ms with provisional false within 30 seconds of its scheduled upload. Every read must succeed and read p95 must stay within 300 ms. This samples the public time endpoint, including any on-read catch-up. It cannot certify other routes or passive worker progress.
- For a 10,000-event prefix with full replay comparison, run `cargo test --locked -p tandem-server --test checkpoints profile_checkpoint_history -- --ignored --nocapture` with DATABASE_URL pointing at the disposable cluster. Compare whole drain times with the same build profile. Each resume still reads the packed digests and serialized ledger. Historical identity rows are no longer needed when the guard is valid.

## Capacity budget

The example deployment allows 300 requests per second across routes. At the current cadence, 10,000 active recorders offer 1,000 uploads per second before dashboard reads and reconnects. A fixture configured above that limit cannot certify this deployment. Leave production limits intact.

Measure retained table, index and TOAST growth after representative activity and cleanup, divided by distinct retained events. Multiply measured bytes per event by active member-hours and 540 events per hour (810 in the dense case). At an illustrative 1,500 bytes per event this is 0.81 or 1.215 MB per active member-hour. Budget WAL, backups, full replay, vacuum and free space separately. Record peak WAL bytes per second and actual active member-hours before sizing a retention policy. A disk budget alone never authorizes deleting evidence.

## Compare upload and occurrence clocks

Use `--credit-probes 12 --fresh-credit-probes`. The first switch gives the number of monitored members. The second substitutes a five-second edit for the first scheduled event of each of those members, at its original occurrence, one cadence before the upload. This mode requires one or two events per cadence, at least five seconds apart, so no later fixture event can occupy the same interval. The probe queries that exact half-open interval and requires a non-provisional 5,000 ms. These are first uploads, not uniform samples of a long session. Without the flag, the original probes still isolate a correction from one hour ago.

- A synthetic occurrence is anchored to the scheduled slot even if the sender runs late. The driver's monotonic clock carries forward a single database time anchor. The ordinary event age distribution `occurrence_to_ack` covers fully accepted bounded batches and excludes the historical probe substitutions. It cannot establish completeness without checking its denominator, the original plan and the durable ID comparison.
- `occurrence_to_visible` is available only for fresh probes. It includes waiting for the cadence and the 500 ms read polling resolution. Both this maximum and the older scheduled-to-visible maximum must be within 30 seconds. An absent probe or read error fails the stage. The tracker does not learn time from this fixture.
- `scheduled_seconds[i]` records requests originally due in second `[i, i+1)`. `planned - outcomes` counts unobserved driver results. `outcomes - fully_acked` includes 429s, deadline failures and partial responses. Acknowledgements within 250 ms include driver delay. The rows attribute responses to the original due second, so they cannot be read as throughput by response second.
- `all_planned_ack_p95_ms` places every missing or failed ACK at positive infinity in the original request distribution. The JSON value is null if the 95th percentile is unbounded. This differs from `scheduled_to_ack`, which is conditional on a complete 202. Even one refused request fails the existing all-IDs gate.
- `last_reply_to_empty_seconds` includes the fixed statistics delay and measures through the first observed empty queue. It bounds recovery from the last HTTP outcome under the isolated workload. It cannot establish queue drain from accepted replies alone, since a timed-out server transaction may still finish later.
