# Tandem: real-stack capacity and review changes

This round targets the actual service, not synthetic streams alone. Nothing here was deployed. Official hours and approval rules do not change.

## What changed

- **Ingest:** PostgreSQL now resolves only the distinct project IDs mentioned in an upload and still checks device ownership and project ownership. A batch mentioning no project does not query projects. In a Postgres 17 fixture with 40,261 projects, a three-reference upload for a 256-project member returned **one relevant UUID instead of 256**. The local synthetic plan touched **7 instead of 297** blocks. That compares the lookup alone, not the upload route. [Raw fixture counts](project-lookup-results.json).
- **Review:** The service can stop searching after three qualifying intervals, without changing which intervals it selects. A 12,000-interval fixture with one eligible interval per hundred checked **201 instead of 12,000**; late or absent matches still required the full pass. The sample is not a fraud score. [Selection fixtures](sampler-cases.csv).
- **SDK and owner:** The new read helper binds the request, measurement, project, and pinned revision to the existing grant. It distinguishes unsupported from zero, and withheld findings from a disclosed empty list. It performs the same audited GET; it does not reduce the server response or add new permission. The legacy raw `coverage.seconds_total` is still numeric for compatibility; read the canonical nullable pinned summary instead. The owner screen distinguishes standard evidence, temporary extra access, and actual reads. Denying a request does not wipe data an app already exported. An overlapping calendar date is not evidence of overlapping credited time; the sample organizer does not claim to detect duplicate allocations.
- **Load measurement:** It now counts scheduled work, distinct sending identities, acknowledged work, and independently counted stored rows. It includes time spent waiting to send, reports no measurement for persistent sockets, and marks gaps in queue sampling rather than hiding them. See the [runbook](RUNBOOK.md).

## Target and acceptance

Ten thousand simultaneous active builders at the current cadence is about **1,000 uploads/s and 1,500 events/s**, not 10,000 continuously open sockets. The headroom target keeps those users and their 10-second send interval, increasing offered events to **2,250/s**. This does not attest to 50% more requests/s or users. A separate persistent-connection, reviewer-read, and reconnect mix is required to sign off on the full service.

The earlier [real-stack load results](../../docs/capacity.md) missed the 250 ms upload target: at 10,000 active simulated builders, two 120-second runs accepted all requests but measured 792–1,214 ms p95 and roughly 30–34 seconds p95 oldest due work. The [capped Nest emulation](../../docs/nest-capacity.md) instead refused about 70% of its uploads. These were not measurements of a deployed Nest server. Raising a rate limit is not an improvement by itself, and this change does not raise it.

## Next feature round

1. **Compare pinned figures with explicit scope.** The offline [prototype](revision-compare.mjs) compares only two independently authorized, compatible records for one subject, project, window, policy, and exact measurement definition. It preserves limited coverage and never converts a missing baseline into zero or deletion. It is not wired into the API. Test a counterbalanced human pilot on time to the correct explanation and errors on legitimate holds before claiming reviewer savings.
2. **Coalesce a bounded dirty frontier.** Resume only where complete carry-forward state is available with parity against an independent full rebuild. Fall back on late/retracted events, incompatible policy changes, or unknown boundaries. Test debit/credit equality and immutable old revisions before exposing it.
3. **Show source coverage before flags.** Mark where a client can establish an observation and where it cannot; give one reason and relevant interval for a review. Audit a random sample of unflagged as well as flagged cases, and count legitimate minutes held, correct reviewer decisions, and appeal reversals. No fraud-reduction percentage is supported by the synthetic fixtures.

## New real-stack diagnostic

![Planned requests, attempts and batch responses from the debug diagnostic](baseline-10k.svg)

[Raw 10k baseline](baseline-10k-debug.json): one 20-second unoptimized debug run with the previous server, default settings, no seeded history and concurrent build/test activity on the same host. It is a pressure check, **not a pass or a matched app speed comparison**.

- 20,000 requests across 10,000 scheduled builders; only 3,908 attempted from 3,644 builders. 219 builders fully acknowledged the planned workload.
- 3,091 of 30,000 scheduled events acknowledged; 3,106 new rows committed. The gap is ambiguous after failed or timed-out acknowledgments, not proof data was lost or double-counted.
- 1,008 request timeouts, 244 HTTP 503s, 35.27 s successful scheduled-to-ack p95, and 1,208 due at the end. The server logged database connection-pool acquisition timeouts for the 503s; the underlying cause still needs isolated measurement. The benchmark did not observe a full drain. Only five queue observations were recorded by this early driver.
- The run did not maintain the planned load, did not measure persistent sockets, and did not prove production capacity or pricing. Repeat on an otherwise idle host in release mode, using the same final driver at both rates. Sustained exact event identity, actual visible updates, read tails, recovery after lost acknowledgments, and headroom remain required.

The [candidate integration smoke](candidate-smoke-debug.json), on a 100-builder synthetic run with the completed driver, verified all **190 planned events** were acknowledged and persisted across 100 senders (zero mismatched counts). It **did not pass the speed or queue gate**: scheduled-to-ack p95 was 9.86 s on the shared debug host during test compilation. The workload was not ramped up on this result. This is a correctness check, not a controlled comparison between build versions.
