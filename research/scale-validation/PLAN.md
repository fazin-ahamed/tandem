# Tandem real-stack capacity and review plan

Two design rounds: map production-facing paths and historic results; then freeze independent performance, consent, and reviewer gates. The work uses synthetic identities on an isolated loopback app and PostgreSQL, never public traffic or production telemetry.

1. Instrument the existing Rust load driver, then test the current server at the recorder cadence. Count authenticated senders, offered requests/events, durable rows, scheduled-to-ack, errors, queue age and drain separately. Do not label independent HTTP workers as established sockets.
2. Bound uploaded project lookup by actual requested IDs, without changing validation, device locks, authorization or accounting. Run a DB-backed correctness fixture and measure the changed query.
3. Make fraud review explain missing data and exact scope. Keep no-evidence and calendar-only overlaps away from automatic decisions; compare sample output before and after.
4. Make the existing read grant usable from a typed reviewer SDK and align owner consent copy. Do not call visibility an actual read or treat expired consent as evidence.
5. Measure baseline and candidate with the same private test settings. At 10,000 senders and a 10 s cadence, nominal traffic is 1,000 requests/s and 1,500 events/s. Increase to 2,250 events/s on the same users and infrastructure. This is not 15,000 users, a guarantee about persistent SSE connections, or a production capacity claim.
6. Prototype one reader-facing improvement. Stop when evidence is no longer moving; leave proven regressions, unsupported coverage, and the next test explicit.

For a full capacity pass: no unexplained loss or duplicate commits, stable queue, normal-batch p95 ≤250 ms, hot-read p95 ≤300 ms, and correctness-visible within 30 s. Measure generator, server and DB separately, alongside connection, ingest, and read workloads. Smaller runs and partial results cannot satisfy the target.
