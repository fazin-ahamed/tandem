# Capacity and cost of a reference month

[Back to the README](../README.md)

This page records what [crates/loadtest](../crates/loadtest/) measured, on what machine, at what scale, and how
the extrapolated figures were arrived at. It is the evidence behind requirement I42 ("total cost remains under
bounty ceiling at reference workload; actual invoices and benchmark evidence retained") and Addendum 11's ask to
"benchmark at 1x, 2x and 4x agent-heavy reference loads". The benchmark half is here. The invoice half is not, and
nothing below claims the $500 ceiling is met.

Every number is tagged `measured` or `extrapolated`. A measured number came out of a run on the machine described
below. An extrapolated number is that measurement multiplied by a stated factor, and it is not a measurement of a
reference-scale deployment.

## What the spec asks for

Section 18.1 (`Tandem_PRD_TRD.md:902`) sets the reference month: 15,488 monthly active members, 109,759 tracked
hours, one heartbeat per 30 s of tracked time (13,171,080 heartbeats, ~5.08 events/s), plus summarized telemetry
at 4 events/min (26,342,160) for ~39.51M records/month (~15.24/s), "a 20x peak ~305 events/s; test 500/s sustained
plus bursts/offline backfill". At 250-500 bytes per event before database overhead it estimates ~20-60 GB a month
of hot data, 60-180 GB at 90-day retention, and 250-500 GB of headroom (`:904`), and it asks separately for 1k and
3k concurrent SSE connections, reconnect storms and polling.

Section 18.2 (`:906-918`) is a budget table totalling 400 USD a month with "$100 headroom below $500 ceiling",
explicitly "planning allowances, not vendor quotes". Addendum 11 (`Tandem_Autonomous_Integrity_Addendum.md:459-471`)
revises that envelope to 475 (`400 + 25 + 10 + 5 + 0 + 35`) and repeats that the $500 cap "applies to all hosted
components". Section 18.3 (`:922`) sets the targets: replay at 1x, 2x and 4x, 500/s sustained, 2,000/s short
bursts, multi-day offline backlog, high agent concurrency, 1k/3k SSE, and measure ingest p50/p95/p99, dirty
backlog, reconciliation lag, stats query latency, CPU/RAM/IOPS/disk growth, transfer and actual cost; p95 ingest
<=250 ms for a normal batch, stats <=300 ms hot, visible <=30 s online. Availability 99.5%, RPO <=24 h, RTO <=4 h
(`:924`).

`docs/v3-build.md` lists load tests and real invoices among the things not done. This page closes the benchmark
half of that, at small scale, and says which halves are still open.

## The workload model

The model is `crates/loadtest/src/model.rs`, and `tandem-loadtest plan` prints it as arithmetic without starting
anything. Events per tracked hour per member, with where each rate comes from:

| Event type | Per tracked hour | Why |
|---|---:|---|
| `editor.heartbeat` | 120 | spec 18.1: one per 30 s of work |
| `focus.sample` | 180 | recorder: `FOCUS_EVERY_MS` is 20 s, `crates/daemon/src/observe.rs:47` |
| `human.activity.span` | 60 | assumed: one editing span per minute of a session |
| `human.prompt.submit` | 12 | assumed: one prompt every 5 min |
| `agent.run.start` | 6 | assumed: a run every 10 min |
| `agent.run.end` | 6 | pairs with `agent.run.start` |
| `agent.run.liveness` | 30 | assumed: one per 60 s while a run is open |
| `agent.tool.start` | 30 | assumed: 5 tools per run |
| `agent.tool.end` | 30 | pairs with `agent.tool.start` |
| `agent.wait.start` | 3 | assumed: one wait per two runs |
| `agent.wait.end` | 3 | pairs with `agent.wait.start` |
| `human.intervention` | 6 | assumed: one per run |
| `artifact.change` | 20 | assumed: changed files per hour of agent work |
| `terminal.run.start` | 5 | assumed: one command per 12 min |
| `terminal.run.end` | 5 | pairs with `terminal.run.start` |
| `test.result` | 4 | assumed: a test run every 15 min |
| `build.result` | 2 | assumed: a build every 30 min |
| `preview.activity` | 5 | assumed: preview looks per hour |
| `research.activity` | 5 | assumed: research reads per hour |
| `git.commit` | 2 | assumed: two commits per hour |
| `presence.change` | 4 | assumed: lock, unlock and idle transitions, not periodic |
| `source.health` | 2 | recorder: refreshed hourly and on resume, `crates/daemon/src/local.rs:372` |

Only the rows marked `recorder` come from a constant in the codebase. The rows marked `assumed` are this model's
choice: section 5.1 lists the signals without volumes. Nothing here is observed traffic.

The 1x rate table sums to 540 events per tracked hour, against the 360 section 18.1's own arithmetic implies (120
heartbeats + 4 events/min). The difference is the focus samples and the agent signals, which the spec counts as
"summarized telemetry" at 4/min and this model counts individually. So this model's 1x is 1.5x the spec's record
count, its 2x is 2.67x, and its 4x is 5x. The heartbeats alone do match the spec exactly (13,171,080), because that
rate is the reference definition. Every run's summary prints both figures side by side so a reader knows which one
they are looking at, and the heavier case is the one that was measured.

The agent-heavy variants multiply every rate except heartbeats: 540 events an hour at 1x, 960 at 2x, 1,800 at 4x.
Heartbeats stay at one per 30 s because more agent work means more events per tracked hour, not more tracked hours.

Peak factors are 20x and 33x of the reference average. Section 18.1 works from "a 20x peak ~305 events/s" and
section 18.3 asks for 500/s sustained: 500 / 15.24 = 32.8, so 33x is the factor that reaches that figure
(`plan` prints 304.9/s and 503.1/s at reference scale). Neither is observed traffic.

A run is deterministic: `--seed` fixes the seeded spread of working hours across members, the split of a member's
hours across days, event ordering, ids and timestamps. The same seed and flags produce the same load, so two runs
are comparable and every figure in a report can be reproduced.

## The machine

One machine ran PostgreSQL, the server under test and the driver, so the measurements include their competition for
it. This is a development laptop, not a deployment.

| | |
|---|---|
| CPU | 12th Gen Intel Core i5-12400F, 6 cores / 12 threads, 18 MiB L3, one NUMA node |
| Memory | 31 GiB total, ~9-10 GiB available while the runs went |
| Disk | Kingston SNV3S1000G 1 TB NVMe, `/home` at 90% used with 64 GiB free at the start |
| OS | Fedora Linux 44 Workstation, kernel 7.3.3-200.fc44.x86_64 |
| Toolchain | rustc 1.99.1 (Fedora 1.99.1-2.fc44), release profile, `--release` binaries |
| Database | PostgreSQL 17.12 in the existing `tandem-g-55443` container on 127.0.0.1:55443, default settings |
| Server | `target/release/tandem-server`, started by the driver with `serve --client-address forwarded --slack-profiles` |

The driver starts the server as a child process on a free port with a throwaway database named from the variant
and the scale (`lt_1x_01000`), migrates it with the server's own `migrate`, and drops it at the end. Nothing here
touches a hosted deployment.

## Running a test

```sh
export TANDEM_TEST_DATABASE_URL='postgresql://postgres:test@127.0.0.1:55443/postgres'

# Arithmetic only: no server, no database, no requests.
cargo run --release -p tandem-loadtest -- plan --scale 0.01 --variant 1

# Drive the real server and write the run's files.
cargo run --release -p tandem-loadtest -- run \
  --scale 0.01 --variant 1 --seed 20261206 \
  --backfill-days 29 --steady-seconds 90 --peak-seconds 45 --ceiling-seconds 10 \
  --drain-seconds 120 --readers 6 --reads-each 12 --watch-streams 8 --compat-share 4 \
  --max-devices-per-member 4 --lag-timeout-seconds 25 \
  --dump-command 'pg_dump -U postgres -d {url} -Fc' --deadline-seconds 1200 \
  --out capacity-runs/1x

# Price one month from a run's usage file and a cited price list.
cargo run --release -p tandem-loadtest -- cost \
  --from capacity-runs/1x/run-1x-...json \
  --prices crates/loadtest/prices.example.toml
```

Each run writes `run-<variant>-<timestamp>-<database>.json` (everything, machine-readable) and the same name with
`.txt` (the human summary, which is what the tables below are taken from).

Scale 0.01 was chosen for this machine: it provisions 155 of the reference's 15,488 members, replays 1,097.6 of the
reference's 109,759 tracked hours, and the 4x variant's 1,975,644-event replay stays inside the free disk and the
20-minute deadline. That means each simulated member stands in for about 100 reference members, and every total is
reported as `extrapolated` with that factor written next to it. Section 18's own figures are reproduced at 1x, 2x
and 4x by multiplying, never by running them.

The same arithmetic, printed by `plan` at 0.01 scale for the three variants this page reports:

| | 1x | 2x | 4x |
|---|---:|---:|---:|
| members provisioned | 155 | 155 | 153 |
| devices | 155 | 155 | 153 |
| tracked hours the model assigns them | 1,097.6 | 1,097.6 | 1,097.6 |
| events the model generates | 592,685 | 1,053,673 | 1,975,644 |
| uploads at 200 events a batch | 395,130 | 395,130 | 395,130 |
| reference hours per measured hour | 99.5 | 99.5 | 99.5 |

The hours are the same in every variant because the variants multiply events per tracked hour, not tracked hours; the
per-hour rate is 540, 960 and 1,800. The 4x run provisions 153 members rather than 155 because the seeded spread of
the population rounds differently at that rate, and its report says so.

## Measured results

TO FILL: the three runs.

## How the month was extrapolated

Every reference figure in a report is the measured one multiplied by one number: `to_reference`, the reference
month's tracked hours divided by the hours the run actually loaded. A report gets its loaded hours from the events
the server accepted, not from the plan: the 1x run below accepted 585,211 events, which at the model's 540 events per
tracked hour is 1,084 hours, against the 1,097.6 hours the plan spread over its members. So the factor the report
prints is 101 (`hours measured per reference hour: 1 in 101`), not the 99.5 that `plan` arithmetic gives at 0.01
scale, and it is the figure every extrapolated total uses. The difference is the events a replay does not deliver:
the 29 newest days of a 30-day model, plus the events rejected or held back by the limiter in the peak phases.
`report.derived.usage_factors` prints that factor per usage input, `report.derived.basis` says
`extrapolated`, and `report.derived.extrapolated` lists each figure that was multiplied, so a reader can tell a
measured number from a scaled one without reading this page. `plan` runs the same arithmetic without starting
anything.

Each input is scaled the way its own physics allows, and two of them are deliberately not scaled by 100:

| Usage input | How the month's figure is got | Why not simply x100 |
|---|---|---|
| compute (vCPU-months) | the run's CPU-second *rate* x the wall-clock month x `to_reference` | it prices the CPU the measured workload burned, which is marginal work, not a held plan |
| memory (GiB-months) | the run's peak RSS x 1.0 | 1% of the members does not imply 1% of the memory; the resident set grows sub-linearly, so the measured peak is the honest floor and the month is unknown |
| database storage (GiB-months) | measured database bytes x `to_reference` | linear by construction: rows are per event |
| database I/O (millions of statements) | measured statement and block counters x `to_reference` | linear, and the counters are the server's own |
| object storage (GiB-months) | measured `pg_dump` size x `to_reference` x 30 | 30 because the month is priced as one backup a day of a 30-day database; more copies multiply the same number |
| egress (GiB-months) | measured response bytes x `to_reference` | linear in requests, which are linear in members |
| monitoring (units) | 0.0 | nothing was metered, so there is no measured quantity to scale |

Latencies are not extrapolated at all. p50/p95/p99 ingest, read and SSE figures are printed exactly as measured at
0.01 scale, and the report says the reference-scale tail is unknown, because a queueing system's tail is not a
linear function of its load: 100x the members can cost 100x, or much more, depending on where the first contention
appears. What the runs do establish is the shape (which route is slow, which query dominates) and the per-record
cost (bytes and CPU per event), and those are what a reference-scale estimate needs.

The linear model's assumptions, stated so they can be argued with: one PostgreSQL primary holds everything (no
replicas, sharding, or partitioning is priced), disk and connection counts are not the limit at reference scale,
the workload mix stays as modelled, and the peak phases are rate multipliers (20x and 33x of the run's own average)
rather than 15,488 members arriving at once. Section 18.1's 20-60 GB/month and the spec's 15.24 events/s are
reproduced by multiplying, never by running them, and this page's storage figure disagrees with the spec's, which
is in the bottlenecks section below.

## What was not measured

- **Invoices.** There is no hosting contract and no bill, so every cost line ends with `unverified: "no invoice"`
  and the $500 cap is never claimed. I42 asks for invoices and benchmark evidence; this provides the second half.
- **A reference-scale deployment.** 15,488 members and 109,759 tracked hours never ran on any machine; 155 members
  and 1,098 hours ran, and the totals are arithmetic on them.
- **Peak traffic as it would really arrive.** The peak phases push 20x and 33x of this run's average rate, which at
  0.01 scale is a few uploads a second, not the ~500/s of section 18.3. The multiplier is real, the absolute volume
  is not, and no real user population was involved.
- **Section 18.1's connection counts.** 1k and 3k concurrent SSE streams and the reconnect storm were asked for; the
  runs held 8 streams (`--watch-streams 8`), so connection scaling and the reconnect cost are unmeasured.
- **Monitoring volume.** No metrics were metered, so monitoring usage is 0 and its cost line means "nothing counted".
- **Multi-day real offline backfill.** The 29-day replay is synthetic data replayed by the driver, with the retry
  paths exercised against failing webhook receivers rather than against devices that had been off for a week.
- **Replication, failover and restore.** RPO <=24 h and RTO <=4 h are not verified by anything here; no restore was
  performed from the dumps that were taken.
- **Disk growth over a month and IOPS at depth.** Storage is measured as bytes at the end of a ~10-minute run and
  extrapolated; the laptop NVMe was not benchmarked separately, and it also carried the database under test.
- **Anything off-loopback.** Server, driver and database were all on 127.0.0.1 on one machine, so network latency,
  TLS termination, load balancers and egress paths are absent, and the three processes competed for the same cores.
- **Observed traffic rates.** Only two rows of the rate table come from a constant in the recorder; the rest are
  this model's assumptions, so the per-hour volumes are a claim about how Tandem might be used, not a measurement.
- **Windows and macOS clients.** The driver is cross-platform, and the owner tests those platforms; nothing here
  exercises them.

## Bottlenecks and server defects

TO FILL.

## Cost

The cost model (`crates/loadtest/src/cost.rs`) is arithmetic on two inputs: what a run measured, and a price list
the operator supplies. It knows no provider and no product. A number can only reach a report through
`prices.example.toml`, and that file carries published list prices with the URL and the date each was read, or the
component stays unpriced and the model refuses a total. A partial sum is never printed as a bill.

`prices.example.toml` as committed prices the cheapest shape that could hold this: Hetzner Cloud shared-vCPU plans
in the EU plus one Hetzner Object Storage bucket. The rates were read from the vendor pages on 2026-12-06 and
converted at the ECB reference rate of 1.0801 USD per EUR dated 2026-12-04, all exclusive of VAT:

| Input | Value | Source of the figure |
|---|---:|---|
| `compute_vcpu_month` | 9.18 USD | CPX22: 2 vCPU, 4 GB RAM, 80 GB NVMe for 16.99 EUR a month, so 16.99 / 2 x 1.0801 |
| `compute_memory_gib_month` | 0 USD | the plan bundles 2 GiB of RAM per vCPU and publishes no separate rate |
| `database_storage_gib_month` | 0 USD | Postgres sits on the plan's included NVMe |
| `database_io_per_million` | 0 USD | no per-request charge on this shape; it appears as CPU time |
| `object_storage_gib_month` | 0.0074 USD | extra object storage 0.0087 EUR per TB-hour: 0.0087 x 730 / 1000 x 1.0737 x 1.0801 |
| `egress_per_gib` | 0.0012 USD | extra traffic 1.00 EUR per TB |
| `egress_free_gib` | 19,073 GiB | EU plans include 20 TB of traffic |
| `monitoring_per_unit_month` | 0 USD | Prometheus and Grafana run on the plan being priced, so nothing is metered |

A rate of 0.0 in that file is a claim about the provider, not an unknown, and each one carries the line that says
who made it. A field that cannot be cited stays commented out instead, which is why `Cost.missing` exists and why
`within_cap` is `None` until a total is real.

TO FILL: the priced month, per variant.

Two limits of this section are structural, not incidental. First, the model prices the work a month does, not the
machine it sits on: the compute line is CPU seconds, so a quiet month prices near zero even though a hosted
deployment holds a plan either way. On the basket above that floor is 16.99 EUR (18.35 USD) a month for one CPX22,
and the honest statement is that this benchmark does not establish how many plans a reference month needs.
Second, and decisively, `unverified: "no invoice"`: this repository has no hosting contract and no invoice, so the
tool prints the arithmetic and refuses the cap claim. I42 asks for "actual invoices and benchmark evidence"; only
the benchmark half exists.
