# Recount queue index experiments

## Current worker

Migration 0033 adds an index on `(due_at, user_id)`. A worker now tries advisory locks in that order
and stops after one success among the first 32 eligible members. It reads the queue sequence again under
the lock. Uploads can still advance that sequence while work is being counted.

With 10% due and the first candidate free, PostgreSQL 17 fetched one heap row through the index on
both 1,000 and 10,000 fresh queue rows. Without the index, it scanned the table and sorted eligible
rows. This measures the claim query alone. Upload latency also includes the cost of maintaining the
index and waiting for durable commits.

Nest restarts the API to apply migrations before accepting requests. The index is created transactionally
on the queue during that restart. For a rolling deployment, allow for a write lock on `dirty_users` or
schedule a maintenance window. A cancelled migration rolls back the index and its migration record together.

## Original worker through migration 0030

On the original worker, picking the next 32 members due for a recount can mean reading every queued member. Would an index on the deadline help? **On a 10,000-row queue it changed the read plan substantially. On a 1,000-row queue it doubled buffer visits in one realistic distribution, and it made writes costlier.** We did not enable it, change anyone's hours, or verify a server speedup.

## Reading the queue

PostgreSQL 17.12, baseline migrations through 0030. We executed the exact worker query with normal planner settings and captured `EXPLAIN (ANALYZE, BUFFERS, TIMING OFF)`. “Blocks” below counts shared-buffer visits at the root of a plan, **not** unique disk reads or elapsed time. The test churns the queue and does not assume pages are marked all-visible.

| Queued | Already due | Baseline blocks | With deadline index | What changed |
|---:|---:|---:|---:|---|
| 10 | 0 or 10 | 1 | 1 | Both used a sequential scan. |
| 1,000 | 100 | 8 | 16 | The index avoided scanning all rows but visited more buffers. |
| 10,000 | 0 | 74 | 2 | No due member can be found without examining the table in the baseline; the index went straight to the empty range. |
| 10,000 | 100 | 74 | 34 | Same first 32 IDs, without scanning 9,900 not-yet-due rows. |
| 10,000 | 10,000 | 74 | 34 | Same first 32 IDs, without feeding 10,000 rows into top-N selection. |

All fixture deadlines are distinct. Ties in the production `ORDER BY due_at` have no guaranteed order. Neither version grants time or treats an overlap as suspicious.

A covering `(due_at) INCLUDE (user_id)` index provided no additional benefit on this newly written heap: when 32 members were selected, it still performed 32 heap fetches. At 10,000 rows the narrow index occupied **240 KiB**, versus **416 KiB** with the extra column. Vacuumed or differently clustered production pages can behave differently.

## Writing the queue

The table below is PostgreSQL's reported write-ahead log (WAL) **bytes over 32 committed statements of each kind**, interleaved over the same synthetic histories, not data volume sent over the network. No full-page images were emitted by those statements in this fixture. A fresh run in another environment can have different WAL, cache and vacuum behavior.

| Operation | Baseline WAL bytes | Narrow-index WAL bytes |
|---|---:|---:|
| First enqueue for a new member | 6,624 | 8,672 |
| Bump `seq`, distinct resident members | 7,472 | 8,496 |
| Bump `seq`, same hot member repeatedly | 5,295 | 5,359 |
| Change the deadline for a retry | 6,796 | 13,188 |
| Worker clears the matching generation | 1,952 | 1,952 |

Deleting now does not make vacuum free later. Building the narrow index concurrently on this disposable cluster produced a valid, ready 245,760-byte index and advanced the cluster WAL position by about 201 KiB. This small uncontended build is **not** a deployment-time estimate.

## Replay and decide

[Raw plans, write counts and build measurements](queue-index-experiment.json) · [Runnable fixture](queue-index-fixture.py)

The script requires Python 3, PostgreSQL with `initdb`, `pg_ctl`, the bundled `btree_gist` extension, and system `libpq`. Run as a non-root account from a copy of this repository:

```sh
python3 research/scale-validation/queue-index-fixture.py --pg-bin "$(pg_config --bindir)" > queue-index-local.json
```

For a relocatable PostgreSQL distribution, supply `--pg-lib /path/to/its/lib` if needed. The script starts its own password-protected clusters on loopback, uses made-up identities, accepts no existing database address, and removes its clusters. It makes no requests to Tandem.

**Decision gate:** before adding any migration, alternate identically configured **release-server** runs with and without the narrow index. Include small, large, mostly-future and continuously rewritten queues; check request tails, accepted event identities, queue ages, time to drain, WAL and vacuum. Keep it out if reduced queue reads do not pay back the added writes or if smaller queues regress. The main ingestion change does not need this index.

If a later deployment adopts it, use a separately reviewed nontransactional `CREATE INDEX CONCURRENTLY` migration and application-specific rollout/recovery policy. A cancelled concurrent build can leave an invalid index. Check `pg_index.indisvalid` and `indisready` and the migration record; do not let `IF NOT EXISTS` silently bless a failed build.
