# Nest capacity

These numbers come from an **emulation**, not from Nest. The test ran in a Docker container limited to 2 CPUs and 2 GB of
RAM with PostgreSQL tuned as on Nest (`deploy/nest/postgresql-tandem.conf`), on a faster desktop disk, with the load
generator on the same box. They show how the software scales and where its own limits are. They do not prove the Nest
host, whose disk, CPU contention and neighbours were not measured. **No load test has been run on the real Nest**: that
needs an administrator's permission (the Nest rules forbid interfering with shared resources), and none was asked for
yet. The same `tandem-loadtest concurrent` command (built in CI, not shipped in the Nest bundle) can be run there once it is granted, starting at 100 simulated users.

Each simulated builder sends one event every 10 s (0.1 requests per second) after a history of stored events. Settings:
`TANDEM_WORKERS=2`, `TANDEM_DB_CONNECTIONS=12`, `TANDEM_MAX_REQUESTS_PER_SECOND=300`.

| Simulated users | History per user | Events accepted/s | Ingest p50 / p95 / p99 (ms) | Rejected (429) | Accounting backlog peak | Oldest-due delay p95 (ms) | Server CPU (cores) | Server peak RSS (MiB) | WAL written | DB size |
|---|---|---|---|---|---|---|---|---|---|---|
| 100 | 540 | 14.9 | 3.9 / 6.9 / 9.6 | 0 | 7 | 424 | 0.07 | 30 | 119 MB | 93 MB |
| 500 | 540 | 75 | 3.8 / 7.3 / 364 | 0 | 65 | 497 | 0.26 | 30 | 570 MB | 414 MB |
| 1000 | 540 | 150 | 3.3 / 9.2 / 67 | 0 | 145 | 518 | 0.46 | 32 | 1176 MB | 831 MB |
| 5000 | 60 | 451 | 1.6 / 12 / 30 | 17,801 of 44,998 | 448 | 801 | 0.39 | 21 | 889 MB | 597 MB |
| 10000 | 30 | 447 | 0.1 / 4.2 / 24 | 62,795 of 89,993 | 277 | 557 | 0.35 | 22 | 889 MB | 604 MB |

Reading it:

- **Up to 1000 users everything was accepted** (every request answered 202, no missed samples, no deadlocks, no temp
  files). Reconciliation lag (oldest due account waiting to be counted) stayed under about 0.5 s at p95 and 1.4 s at p99.
- **The ceiling at 5000 and 10000 users is the configured request limiter, not hardware.** With `TANDEM_MAX_REQUESTS_PER_SECOND=300`
  the server answered about 300 requests a second and returned 429 to the rest, while using about 0.4 of 2 cores and
  about 22 MiB of memory. The sustainable figure with these settings is therefore about **3000 users** at one event per 10 s
  before clients start being rejected. Raising the limit would move the ceiling; how far was not measured, because the
  next limits (PostgreSQL write rate and the accounting workers) were not reached in this run.
- **5000 and 10000 used a shorter stored history** (60 and 30 events per user instead of 540) so the database fit the test
  disk and the run stayed short. Their database and WAL figures are not comparable to the smaller runs. The 10000 run took
  79 s to backfill its history alone, and the 5000 and 10000 runs show that the request limiter, not storage, decides.
- **Memory** is small and flat (about 30 MiB for the API). PostgreSQL's 256 MB shared buffers and the OS cache are the real
  memory use, and the 2 GB allocation (plus 512 MB swap) was never close to pressure.
- **Storage:** roughly 1.5 KB per stored event including indexes (831 MB for 552,000 events). Production today is 24 MB
  for 4,584 events. On the 16 GB disk, with about 4 GB kept for the operating system, WAL (1 GB cap), local backups and
  releases, the database can hold about 5 to 6 million events before the disk monitor's alert threshold matters.
  `tandem-diskwatch` alerts before that, and the off-site budget alert fires at 8 GiB of backups.
- **WAL** is the biggest write cost: about 1 GB for 12,000 accepted events plus a 540,000-row backfill. Steady ingest
  alone writes far less. `max_wal_size` is 1 GB, so checkpoints, not disk, absorb it.

Real production today is one device and one identity, far below the smallest row above.

## One member with a long history

The rows above use short histories, and they missed this. On 2026-12-28 the real server stopped answering for about 16
hours. One member had 75,207 events, and each hourly full replay left its memory with the process until the service
passed its 700 MiB soft limit and was throttled to a stop.

The same size of history, made up and spread over a month, on a desktop (six or more full replays in a row):

| | Kept after a replay | Highest during a replay |
|---|---|---|
| Before | 567 MB, growing past 1 GB | 964 MB, growing to 1,370 MB |
| After | 47 MB, flat | 694 MB, flat |

On 2026-12-30 PostgreSQL did the same. Storing a 4 MB result leaves 60 to 70 MB in the connection that stored it, and
six such connections with the server at 450 MB filled the 1,024 MiB limit for 20 minutes. A connection that stored a
large result is now closed, and PostgreSQL has the same allocator settings as the server.

On 2026-12-31 a tool-heavy replay exposed another peak. The stored shadow pass now groups observations in place
and releases the original events, except for feature records, before building the graph. Checkpoint reads decode
directly into the stored type. The service still checks PostgreSQL on every health request.

In an isolated Linux debug test with 100,000 synthetic events (1,000 runs, 48 tool calls per run), peak RSS
for the shadow pass fell from 580.6 MiB to 307.4 MiB. This measures the test process, including the input events.
PostgreSQL, HTTP requests and simultaneous workloads are outside that measurement. Full replay memory still grows
with history. To repeat it, run the test binary printed by Cargo under GNU time with the server allocator settings. Set `SHADOW_TEST` to that executable path.

```sh
cargo test --locked -p tandem-server --test shadow --no-run
MALLOC_ARENA_MAX=2 MALLOC_TRIM_THRESHOLD_=1048576 MALLOC_MMAP_THRESHOLD_=262144 \
  /usr/bin/time -v "$SHADOW_TEST" --ignored --exact profile_tool_history
```

## What is not measured

- The real Nest disk, CPU sharing, and network. Do not quote these figures as Nest figures.
- Sustained hours: runs were 90 to 120 s plus backfill. Retention and the 15 minute worker were run as part of the server
  but not for hours.
- Limits above 300 requests per second.

## Repeat on Nest (after administrator permission)

```
tandem-loadtest concurrent --builders 100 --seconds 90 --history-events 540 --server-bin /opt/tandem/current/bin/tandem-server   # copy the tandem-loadtest binary over first --out c-100.json
```
Run it against a throwaway database (`TANDEM_LOADTEST_DATABASE_URL`), never the production database, with `nice -n 19`,
and stop at the first sign of pressure on shared resources (`tandem-diskwatch` and `journalctl -u tandem-server`).
Repeat at 500, then 1000, and stop there unless the administrator agrees to more.
