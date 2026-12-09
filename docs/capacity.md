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
  --dump-command 'pg_dump -U postgres -d {url} -Fc' \
  --prices crates/loadtest/prices.example.toml --deadline-seconds 1200 \
  --server-log capacity-runs/1x/server.log \
  --out capacity-runs/1x

# Price one month from a run's usage file and a cited price list.
cargo run --release -p tandem-loadtest -- cost \
  --from capacity-runs/1x/run-1x-...json \
  --prices crates/loadtest/prices.example.toml
```

Each run writes `run-<variant>-<timestamp>-<database>.json` (everything, machine-readable) and the same name with
`.txt` (the human summary, which is what the tables below are taken from).

Four notes on the commands as actually run here. PostgreSQL is inside the `tandem-g-55443` container, so a
`pg_dump` on the host cannot reach it as written above: the runs passed a four-line wrapper that runs
`docker exec -u postgres tandem-g-55443 pg_dump -d <db> -Fc` and writes the bytes to the `{url}`-substituted
output path. The runs also did not pass `--prices`, on purpose: a run without a price list records its usage and an
unpriced cost block that names the seven rates it was missing, and the `cost` subcommand below turns that file into
dollars. The wrapper is not part of the repository; a deployment with a reachable socket needs only the plain
`pg_dump` line. And `--server-log`, added after the 4x run produced failures it could only name by status code,
appends the server's own log for the run (the driver otherwise starts the child with its output discarded); a run
that saw failures and kept no log prints a note saying so.

Scale 0.01 was chosen for this machine: it provisions 155 of the reference's 15,488 members, replays 1,097.6 of the
reference's 109,759 tracked hours, and the 4x variant's 1,975,644-event replay stays inside the free disk and the
20-minute deadline. That means each simulated member stands in for about 100 reference members, and every total is
reported as `extrapolated` with that factor written next to it. Section 18's own figures are reproduced at 1x, 2x
and 4x by multiplying, never by running them.

The same arithmetic, printed by `plan` at 0.01 scale for the three variants this page reports:

| | 1x | 2x | 4x |
|---|---:|---:|---:|
| members the plan provisions | 155 | 155 | 155 |
| members that actually signed in and paired | 155 | 155 | 155 |
| devices | 155 | 155 | 155 |
| tracked hours the model assigns them | 1,097.6 | 1,097.6 | 1,097.6 |
| events the model generates | 592,685 | 1,053,673 | 1,975,644 |
| uploads the recorder's 10 s cadence implies | 395,130 | 395,130 | 395,130 |
| reference members per measured member | 99.9 | 99.9 | 99.9 |

The hours are the same in every variant because the variants multiply events per tracked hour, not tracked hours; the
per-hour rate is 540, 960 and 1,800. Every member stands in for 99.9 reference members (15,488/155), and the plan's
1,097.6 hours are 1/100th of the reference month's 109,759.

**4x was run three times.** The first pass paired 153 of the 155 members it planned, printed that in its own
`not_measured` list, lost 24 replay requests to failures it could not name, and its idempotency probe was broken by
the driver's own batch size (296 events against the server's 200 cap, so the server answered 400 before any duplicate
could be reported). Both faults were the driver's, fixed in commit `81caf2c`. The second pass paired all 155 members
and lost 41 replay requests, which the status field the driver now records names as **HTTP 503**; that pass,
`run-4x-20261206T195920.425611016+0000-lt_4x_01000.json`, is the 4x column everywhere below. The third pass was made
with `--server-log`, added for the purpose, and lost no request at all: same seed, same flags, the same 11,408 replay
requests, 1,951,960 events accepted against the second pass's 1,945,109. The two passes agree about the pressure and
disagree about whether it turned into refusals, which is why the 503s are reported below as one pass's tail rather
than as a defect that reproduces on demand.

## Fixed on 7 December

Same machine, same seed, 1% scale, 1x, with shorter live phases than the runs further down (30 s steady, 20 s
peaks). "Before" is the server as of that morning, built and measured the same way.

| 1x | before | after |
|---|---:|---:|
| packed batch ingest, p50 / p95 / p99 | 56 / 169 / 777 ms | 16 / 76 / 250 ms |
| live ingest p95 at the 20x / 33x peaks | 302 / 380 ms | 8 / 7 ms |
| read routes missing 300 ms at p95 | 5 of 18 | 0 of 18 |
| server CPU over the run | 109.5 core-seconds | 23.0 core-seconds |
| server peak memory | 844 MiB | 380 MiB |
| database at the end | 1.6 GiB, 2,974 bytes per event | 682 MiB, 1,222 bytes per event |
| members still waiting for a recompute at the end | 22 | 1 |
| temporary files PostgreSQL wrote | 28 | 0 |

At 4x the final server took the 11,408 replay requests with no failures (the 6 December pass lost 41 to HTTP 503),
packed batches at p50 21 ms, p95 116 ms, p99 678 ms, and no read route over 300 ms.

What changed, by the numbering below:

1. A recompute no longer asks the database to sort a member's history, so nothing spills. It orders the events in
   memory, and the engine runs off the threads that serve requests.
2. A batch is one lookup and one insert instead of two round trips per event. A worker also held the member's queue
   row locked for the whole recompute, so that member's uploads waited behind it, for up to 8 s at 4x. It now claims
   the member with an advisory lock and uploads never wait. (Item 2's own explanation was wrong: a batch marks the
   member once, not once per event.)
3. The misses went with items 1 and 2 and the shadow writes. The run does not say which mattered most.
4. Evidence graph links, added to the server after the 6 December runs, had become most of the database: every
   shadow revision rewrote all of a member's links one insert at a time, and up to nine revisions were kept. Links are
   now stored only with `TANDEM_KEEP_GRAPH_EDGES=1`; each revision still records the graph's digest and counts.
   Event rows themselves are unchanged, so section 18.1's 250 to 500 bytes an event is still not met.
5. Memory still grows with load (1.3 GiB peak at 4x, down from 1.9 GiB), less than before. `MALLOC_ARENA_MAX=2`
   cut the 1x peak to 148 MiB but cost 66% more CPU and took batch p95 from 76 to 400 ms, so it is not set.
6. The pool size is `TANDEM_DB_CONNECTIONS` (default 20), and a 503 now says `Retry-After: 2`.

**Later the same day: recalculation cost grew with the square of a history.** Each observation scanned a device's
whole history (the engine's bridge, hold and reading rules), each feature segment re-read every observation and
interval, and each graph objective re-read every edge. All of them now search their sorted lists. Figures are
unchanged: the same random traces gave identical ledgers, estimates, segments and graphs before and after.

| One member, 40,000 events, release build | before | after |
|---|---:|---:|
| counting engine, one policy (quiet-heartbeat history) | 1.70 s | 0.08 s |
| experimental pass: features, graph, estimate (agent-heavy history) | 16.0 s | 0.80 s |

| 4x, same machine and seed | before | after |
|---|---:|---:|
| members waiting 120 s after the replay | 80 of 155 | queue empty at 93 s |
| server CPU over the run | 447.5 core-seconds | 81.9 core-seconds |
| packed batch ingest, p95 / p99 | 116 / 678 ms | 46 / 245 ms |
| watched uploads reaching a fresh ledger | 0 of 6 in 25 s | 6 of 6, p95 4.1 s |
| server peak memory | about 1.3 GiB | 1.35 GiB |

**Still open.** A recalculation still reads a member's whole history, so its cost grows in step with it, and one
worker takes members one at a time. Checkpointed recalculation is the next step if histories outgrow that. Memory
did not improve.

## Measured results

All three runs: `--scale 0.01 --seed 20261206 --backfill-days 29 --steady-seconds 90 --peak-seconds 45
--ceiling-seconds 10 --drain-seconds 120 --readers 6 --reads-each 12 --watch-streams 8 --compat-share 4
--max-devices-per-member 4 --lag-timeout-seconds 25 --deadline-seconds 1200`, one variant each, plus `--server-log`
on the 4x repeat, against `target/release/tandem-server` started by the driver on a free port, against the
`tandem-g-55443` container. Each run got its own database (`lt_1x_01000`, `lt_2x_01000`, `lt_4x_01000`), created,
migrated by the server's own `migrate`, and dropped at the end; the artifacts are
`run-<variant>-<timestamp>-<database>.{json,txt}`. Nothing in the runs reaches outside 127.0.0.1, and the server
binary was built from this branch, unmodified.

Two things to know before reading any latency number below.

**The load is deterministic; the latency is not, and the machine was shared.** `--seed 20261206` fixes which hours
each member works, how they split across days, event ordering, ids and relative timestamps, so the same seed and
flags generate the same population and the same event mix; a run's own start time enters only as the offset of those
relative timestamps. Variant 1 was run three times at these flags. Its load matched every time (585,260 and 585,211
events accepted, 0.008% apart, 155 members and devices in each) and its ingest tail did not:

| Variant 1, same seed and flags | replay p50 | p95 | p99 | wall |
|---|---:|---:|---:|---:|
| run at 22:31 | 255 ms | 1,025 ms | 4,897 ms | 520 s |
| run at 22:42 | 295 ms | 2,231 ms | 3,214 ms | 391 s |
| run at 23:14, the one in the tables below | 223 ms | 2,685 ms | 4,006 ms | 416 s |

A p95 that moves 2.6x between identical runs is a property of the environment, not of the server: this laptop also
ran other streams' builds and test suites while the series went, and its load average ranged from 2.8 to 10.2 during
the runs, reading 15.7 on 12 threads shortly after one of them. (The 22:31 and 22:42 artifacts were deleted when the
output directory was reset; their numbers were read from their summaries at the time. The 23:14 run's files are the
ones cited everywhere below.) Treat the percentiles as shape and order-of-magnitude evidence, which is what they
support: which request shape is slow, which route is slowest, whether the limiter fires, whether anything errors.
They are not a service-level measurement, and where a phase's tail differs by an order of magnitude between variants
both are reported rather than the flattering one.

**Server CPU is the process, not the machine.** `cpu_percent` in the report is the driver's sampling of the server
child's own CPU time divided by elapsed time, where 100% is one core of the i5-12400F; PostgreSQL and the driver are
separate processes and are not in that figure. The database's own work shows up instead in its counters:
transactions, rows read, blocks read from disk, and temporary files, all from `pg_stat_database`.

### What one run of each variant did

| | 1x | 2x | 4x |
|---|---:|---:|---:|
| wall clock | 416 s | 509 s | 580 s |
| members and devices provisioned | 155 and 155 | 155 and 155 | 155 and 155 |
| provisioning took | 5.4 s | 32.7 s | 5.7 s |
| events the server accepted | 585,211 | 1,041,179 | 1,945,109 |
| measured tracked hours (accepted / 540 or / 960 or / 1,800) | 1,083.7 | 1,084.6 | 1,080.6 |
| reference-month factor | 1 in 101 | 1 in 101 | 1 in 102 |
| server CPU, mean over the run | 15.7% | 27.1% | 41.8% |
| server CPU, peak sample | 155.3% | 129.6% | 177.4% |
| server CPU-seconds | 64.7 | 129.4 | 242.9 |
| server peak RSS | 599 MiB | 1,032 MiB | 1,912 MiB |

Doubling and quadrupling the agent rates doubled and quadrupled the events (585,211, 1,041,179, 1,945,109) while the
hours stayed at ~1,083, which is the model working as specified: more events per tracked hour, not more tracked
hours. Server CPU per accepted event was 111 microseconds at 1x and 124 at both 2x and 4x, so within this range the
ingest path is close to linear in events rather than in members. Most of that is the ledger recompute, not the
insert: a recompute reads a member's whole history (item 1), and a replay hands it 3,800 events a member. Per tracked
hour the three runs needed 0.060, 0.119 and 0.225 CPU-seconds (`derived.cpu_seconds_per_hour`), which is what the
cost model scales: a whole reference month at 1x is 6,553 CPU-seconds, under 2 core-hours of work, and at 4x 24,700
or 6.9 core-hours (both extrapolated, linear in the measured rate).

### Ingest latency, by phase (p50 / p95 / p99, milliseconds)

| Phase | shape | 1x | 2x | 4x |
|---|---|---:|---:|---:|
| backfill 29 days | 118-171 events a batch | 223 / 2,685 / 4,006 | 1,287 / 5,503 / 6,634 | 419 / 3,949 / 10,002 |
| steady 1x | live, 1-4 events | 5 / 11 / 11 | 5 / 5,606 / 5,606 | 7 / 55 / 55 |
| peak 20x | live, 1-4 events | 31 / 315 / 1,136 | 7 / 84 / 133 | 9 / 90 / 185 |
| peak 33x | live, 1-4 events | 371 / 4,930 / 5,520 | 7 / 120 / 666 | 34 / 400 / 1,712 |
| one device, unpaced | refusal path | 0 / 9 / 87 | 0 / 0 / 0 | 0 / 0 / 2 |

Section 18.3's target is p95 at or below 250 ms for a normal batch. Of the nine live, non-replay phase/variant
pairs, five met it at p95: 1x steady (11 ms), 2x peak 20x (84 ms) and peak 33x (120 ms), 4x steady (55 ms) and 4x
peak 20x (90 ms). Four missed: 1x peak 20x at 315 ms, 1x peak 33x at 4,930 ms, 2x steady at 5,606 ms (one request of
21), and 4x peak 33x at 400 ms. No backfill phase met it at any variant: p95 overshot 250 ms by 10.7x (1x), 22.0x
(2x) and 15.8x (4x), with almost nothing rejected:

| Phase | 1x requests | 1x events | 1x up/s vs target | 2x requests | 2x events | 2x up/s vs target | 4x requests | 4x events | 4x up/s vs target |
|---|---:|---:|---|---:|---:|---|---:|---:|---|
| backfill | 4,936 | 583,856 | 56.4 of 200 (28%) | 7,027 | 1,038,605 | 34.7 of 200 (17%) | 11,408 | 1,946,923 | 40.3 of 200 (20%) |
| steady 1x | 15 | 13 | 0.16 of 0.19 (83%) | 21 | 35 | 0.22 of 0.19 (124%) | 21 | 73 | 0.19 of 0.15 (124%) |
| peak 20x | 93 | 93 | 1.7 of 3.0 (56%) | 140 | 202 | 2.6 of 3.0 (84%) | 140 | 498 | 2.6 of 3.0 (84%) |
| peak 33x | 153 | 153 | 2.8 of 5.0 (55%) | 230 | 332 | 4.2 of 5.0 (83%) | 230 | 818 | 4.2 of 5.0 (83%) |
| one device, unpaced | 1,925 | 17,318 attempted | 144 of 4.6 (32x) | 23,851 | 381,613 attempted | 2,385 of 4.6 (522x) | 15,855 | 475,647 attempted | 1,585 of 4.6 (347x) |

1x and 2x lost no request anywhere: 0 HTTP errors, 0 timeouts, and the replay's accepted count equals its sent count.
The only non-202 outcomes were 4 and 11 conflicts at peak 20x, 89 and 191 conflicts plus 4 and 11 rejections at peak
33x (the peak phases resend ids on purpose, and the rejections are the out-of-window events the probe expects), and
the limiter's refusals in the ceiling phase.

4x lost 41 replay requests to **HTTP 503**, 6,880 events, 0.35% of what its replay sent, out of 11,408 requests,
with no throttling and no timeouts. `crates/server/src/error.rs:72-80` maps every `sqlx::Error` to 503
`"unavailable" / "Try again shortly."`, so the response says only that something inside the database layer failed.
The run that failed kept no log, so the pass after it was run with `--server-log`. That log holds no 503, because
that pass lost nothing, but it shows what the same replay does to the pool: 1,234 `sqlx::pool::acquire` warnings,
waits of 2.01 to 6.99 s against a pool of 20 connections with a 10 s acquire timeout
(`crates/server/src/main.rs:113-114`), and no error-level line anywhere. sqlx warns about an acquire that eventually
succeeds and stays silent about one that times out, which is the shape an unlogged 503 would have. So the claim is
bounded: at 4x the replay runs the pool to its limit, and on one pass that produced a 41-request tail of 503s and on
the next produced none. Bottleneck item 6 states what that costs the deployment, with the command that reads the log.

### Reads against the 300 ms stats target (p50 / p95, milliseconds)

| Route | load 1x | load 2x | load 4x | quiet 1x | quiet 2x | quiet 4x |
|---|---|---|---|---|---|---|
| `GET /api/v1/time` | 3 / 4 | 5 / 13 | 7 / 17 | 3 / 7 | 5 / 9 | 8 / 19 |
| `GET /api/v1/days` | 4 / 6 | 6 / 12 | 8 / 18 | 3 / 8 | 7 / 13 | 8 / 19 |
| `GET /api/v1/timeline` | 3 / 4 | 5 / 11 | 6 / 16 | 2 / 12 | 6 / 12 | 8 / 17 |
| `GET /api/v1/breakdown` | 5 / 16 | 7 / 13 | 10 / 43 | 4 / 24 | 8 / 14 | 15 / 41 |
| `GET /api/v1/overview` | 4 / 5 | 8 / 31 | 9 / 36 | 3 / 5 | 6 / 10 | 10 / 21 |
| SDK `projects/{id}/time` | 4 / 17 | 5 / 8 | 8 / 40 | 75 / 102 | 5 / 9 | 7 / 15 |
| SDK `projects/{id}/days` | 4 / 6 | 5 / 8 | 7 / 12 | 123 / 449 | 5 / 8 | **82 / 674** |
| SDK `projects/{id}/evidence` | 4 / 6 | 7 / 11 | 7 / 11 | 75 / 2,434 | 5 / 9 | 8 / 13 |
| SDK `projects/{id}/analytics` | 6 / 11 | 7 / 7,648 | 7 / 15 | 102 / 438 | 5 / 10 | 79 / 98 |

49 of the 54 route/phase/variant pairs met the 300 ms target at p95. The five that did not are all SDK routes, and
they are the interesting half of this table:

- `analytics` at 2x under load: p50 7 ms, one request of 72 took 7,648 ms (`--reads-each 12` per reader, 6 readers).
- `days`, `evidence` and `analytics` on the **quiet** 1x pass: p95 449, 2,434 and 438 ms, with p50 already at
  75-123 ms, against 4-7 ms for the same routes under load. A quiet pass runs after the load stops, on a colder
  cache and, for these three, on a member whose project history the load phases had not touched.
- `days` quiet at 4x: p50 82 ms, p95 674 ms, worst single read 730 ms, on the same cold-project shape.

The pattern in those misses is not "the server is slow under load", it is "the first reads of a project's history
are slow": every loaded pass is fast (max p95 43 ms, at 4x breakdown), and the slow ones are cold. Section 18.3's
target is written as "stats p95 <= 300 ms hot", and the hot path is what the loaded pass measures; the cold path is
the defect described under item 3 below.

### Reconciliation lag and SSE invalidation

| | 1x | 2x | 4x |
|---|---:|---:|---:|
| ingest to fresh ledger, p50 / p95 / p99 | 3,259 / 3,562 / 3,562 ms | 3,460 / 3,670 / 3,670 ms | 3,458 / 3,771 / 3,771 ms |
| probes, timeouts | 12, 0 | 18, 0 | 18, 0 |
| judged fresh only because nothing changed | 6 of 12 | 4 of 18 | 2 of 18 |
| SSE invalidation, p50 / p95 | 3,215 / 3,488 ms | 3,380 / 3,620 ms | 3,410 / 3,762 ms |
| streams opened, invalidations seen | 8, 14 | 8, 18 | 8, 18 |
| dirty members at peak / after replay / at end | 155 / 155 / 1 | 155 / 155 / 1 | 155 / 155 / 1 |
| queue emptied after the replay | 38 s | 9 s | 10 s |

The debouncer is 3 s (`crates/server/src/reconcile.rs:14`), and every measured lag sits 0.26-0.77 s above it.
Ingestion-to-visible is therefore the debounce floor plus the recompute, not a queue building up: the replay marked
all 155 members dirty at once and the queue still emptied in 9-38 s. The `visible <= 30 s online` target of section
18.3 is met by a factor of 8 at all three variants, and the SSE path carries the same 3 s because an invalidation is
published when a ledger is written, not when an event arrives.

Nothing about lag separates the variants: p50 is 3,259, 3,460 and 3,458 ms, so doubling and quadrupling the rate
moved it by under 7%. That is because the probes measure one member's own recompute, which costs what a member's
history costs, not what the whole population's traffic costs. What would move it is many members recomputing at
once, and that happens in every run: a replay leaves all 155 members queued at the same moment, and the worst probe
still came back in 3,771 ms at 4x, with 0 timeouts out of 18. The 4x run's failures were on the ingest side, not the
recompute side, so item 6 is about them instead.

### Storage, rows and backups

| | 1x | 2x | 4x |
|---|---:|---:|---:|
| database at the end of the replay | 688.2 MiB | 1,213.7 MiB | 1,982.4 MiB |
| of which indexes | 180.9 MiB (26%) | 309.9 MiB (26%) | 406.3 MiB (21%) |
| `events` rows, `credit_spans` rows | 585,518 / 203,120 | 1,038,482 / 219,281 | 1,946,370 / 87,764 |
| rows per tracked hour, `events` | 540 | 958 | 1,801 |
| bytes per accepted event | 1,233 | 1,222 | 1,069 |
| bytes per tracked hour | 665,858 | 1,173,393 | 1,923,596 |
| reference month, extrapolated | 68.1 GiB | 119.9 GiB | 196.6 GiB |
| `pg_dump -Fc` backup | 72.7 MiB in 10.5 s | 131.3 MiB in 11.3 s | 243.6 MiB in 29.6 s |
| transactions, rows read, disk blocks read | 25,977 / 40,796,931 / 338,730 | 31,697 / 105,942,330 / 879,474 | 42,392 / 187,084,874 / 1,888,660 |
| temporary files, temporary bytes | 19 / 85,671,936 | 141 / 708,681,728 | 483 / 2,323,324,928 |
| block cache hit ratio | 0.985 | 0.979 | 0.967 |

The linear model's own evidence is in the middle rows: events per tracked hour came out at 540, 958 and 1,801
against the model's 540, 960 and 1,800, so the generator delivered the rate it claimed.

Bytes per event did not stay flat, though, and the reason is worth stating rather than glossing: 1,233 and 1,222 at
1x and 2x, then 1,069 at 4x. Per member, `credit_spans` went the other way from the event count: 1,310 rows per
member for 3,777 events at 1x, 1,415 for 6,700 at 2x, 566 for 12,557 at 4x. Events per span row is 2.9, 4.7 and
22.2. `crates/server/src/reconcile.rs:268-282` inserts one row per merged span of a revision, so a member whose
recorded intervals are denser produces fewer, longer spans, and that is what these three runs show. The driver
cannot confirm the merge rule itself (it reads the row counts, not the ledger engine), so treat the mechanism as
consistent-with-the-code rather than verified. The consequence for extrapolation is that storage per tracked hour
rises sub-linearly with rate, 2.89x at 4x for 3.33x the events, and the reference-month figures below use each
variant's own measured bytes per tracked hour. `ledgers` stayed at 310 rows in all three runs, so the ledger table
does not grow with the event count at this population.

Rows read per accepted event went 69.7, 101.8 and 96.2, so the 1x-to-2x climb did not continue at 4x, and the
temporary bytes did: 0.9 MB, 709 MB and 2.32 GB. That spill is the recompute of item 1, and it grows with the
history a member has accumulated rather than with the rate the population is uploading at.

### The other probes

- **Idempotency, at all three variants:** an identical resend came back as duplicates (83 of 83 at 1x, 154 of 154 at
  2x, 200 of 200 at 4x), the same ids a millisecond later came back as conflicts (83, 154, 200), and both were
  counted in the ledger exactly once. Out-of-window and future events were refused (2 of 2 at each variant), a
  201-event batch was refused with 400 and a 1 MiB-plus body with 413, which is what the ingest contract says. The
  probe sends one 60-second slot, so at 4x that slot is 201 events and the driver truncates it to the server's batch
  cap of 200 rather than letting the cap's own refusal hide the duplicate and conflict answers.
- **The WakaTime-compatible route:** 12 requests, 24 heartbeats, 1 skipped (`category` `ai coding`), at p50 172 ms /
  p95 1,824 ms (1x), p50 28 / p95 233 ms (2x) and p50 4.5 / p95 102 ms (4x). At 4x one request failed, and the
  artifact now says which: **429 on the first one**, because this probe runs immediately after the ceiling phase and
  both drive `members[0]`, so the probe inherits the token bucket that phase just drained. It is the limiter working
  as specified (`crates/server/src/limits.rs:36-54`), and a driver sequencing choice, not a compat-route fault. The
  probe is paced at 600 ms so its own traffic stays under 2 requests a second; the driver does not retry a refused
  beat, so the 4x run records 1 of 24 beats lost here. The compat share is 4 members' worth of the replay
  (`--compat-share 4`), so this is a functional check of the route, not a rate check of it.
- **Webhook delivery:** one endpoint was registered and revisions were published to it against a receiver that
  cannot resolve (`no-such-endpoint-for-loadtest.invalid`). 4 attempts at 1x, 1 at 2x and 4x, 0 delivered, 0 dead.
  The runs measured the retry ladder's first rung at 60.4-60.9 s, matching `crates/server/src/webhooks.rs:30`
  (`[60, 300, 1800, ...]`), and the delivery was still pending at the end of the 120 s drain rather than dead. DNS
  failure is not the same as an endpoint that refuses: the report prints that as "not measured" for the dead-letter
  path, and so does this page.
- **Offline and reconnect:** a member held 48 h of events and delivered them in one packed batch, and the ledger
  caught up inside the debounce window; a second member went silent for 60 s, came back, and the run recorded the
  gap it created rather than pretending it was seamless.
- **Privacy:** the driver asserts on every run that no free-text field survives into a stored envelope. All three
  reports record `branch_in_events: 0`, `path_in_events: 0` and `events_checked: 1`, and that a path, a prompt and an
  unknown field sent to the batch route were refused rather than stored.

### What the ceiling phase says about 500 uploads a second

Section 18.3 asks whether a deployment holds 500 uploads a second sustained. At 0.01 scale the driver cannot send
that: the model's 1x average is 0.19 uploads a second, so 33x of it is 5.0, and the ceiling phase instead sent one
device as fast as it could (1,925 attempts in 13.3 s at 1x, 23,851 in 10.0 s at 2x, 15,855 in 10.0 s at 4x, which is
144, 2,385 and 1,585 attempts a second) and recorded what the server did about it: it refused 1,791, 23,712 and
15,716 of them, every refusal carrying `Retry-After: 1`, and let 134, 139 and 139 requests through, carrying 1,193,
2,218 and 4,203 events. The 4x attempt rate came out below 2x because each attempt was bigger (30 events against 16),
so the driver's own loop, not the server, set that ceiling. 500 uploads a second as an aggregate across 15,488
members is a different question from 500 uploads a second from one credential, and the limiter answers only the
second. The honest line in the report is that the rate is modelled, not measured, and this page cannot claim 18.3's
sustained-rate target was met.

## How far this model is the reference month

The model is a claim about what a month of Tandem traffic weighs, so it is worth stating which parts of the claim
come from the recorder's own code and which are guesses.

**From the recorder or the server, not invented:** one heartbeat per 30 s of work (120 an hour, which reproduces
section 18.1's 13,171,080 exactly); one focus sample per 20 s (180 an hour, `FOCUS_EVERY_MS`,
`crates/daemon/src/observe.rs:47`); uploads no more often than every 10 s (`crates/daemon/src/local.rs:30`), so 360
requests per tracked hour at most; batches capped at 200 events and 512 KiB by the recorder
(`crates/daemon/src/upload.rs:21` and its `MAX_BODY` at `:24`), which the server answers with 400 over the event cap
and 413 over its own 1 MiB body limit (`crates/server/src/lib.rs:271`); events older than 30 days refused
(`crates/server/src/ingest.rs:22`), which sets the replay length; the hourly, daily, weekly and monthly envelope
limits (`crates/server/src/limits.rs:36-54`); and the reference month's 15,488 members and 109,759 tracked hours,
from section 18.1.

**Assumed, with the assumption written in the rate table:** everything else. The other 240 events per tracked hour
(the 12 prompts, 6 agent runs with their liveness and tool events, waits, interventions, artifact changes, terminal
runs, test and build results, previews, research reads, commits, presence changes and source refreshes) are
inferences about how agent-heavy work looks, not measurements of any recorder. Their only evidence is that they are
the same order as the spec's own "4 events per minute" for the recorder's non-heartbeat signals.

That is where the model and section 18.1 part company: **the spec's arithmetic implies 360 events per tracked hour
(13,171,080 + 26,342,160 = 39,513,240 records), and this model generates 540 at 1x**, 1.5 times the spec's record
count. The gap is the focus sample, which the recorder really emits and section 18.1 does not count. A reader who
prefers the spec's total should multiply every storage and CPU figure below by 2/3; a reader who thinks an
agent-heavy month carries more than 240 non-heartbeat events an hour should multiply it up. The run measures cost
per event, so the choice of total only scales the answer.

**What a run can check against its own plan.**

| | planned | 1x delivered | 2x delivered | 4x delivered |
|---|---:|---:|---:|---:|
| members paired | 155 | 155 | 155 | 155 |
| tracked hours accepted | 1,097.6 | 1,083.7 (98.7%) | 1,084.6 (98.8%) | 1,080.6 (98.5%) |
| events accepted | 592,685 / 1,053,673 / 1,975,644 | 585,211 (98.7%) | 1,041,179 (98.8%) | 1,945,109 (98.5%) |
| replay days sent | 29 of 30 | 29 | 29 | 29 |
| ingest requests, replay and live phases | 395,130 at the 10 s cadence | 5,197 | 7,418 | 11,799 |
| events per ingest request | about 1.5 at that cadence | 118.3 | 147.8 | 170.7 |

The last two rows are the model's biggest known divergence from real traffic, and it is deliberate: a 30-day replay
has to arrive in minutes, so it fills batches to near the 200-event cap instead of uploading a trickle every 10 s.
A run therefore makes 1.3-3.0% of the requests a real month of the same volume would make. What that costs the
reader: per-event figures (bytes an event occupies, CPU an event costs, ledger work an event triggers) are measured
soundly, and per-request figures are not, at volume. The live phases do hold the cadence (1x steady: 15 requests
carrying 13 events over 95 s against a 0.19/s target), and the ceiling phase tests the request path on its own, at
1,925 to 23,851 attempts in 10-13 s from one credential.

**Where the model is certainly wrong, and in which direction.**

- 155 members stand in for 15,488, so anything that grows with *population* rather than volume is under-measured:
  SSE connections (3 k a month, 8 here), and the per-member advisory-lock contention in reconciliation, where 155
  members cycling a lock is a fraction of what 15,488 do. Connection-pool pressure is the one thing on that list
  that was not under-measured: 155 members at 4x were enough to run the server's own 20-connection pool to its
  timeout, which is the 503 finding above.
- The seeded day spread has no weekday, no timezone clustering and no standup-evening peak: the model's "peak" is
  the 20x and 33x factors applied uniformly, not a shape taken from real usage. Real peaks are narrower and
  therefore harsher per second than these runs.
- Every device is real HTTP to a server on the same host over loopback, so there is no network latency, no TLS
  termination cost, and no proxy in the numbers. Real p95s will be higher by the network's own contribution.
- Events are synthetic and uniform in size, so they exercise the ledger's arithmetic without exercising the awkward
  cases (a member with 40 projects, a 90-day history at the retention edge, an import of another tool's data).
- Nothing here observed a real user's idle pattern: heartbeats stop when work stops, which the model does, but real
  sessions start and end at wall-clock times the model only approximates.

## How the month was extrapolated

Every reference figure in a report is the measured one multiplied by one number: `to_reference`, the reference
month's tracked hours divided by the hours the run actually loaded. A report gets its loaded hours from the events
the server accepted, not from the plan: the 1x run accepted 585,211 events, which at the model's 540 events per
tracked hour is 1,083.7 hours, against the 1,097.6 hours the plan spread over its members. So the factor a report
prints is 101.3, 101.2 and 101.6 for 1x, 2x and 4x (`derived.to_reference`), where the plan's own arithmetic says
100.0 (109,759 reference hours over 1,097.6 planned) and 99.9 members standing in per measured member. The difference
is what the run actually delivered, and it is small because the plan is nearly what happens: the replay covers 29 of
the month's 30 days (583,856 of 592,685 events at 1x) and the live phases cannot cover the 30th day in 180 s of wall
clock, which is most of the 1.3% shortfall. What the server refused is separate and counted by name in the phase
tables: conflicts and out-of-window rejections in the peak phases, and 429s in the ceiling phase.
`report.derived.usage_factors` prints that factor per usage input, `report.derived.basis` says
`extrapolated`, and `report.derived.extrapolated` lists each figure that was multiplied, so a reader can tell a
measured number from a scaled one without reading this page. `plan` runs the same arithmetic without starting
anything.

Each input is scaled the way its own physics allows, and two of them are deliberately not scaled by 100:

| Usage input | How the month's figure is got | Why not simply x100 |
|---|---|---|
| compute (vCPU-months) | the run's CPU-second *rate* x the wall-clock month x `to_reference` | it prices the CPU the measured workload burned, which is marginal work, not a held plan |
| memory (GiB-months) | the run's peak RSS x 1.0 | 1% of the members does not imply 1% of the memory, and the run cannot say what does. Across the three variants RSS tracked accepted events at about 1.01-1.05 KiB each (bottleneck item 5), so a linear scale-up would put the month near 59 GiB held at 1x and 190 GiB at 4x; whether that line bends, or whether the growth is allocator retention rather than live state, is outside what a 10-minute run can see. The model therefore holds the measured peak unscaled, which prices nothing on this shape (RAM is bundled) and understates the worry |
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
  and 1,084 measured tracked hours ran (variant 1), and every reference total below is arithmetic on those.
- **Peak traffic as it would really arrive.** The peak phases push 20x and 33x of this run's average rate, which at
  0.01 scale is a few uploads a second, not the ~500/s of section 18.3. The multiplier is real, the absolute volume
  is not, and no real user population was involved.
- **Section 18.1's connection counts.** 1k and 3k concurrent SSE streams and the reconnect storm were asked for; the
  runs held 8 streams (`--watch-streams 8`), so connection scaling and the reconnect cost are unmeasured.
- **Monitoring volume.** No metrics were metered, so monitoring usage is 0 and its cost line means "nothing counted".
- **Multi-day real offline backfill.** The 29-day replay is synthetic data replayed by the driver, with the retry
  paths exercised against failing webhook receivers rather than against devices that had been off for a week. The
  driver also sends each batch once: `crates/loadtest/src/load.rs:1424-1448` records a failure and moves on instead of
  retrying with the recorder's backoff schedule (which lives in `crates/daemon`), so a refused event stays refused in
  these totals. That is what makes the 4x run's 6,880 lost events a number rather than a blip the client hid.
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
- **Whether memory converges.** The RSS finding in bottleneck item 5 rests on three runs of 7-10 minutes. A run long
  enough to see the curve flatten (an hour at a fixed rate), and the same run under a different allocator setting,
  are the two measurements that would say whether this is held state or retained arenas. Neither was done.
- **Read concurrency at anything like the real shape.** Six readers making 12 requests each is 72 samples per route.
  A team dashboard refreshing for 15,488 members is a different request mix, and the cold-cache misses on the SDK
  routes are measured with a handful of samples, so their p95s are weak evidence about frequency and strong evidence
  only that the slow path exists.
- **Retention, exports and the 90-day path.** No run reached the 24-hour retention sweep, no CSV export was timed,
  and no database older than 11 minutes was queried. The 90-day figures in the storage section are the per-event
  measurement multiplied out, labelled extrapolated.

## Bottlenecks and server defects

Six things the runs of 6 December showed, each with the evidence and the command that reproduces it. They are kept
as found. What has changed since is in [Fixed on 7 December](#fixed-on-7-december), and the line numbers and tables
below describe the server before it.

### 1. A recompute reads a member's whole history, and its sort spills to disk past a few thousand events

`crates/server/src/reconcile.rs:121` takes a per-member advisory lock, and `:127-129` then reads every envelope that
member has ever sent:

```sql
SELECT envelope FROM events WHERE user_id = $1 ORDER BY occurred_at_ms, device_id, event_id
```

It parses all of them (`:131`) and runs both crediting policies over the whole history (`:135-139`). The cost of one
recompute therefore grows with a member's lifetime history, not with what arrived since the last one. The driver
captures `EXPLAIN (ANALYZE, BUFFERS)` for that statement, and the three runs walk straight through the point where
it stops fitting in memory:

```
1x  Sort (cost=9803.94..9811.21 rows=2908 width=604) (actual rows=4431 loops=1)
      Sort Method: quicksort  Memory: 2858kB           3.9 ms
2x  Sort (cost=19619.93..19634.69 rows=5904 width=600) (actual rows=7996 loops=1)
      Sort Method: external merge  Disk: 4824kB        10.6 ms
      Buffers: shared hit=1140, temp read=603 written=604
4x  Gather Merge (cost=39001.05..40136.53 rows=9732 width=598) (actual rows=14653 loops=1)
      Workers Planned: 2 / Workers Launched: 2
      Buffers: shared hit=2251, temp read=490 written=490
      ->  Sort (cost=38001.02..38013.19 rows=4866 width=598) (actual rows=4884 loops=3)
            Sort Method: external merge  Disk: 3920kB
            Worker 0: Sort Method: quicksort  Memory: 2480kB
            Worker 1: Sort Method: quicksort  Memory: 2680kB
      Execution Time: 12.783 ms   (the driver measured 49.55 ms wall for the same statement)
```

The container runs PostgreSQL with its defaults, verified while the runs went: `work_mem = 4MB`,
`shared_buffers = 128MB`, `max_connections = 100`. The 1x sort fits in 4 MB; the 2x sort does not, so each recompute
of a member that size writes and reads a temporary file. At 4x the planner noticed the table had grown and switched
to a parallel plan, which splits the sort three ways and so gets two of the three sorts back into memory, but the
leader's sort still spills 3,920 kB: parallelism changes how many workers spill, not whether the statement fits.
That is the useful part of this finding, because the reference-scale history is the 4x shape and larger again, and
`work_mem` is per sort node per worker, so a parallel plan multiplies the memory it wants rather than dividing the
spill away. The database's own counters agree, read at both ends of a run and differenced
(`crates/loadtest/src/measure.rs:284`): 19 temp files at 1x, 141 files and 708,681,728 bytes at 2x, 483 files and
2,323,324,928 bytes at 4x, on a replay of 1% of the reference population. A member with months of history at
reference scale spills on every recompute, and because the sort happens inside the advisory lock, that member's own
recomputes serialise behind it. The row estimate is also stale (9,732 planned against 14,653 actual at 4x), which is
why the parallel worker count is what it is.

Reproduce, with the throwaway database left up:

```sh
export TANDEM_TEST_DATABASE_URL='postgresql://postgres:test@127.0.0.1:55443/postgres'
./target/release/tandem-loadtest run --scale 0.01 --variant 2 --seed 20261206 \
  --backfill-days 29 --keep --out /tmp/lt-keep
docker exec -u postgres tandem-g-55443 psql -d lt_2x_01000 -c "select name, setting from pg_settings where name = 'work_mem'"
docker exec -u postgres tandem-g-55443 psql -d lt_2x_01000 -c \
  "explain (analyze, buffers) select envelope from events where user_id = (select user_id from events group by user_id order by count(*) desc limit 1) order by occurred_at_ms, device_id, event_id"
docker exec -u postgres tandem-g-55443 psql -d postgres -c 'drop database lt_2x_01000'   # when done
```

Swap `--variant 2` and `lt_2x_01000` for `--variant 4` and `lt_4x_01000` in those commands to see the parallel shape,
which is the one a reference-scale history has.

### 2. The recorder's packed batch misses 18.3's 250 ms ingest target that single events meet

Section 18.3 asks for p95 ingest at or below 250 ms for a normal batch. The runs measured two very different
shapes. Live uploads (1 to 4 events a request, which is what a member working right now sends) met it in five of the
nine live phase/variant pairs: 1x steady p50 5 ms / p95 11 ms, 2x peak 20x p50 7 / p95 84 ms, 2x peak 33x p95 120 ms,
4x steady p50 7 / p95 55 ms, 4x peak 20x p50 9 / p95 90 ms. Packed replay batches (118 events a request at 1x, 148 at
2x, 171 at 4x, the recorder's own `MAX_EVENTS_PER_UPLOAD` shape) missed it by an order of magnitude:

| Shape | Events per request | p50 | p95 | p99 | vs 250 ms |
|---|---:|---:|---:|---:|---|
| 1x backfill replay | 118.3 | 223 ms | 2,685 ms | 4,006 ms | p95 10.7x over |
| 2x backfill replay | 147.8 | 1,287 ms | 5,503 ms | 6,634 ms | p95 22.0x over |
| 4x backfill replay | 170.7 | 419 ms | 3,949 ms | 10,002 ms | p95 15.8x over |
| 1x steady live | 1.1 | 5 ms | 11 ms | 11 ms | meets |
| 4x peak 20x live | 3.6 | 9 ms | 90 ms | 185 ms | meets |
| 2x peak 33x live | 1.4 | 7 ms | 120 ms | 666 ms | p95 meets, p99 2.7x over |
| 4x peak 33x live | 3.6 | 34 ms | 400 ms | 1,712 ms | p95 1.6x over, p99 6.8x |

The 4x replay is the worst tail of the three: p99 10,002 ms and a single request that took 19,225 ms. The medians
are not monotonic in rate (223, 1,287 and 419 ms), so the ordering between 2x and 4x is not a finding at this scale
on a laptop carrying other streams' builds; the finding is the replay-versus-live gap, which is two to three orders
of magnitude wide at every variant.

Throughput was not the problem: the replay moved 6,676 events a second at 1x, 5,136 at 2x and 6,873 at 4x, with zero
throttling and zero timeouts, and every batch accepted except the 41 requests covered in item 6. What the numbers say
is that a 200-event batch costs the server up to seconds, because ingest of a batch is not cheap per batch but per
event, and the same statement above is what makes a large batch expensive: each accepted event marks the member dirty,
and the member's recompute reads the whole history again. A first-run backfill of 30 days is exactly that shape. At
0.01 scale this is a shape finding, not a reference-scale latency claim: the absolute tail here also carries other
streams' builds on the same laptop.

### 3. SDK read routes miss 300 ms intermittently, and the time is not in their plan

Five of the 54 route/phase/variant pairs missed the 300 ms stats target at p95. All five are bearer-token SDK routes,
none is a dashboard route, and four of the five are on a quiet pass, after the load has stopped:

| Route | 1x load | 1x quiet | 2x load | 2x quiet | 4x load | 4x quiet |
|---|---|---|---|---|---|---|
| `GET /api/v1/projects/{id}/analytics` | p95 11 ms | p50 102, p95 438 ms | p50 7 ms, p95 7,648 ms | p95 10 ms | p95 15 ms | p95 98 ms |
| `GET /api/v1/projects/{id}/days` | p95 6 ms | p50 123, p95 449, p99 531 ms | p95 8 ms | p95 8 ms | p95 12 ms | p50 82, p95 674, max 730 ms |
| `GET /api/v1/projects/{id}/evidence` | p95 6 ms | p50 75, p95 2,434, p99 2,495 ms | p95 11 ms | p95 9 ms | p95 11 ms | p95 13 ms |
| `GET /api/v1/projects/{id}/time` | p95 17 ms | p50 75, p95 102 ms | p95 8 ms | p95 9 ms | p95 40 ms | p95 15 ms |
| the five dashboard routes | p95 4-17 ms | p95 5-24 ms | p95 11-31 ms | p95 9-14 ms | p95 16-43 ms | p95 17-41 ms |

The driver's own `EXPLAIN` of `credit_spans.range`, the aggregate that the analytics route runs, measured 112.4 ms
wall on the 1x run against a plan that shows a single index scan returning 0 rows in under a millisecond; the same
statement measured 4.7 ms on the 2x run and 21.6 ms on the 4x run, whose plan reports `Execution Time: 2.719 ms`
with `Buffers: shared hit=68 read=5`. So the time is not in the plan: it is pool wait, lock wait, cold cache, or the
contention described above, and this benchmark did not separate them. The honest reading is that a member whose
history is being recomputed, or whose project pages are not in the 128 MB cache, can wait hundreds of milliseconds to
seconds on its own read, intermittently, and that the reproduction is intermittent too: `--scale 0.01` at
`--variant 1` missed on three cold routes, at `--variant 2` missed once under load, at `--variant 4` missed once on a
cold route. Fixing it needs the server's own instrumentation, which this stream must not add.

### 4. Storage per event is 2.1x to 4.9x what section 18.1 budgeted

The spec's 20-60 GB a month comes from 250-500 bytes per event before database overhead. Measured overhead, at
0.01 scale, is 1,233 bytes per accepted event at 1x, 1,222 at 2x and 1,069 at 4x: `events` rows, their indexes
(180.9 MiB of the 688.2 MiB total at 1x, 26%, 406.3 MiB of 1,982.4 MiB at 4x), and `credit_spans` for the ledger.
Per-record cost barely moved across a quadrupling of events per tracked hour, which is the linear-model evidence this
page's extrapolation rests on. The 13% lower figure at 4x is `credit_spans`, not cheaper event rows: one span row per
2.9 events at 1x against one per 22.2 at 4x, which is what the ledger's span merge should do when a member's recorded
intervals are denser.

| | 1x | 2x | 4x |
|---|---:|---:|---:|
| database at the end of the replay | 688.2 MiB | 1,213.7 MiB | 1,982.4 MiB |
| bytes per tracked hour | 665,858 | 1,173,393 | 1,923,596 |
| reference month, extrapolated | 68.1 GiB (x101.3) | 119.9 GiB (x101.2) | 196.6 GiB (x101.6) |
| section 18.1's estimate for the same month | 20-60 GB | 20-60 GB | 20-60 GB |
| 90-day retention at 18.1's ratio | 204 GiB | 360 GiB | 590 GiB |

Converted to the spec's own unit (1 GiB = 1.074 GB), a reference month is 73.1 GB at 1x, 128.7 GB at 2x and
211.2 GB at 4x, so the monthly hot-data figure is exceeded by 22% at 1x, 2.1x at 2x and 3.5x at 4x. The spec's
headroom figure (250-500 GB) covers 90-day retention at 1x and 2x, 219 GB and 387 GB, but not at 4x, which is
634 GB. Section 18's storage line should be re-derived from a per-event cost of about 1.0-1.2 KiB rather than
250-500 bytes.

### 5. The server's resident set grows with the events it has taken and never comes back down

Three runs, three different event counts, one constant:

| Variant | events accepted | peak RSS | last sample | bytes of RSS per accepted event |
|---|---:|---:|---:|---:|
| 1x | 585,211 | 599.0 MiB | 599.0 MiB | 1,073 |
| 2x | 1,041,179 | 1,032.4 MiB | 1,032.4 MiB | 1,040 |
| 4x | 1,945,109 | 1,911.9 MiB | 1,904.8 MiB | 1,031 |

The driver samples the child's RSS every half second (`report.resources.samples`), and the curve is the same shape in
all three runs: 97 MiB at t=10 s, 438 MiB at the end of the 87 s replay, 599 MiB at the end of the run at 1x; 110,
867 and 1,032 MiB at 2x (its replay took 202 s); 131, 1,664 and 1,912 MiB at 4x (its replay took 283 s). Growth tracks
accepted events, and it does not come back
down: the peak and the final sample are the same number at 1x and 2x, and 7 MiB apart at 4x, after a 120 s drain with
no traffic at all. The server's pool (20 connections, `crates/server/src/main.rs:113`) and the backend count (24 at
the end of each run) were the same at every
variant, so a per-connection explanation cannot account for memory tripling between 1x and 4x. What it tracks, to
within 4%, is the number of events accepted.

This is a measurement of a process's memory, not a proven leak. The candidates the run cannot separate are: live
engine state per member; allocator retention (glibc handing arenas out and not returning them to the OS, which shows
as exactly this shape); and the read cache, which the peak phases warmed. Two of those three are harmless on a box
with headroom and one is not.

If it is live state or retained memory rather than page cache, the extrapolation is unwelcome. A reference month is
59.3M accepted events at 1x, 105.1M at 2x and 197.7M at 4x (extrapolated, linear in events, which is the relationship
the three runs show), and at the measured 1.01-1.05 KiB of RSS per event that is **roughly 59 GiB held at 1x, 102 GiB
at 2x and 190 GiB at 4x, all extrapolated on the same straight line**, on a plan the cost section prices with 4 GiB
of RAM. Tandem's server is a single long-lived process, so a 30-day uptime on that shape means either a restart
cadence, a memory cap with an OOM risk, or a plan sized for the held state. Nothing here says which; the longest run
is under 10 minutes and cannot see a curve converge.

Reproduction, and what would settle it:

```sh
# two runs of the same shape at different event counts, keeping the databases
./target/release/tandem-loadtest run --scale 0.01 --variant 1 --seed 20261206 --keep --out /tmp/lt-mem-1x
./target/release/tandem-loadtest run --scale 0.01 --variant 4 --seed 20261206 --keep --out /tmp/lt-mem-4x
```

```sh
python3 - <<'PY'
import glob, json
for out in ('/tmp/lt-mem-1x', '/tmp/lt-mem-4x'):
    d = json.load(open(sorted(glob.glob(out + '/*.json'))[-1]))
    r = d['report']['resources']
    print(out, 'accepted', d['derived']['events_accepted'],
          'peak RSS MiB', r['peak_rss_mib'], 'last sample', r['samples'][-1]['rss_mib'])
PY
```

Then, to separate allocator retention from live state: rerun variant 4 with `MALLOC_ARENA_MAX=2` in the server's
environment and see whether the plateau moves. A run that holds a flat event rate for an hour and keeps climbing is
accumulation; one that converges is cache warming. That longer run has not been done.

### 6. The replay is as concurrent as the member count, and the pool is 20 connections

This is the 503 finding from the measured results, stated as a bottleneck. The driver spawns one task per member and
paces each task's round at `members / requests_per_second` (`crates/loadtest/src/load.rs:1085-1097`), so at the
default `--backfill-requests-per-second 200` with 155 members each member starts a new round every 0.775 s and up to
155 ingest requests are open at once. The server answers them with a pool of 20 connections and a 10 s acquire timeout
(`crates/server/src/main.rs:113-114`), so 155 concurrent writes queue behind 20 slots. Nothing about the database is
the limit at this size: the same runs used at most 24 of the container's 100 `max_connections` backends.

The log says so directly. The 4x pass run with `--server-log` holds **1,234** slow-acquire warnings, waits of **2.01
to 6.99 s**, median 3.28 s, p90 5.71 s, p99 6.84 s. sqlx warns at its default 2 s threshold, and the lowest wait in
the file is 2.01 s, which is what "every wait over 2 s got logged" looks like. Not one line in that log is at error
level, and none of the 11,408 replay requests failed: those waits all ended in a connection.

The pass before it, same seed and same flags, reported **41** of those 11,408 requests as HTTP 503, carrying 6,880
events, 0.35% of the replay. sqlx logs nothing when an acquire times out and the handler maps the error to 503
(`crates/server/src/error.rs:72-80`), so the silence in the log is consistent with those 41 being timeouts rather than
a different database error, but it is consistency, not proof: the logged pass is the one that lost nothing. What is
solid is the pressure and its shape: 155 members, 1% of the reference population, are enough to drive the ingest path
into multi-second queueing at the timeout boundary, and of the three 4x passes two lost replay requests (24 whose
status was not recorded, then 41 recorded as 503) while the logged pass lost none.

```sh
# 1,234 waits over 2 s, the longest 6.99 s, in the kept log
sed -u 's/\x1b\[[0-9;]*m//g' capacity-runs/4x/server.log > /tmp/4x-plain.log
grep -c 'time to acquire exceeded slow threshold' /tmp/4x-plain.log
grep -o 'acquired_after_secs=[0-9.]*' /tmp/4x-plain.log | cut -d= -f2 | sort -n | tail -1
```

Two consequences for the deployment, both arithmetic on a constant rather than a measurement. First, the pool cap is
independent of population, so reference-scale 15,488 members do not get more parallel database work than these 155
did: they get a longer queue. At scale 1 the same pacing puts 15,488 requests in flight against 20 connections.
Second, `--backfill-requests-per-second` is the only knob in the harness that bounds in-flight ingest, and only one
pass ever kept a log: the 4x one, where the waits are present. Whether a slower replay makes them disappear, or merely
lengthens the queue, is unmeasured, so the 503 tail has not been separated from the replay's own shape. Both are worth
a run: raise `max_connections`, or pace the replay below the pool, and see whether the tail moves. If it does, this is
the first thing to change before any claim about reference-scale ingest.

### What the runs did not show as a bottleneck

- **The rate limiter held, and it held to the bucket.** The ceiling phase pushes one device as fast as it can. At
  1x it made 1,925 attempts in 13.3 s and 134 were accepted; at 2x, 23,851 attempts in 10.0 s, an order of magnitude
  more pressure, and 139 accepted; at 4x, 15,855 attempts and 139 accepted. All three are the per-credential bucket
  exactly (burst 120, then 2 a second, `crates/server/src/limits.rs:46-54`), so 1,791, 23,712 and 15,716 requests
  were refused, every one carrying `Retry-After: 1`, and the server stayed at p50 0 ms on the refusal path. The
  per-address bucket never fired, because everything came from one loopback address: the report says so rather than
  counting it as a pass.
- **No deadlocks, and the replay is nearly clean:** 0 deadlocks at all three variants, 0 timeouts anywhere, and 0
  HTTP errors in the 1x and 2x replays. The 4x replay failed 41 of 11,408 requests (0.36%, 6,880 events), which is
  the finding named below, not a pass.
- **The database never ran out of connections:** 24 PostgreSQL backends at peak against the container's
  `max_connections = 100`. The server's own side of that link is a different story, and it is the 503 finding above:
  its pool is capped at 20 (`crates/server/src/main.rs:113-114`), which 155 members at 4x were enough to make callers
  wait multiple seconds on, and one pass was enough to push past its timeout.
- **Cache behaviour was reasonable for a machine that small:** 98.5% (1x), 97.9% (2x) and 96.7% (4x) of block reads
  were served from shared memory, with `shared_buffers` left at PostgreSQL's 128 MB default. The 4x run also
  spilled: 483 temporary files and 2.32 GB of temp traffic, against 141 files and 709 MB at 2x and 19 files and 82 MB
  at 1x, which is the same finding as item 1.

## Many builders at once (8 December)

`tandem-loadtest concurrent` writes builders straight into a throwaway database, gives each some history, then has
all of them upload every 10 seconds (the recorder's interval) at 0.15 events a second each (540 an hour) for 120
seconds. The release server counts them as it goes.

```sh
tandem-loadtest concurrent --builders 1000 --history-events 540 --seconds 120 \
  --db-cpu-stat /sys/fs/cgroup/system.slice/docker-<id>.scope/cpu.stat --out run.json
```

Server settings such as `TANDEM_WORKERS` are read from the environment. All figures below are measured on one
12-core i5-12400F with 31 GB, with the generator, server and a stock PostgreSQL 17 container sharing it and other
programs running. Each row is one 120-second run, so treat small differences as noise.

"Delay" is how long the longest-waiting member had been due for counting (95th percentile of two-second samples).
The target is a visible figure within 30 seconds and a 95th percentile upload within 250 ms.

| Builders | History each | Workers | Counting | Counts/s | Delay p95 | Upload p50 / p95 / p99 ms | Server cores / peak MB | Database cores |
|---:|---:|---:|---|---:|---:|---|---|---:|
| 1,000 | 540 | 1 | full replay | 15 | 60 s | 3 / 30 / 642 | 0.31 / 57 | 0.75 |
| 1,000 | 540 | 1 | resume | 25 | 54 s | 3 / 22 / 489 | 0.27 / 56 | 0.78 |
| 1,000 | 540 | 2 (default) | resume | 45 | 30 s | 3 / 275 / 2,112 | 0.35 / 74 | 1.27 |
| 1,000 | 540 | 8 | resume | 98 | 4 s | 4 / 522 / 1,502 | 0.59 / 102 | 2.59 |
| 10,000 | 100 | 2 | resume | 46 | 106 s | 5 / 979 / 1,334 | 0.64 / 153 | 2.09 |
| 10,000 | 100 | 8 | resume | 72 | 103 s | 18 / 1,456 / 3,252 | 0.92 / 232 | 2.73 |
| 50 | 20,000 | 1 | full replay | 0.65 | 71 s | 3 / 7 / 21 | 0.93 / 929 | 0.08 |
| 50 | 20,000 | 1 | resume | 2.2 | 62 s | 3 / 8 / 15 | 0.68 / 896 | 0.13 |

The history is shorter at 10,000 to keep the database small, which flatters those rows. In every 1,000 and 10,000
run all uploads were accepted.

What this shows:

- **About 1,000 active builders with 8 workers** keep counts current. The default 2 workers do not.
- **10,000 active builders are not supported** on this setup. Uploads are taken at 1,500 events a second, but about
  1,000 counts a second would be needed and 72 were done. The process also needs
  `TANDEM_MAX_REQUESTS_PER_SECOND` above its default 1,000, which is exactly what 10,000 recorders send.
- **The upload target is missed under load**: p95 ran from 22 ms to 1.5 s. The server log shows commits stalling
  together, which points at the disk the database shares, not at processor time. That cause is not proven.
- **Long histories are the expensive case.** One full replay of 20,000 events takes about 1.4 CPU-seconds, one
  resumed pass about 0.3. A resumed pass still reads every event's identity, so its cost still grows with history.
- **Memory follows history size**, to about 900 MB for 20,000-event members, and is not given back (see bottleneck 5).

**50,000 builders** (8 workers, 20 events of history, request cap 10,000) collapsed: 27% of uploads were accepted,
the rest ended in transport errors, timeouts, 429 or 503, and the server logged the 20-connection pool timing out.
The generator itself used 2.7 cores and its latency figures run past its own 30-second timeout, so the run shows
only that this one machine cannot carry it, not where a real deployment would stop.

Not measured: separate hosts, a larger connection pool or tuned PostgreSQL, runs longer than two minutes, read
traffic during the load, and a learned model during counting.

### After storing credit by the hour and skipping unread experiments

Two changes, same day, same machine and harness:

- Stored credit is versioned by the **hour** instead of the day, so a recount rewrites only the hours that changed.
- The stored `learned-human-v1` experiment is computed only for members who opened an experimental figure in the
  last 14 days (`TANDEM_EXPERIMENT_DAYS`).

The load test's members never open one, so these rows include none of that work. A member who does look still costs
what they did before, and the first look after an absence forces a full replay.

| Builders | History each | Workers | Counts/s | Delay p95 | Upload p50 / p95 / p99 ms | Server cores / peak MB | Database cores |
|---:|---:|---:|---:|---:|---|---|---:|
| 1,000 | 540 | 2 (default) | 98 | 0.7 s | 3 / 7 / 314 | 0.36 / 63 | 0.50 |
| 1,000 | 540 | 8, first run | 98 | 3 s | 3 / 1,691 / 3,213 | 0.47 / 104 | 0.65 |
| 1,000 | 540 | 8, second run | 89 | 11 s | 3 / 3,750 / 8,509 | 0.27 / 129 | 0.59 |
| 10,000 | 100 | 8, first run | 162 | 49 s | 11 / 10,002 / 11,739 | 0.47 / 453 | 2.21 |
| 10,000 | 100 | 8, second run | 198 | 49 s | 9 / 988 / 1,549 | 0.91 / 173 | 2.56 |
| 50 | 20,000 | 1 | 4.5 | 11 s | 3 / 10 / 495 | 0.32 / 699 | 0.21 |

- **1,000 active builders now keep up with the default 2 workers.** About 100 counts a second is everything this load
  asks for.
- **10,000 are still not supported**, though counting is 2.7 times faster than before.
- **The upload tail depends on the shared disk.** Both 8-worker runs at 1,000 and the first 10,000 run coincided with
  other programs on the machine and commits stalling for seconds (the disk was 96% full). In the first 10,000 run
  that filled the connection pool and 9,981 uploads got 503; the second run accepted all of them. Those latency
  figures say little about the server either way, and the upload target stays unproven.

### After weighted credit and the model gate (9 December)

Weighted spans were stored and read in proportion that day, so the harness was run again to see whether counting
slowed. Same machine and harness, 1,000 builders with 540 events of history, the default 2 workers, 120 seconds, two
runs (other programs were running):

| Run | Counts/s | Delay p95 | Backlog peak / at end | Server cores / peak MB |
|---|---:|---:|---|---|
| First | 88 | 9.0 s | 812 / 246 | 0.37 / 73 |
| Second | 98 | 2.4 s | 283 / 46 | not recorded |

Counting throughput is at the earlier 98 a second in one run and 10% under it in the other, and the delay stays inside the
30 second target in both. The earlier table showed 0.7 s, and these runs spread from 2.4 s to 9 s, which is
the size of the spread this machine already showed between identical runs. So there is no evidence of a slowdown, and
no evidence of an improvement either. 10,000 builders were not re-run, and the conclusion above stands: not supported.

The size and speed targets for a model, measured on the tree `research/cycle.py` trained (106 trees, 23 features):

| Target | Measured |
|---|---|
| Model artifact under 256 KiB | 55 KiB for the tree, 145 KiB for the whole signed bundle (which includes 73 KiB of test vectors) |
| One update under 20 us | 0.54 us (`crates/inference/tests/speed.rs`, run with `TANDEM_TREE`, release build, 200,000 repeats on one core) |
| Per-member model state under 4 KiB, hot state under 32 KiB | Not measured. The tree holds no per-member state. What a member's checkpoint takes is a separate question this page has not answered |

A microbenchmark of one tree says the model is not the bottleneck. It says nothing about 10,000 builders, which depend
on counts a second, the shared disk and the connection pool, as above.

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

**How the pricing was run.** None of the three runs above passed `--prices`, on purpose: a load run measures the
system, not the vendor. Each artifact's `cost` block therefore holds `total: null` and lists all seven rates under
`missing`. The figures below come from pricing the saved artifacts afterwards, which is the same code path:

```sh
./target/release/tandem-loadtest cost --from /tmp/lt-ref/1x/run-1x-<timestamp>-lt_1x_01000.json \
  --prices crates/loadtest/prices.example.toml
```

Usage, each extrapolated to a reference month the way the table above says:

| Usage input | 1x | 2x | 4x |
|---|---:|---:|---:|
| vCPU-months of compute | 0.0025 | 0.0051 | 0.0095 |
| GiB-months of RAM (measured peak, unscaled) | 0.585 | 1.008 | 1.867 |
| GiB of database at the month's end | 68.1 | 119.9 | 196.6 |
| millions of statements | 34.3 | 89.0 | 191.8 |
| GiB-months of backups (one dump a day) | 215.6 | 389.3 | 724.8 |
| GiB of egress | 1.98 | 3.70 | 6.47 |
| monitoring units | 0 (not metered) | 0 | 0 |

The month those usages price:

| Component | 1x | 2x | 4x | From |
|---|---:|---:|---:|---|
| compute | $0.023 | $0.046 | $0.087 | vCPU-months x $9.18; RAM adds nothing at this ratio |
| database | $0.00 | $0.00 | $0.00 | rates are 0 for this shape, but see the two caveats below |
| objects (backups) | $1.596 | $2.881 | $5.364 | GiB-months x $0.0074 |
| egress | $0.00 | $0.00 | $0.00 | 2-6.5 GiB against a 19,073 GiB allowance |
| monitoring | $0.00 | $0.00 | $0.00 | nothing was metered, so nothing is priced |
| **total** | **$1.62** | **$2.93** | **$5.45** | `within_cap: true`, `unverified: "no invoice"` |

**What those totals are not.** They are the marginal cost of the work at list prices, and every one of them is
smaller than the price of the box the work sits on, because nobody pays for fractions of a vCPU. On the same cited
pages, the cheapest shape that could hold Tandem at all is a CPX22 (16.99 EUR = $18.35 a month) plus an Object
Storage bucket (6.49 EUR = $7.01 a month, 1 TB included, which holds the backups of all three variants), so
**$25.36 a month** is what the cited list prices add up to for a 1x-shaped month, and $39.94 if the month needs a
CPX32 (30.49 EUR = $32.93) instead. That is the number a plan-based estimate lands on; it is still a list price, not
an invoice.

**Two caveats that make the 2x and 4x database lines optimistic as printed.** The `$0.00` database rate is true only
while the month's database fits the plan's included NVMe, which is 80 GiB on CPX22 and 160 GiB on CPX32. 1x's
extrapolated 68.1 GiB fits with 15% spare. 2x's 119.9 GiB does not fit a CPX22 and needs the CPX32 step ($32.93 a
month, cited above). 4x's 196.6 GiB fits no cited plan, and Hetzner publishes no per-GiB rate for local disk beyond
a plan, so 4x's database storage is **unpriced, not free**: adding a volume price to `prices.example.toml` requires
a source line, and none of the pages read on 2026-12-06 gives one that fits. The same applies to the growth of that
number: 4x's 196.6 GiB is already close to the 90-day retention window's own estimate in section 18.1 (60-180 GB),
which means the spec's storage envelope is about as tight as this model's 4x case, and the model is 1.5x the spec's
event count.

**No claim about the cap.** The output says `within_cap: true` for the marginal arithmetic against the 500 USD cap in
`Tandem_PRD_TRD.md:104` and `:121`, and it says `unverified: "no invoice"` on every variant. The second field is the
one that matters here: this page does not claim the cap is met, or that section 18.2's 400 USD budget or Addendum
11's 475 USD envelope is met. `cost --invoices invoices.toml` is the only thing that clears `unverified`, and it
needs real invoice numbers from a real deployment, which nobody has yet. A reader who wants the cap closed needs an
invoice, a 30-day trial on a named plan, and a reference-scale run, in that order.

Two limits of this section are structural, not incidental. First, the model prices the work a month does, not the
machine it sits on: the compute line is CPU seconds, so a quiet month prices near zero even though a hosted
deployment holds a plan either way. On the basket above that floor is 16.99 EUR (18.35 USD) a month for one CPX22,
and the honest statement is that this benchmark does not establish how many plans a reference month needs.
Second, and decisively, `unverified: "no invoice"`: this repository has no hosting contract and no invoice, so the
tool prints the arithmetic and refuses the cap claim. I42 asks for "actual invoices and benchmark evidence"; only
the benchmark half exists.

### Recount wait and the evidence trigger (10,000 builders)

Same machine and harness as above, 100 events of history each, 8 workers, request cap 2,000. The machine was running
other things, and identical settings varied so much that only large effects can be read from these.

| Run | Length | Recount wait | Counts/s | Upload p50 / p95 ms | Oldest due p95 | Uploads refused |
|---|---:|---:|---:|---|---:|---:|
| with the upload trigger, run 1 | 120 s | 3 s | 346 | 6 / 1,214 | 30 s | 0 |
| with the upload trigger, run 2 | 120 s | 3 s | 269 | 7 / 792 | 34 s | 0 |
| trigger removed | 120 s | 3 s | 255 | 7 / 2,575 | 43 s | 0 |
| longer wait, control | 240 s | 3 s | 16 | 2,858 / 6,244 | 220 s | 471 |
| longer wait | 240 s | 30 s | 120 | 940 / 16,323 | 93 s | 19,910 |
| longer wait | 240 s | 60 s | 99 | 9 / 6,067 | 43 s | 3,941 |

- The evidence-revision trigger added by migration 0022 shows no cost above the noise.
- **The effect of `TANDEM_RECOUNT_SECONDS` is not established.** The 240 s control is far below the 120 s runs with the
  same wait, so these three rows say more about the machine than the setting.
- 10,000 builders are still not supported: the queue never empties and the upload tail is above a second.
