# Tandem agent-first: precommitted evidence fixtures

This is an independently hand-adjudicated **synthetic evidence** set, not a participant study or the bounty's scoring policy. Before checking any proposed scorer, the author fixed 20 cases with 11 expected outputs each in `gold.json` (SHA-256 `0c39e1a93367ee62b9096b5ebf00c5c2210755905b00d218514e2145894308c5`). The author had not read the scorer’s implementation. No logs, user text, prompts, code, URLs, names, or measured histories from real people appear here.

## Semantics

- The test window and all spans are half-open and use seconds. Span sources are fictional, assumed capable of asserting the *given* fact in the fixture. A real adapter may not have that capability.
- **Agent wall seconds:** union of all placed, positive-duration, directly observed execution intervals. This is observed harness/tool execution, not CPU utilization, unobserved wall time during an open session, value or user effort.
- **Run seconds:** add each scoped run's distinct placed duration. Overlapping subspans of the same run count once. Distinct concurrent workers increase this diagnostic without increasing wall seconds. The number of simultaneous runs is calculated on the same intervals.
- **Wait without work:** time with explicit waiting evidence and no concurrently observed execution in the measured scope. Neither waiting nor running is silently imputed across telemetry gaps. Neither means human attendance or absence.
- **Direct human points:** uniquely identified source-backed interface decisions, counted only if the point lies in the report window. A transcript role, automated approval, tool result or presence heartbeat is not an independently attested user decision. A point is duration zero by design; this is an evidence floor, not a recommendation to award zero credit for prompting.
- **Observed manual control:** union of synthetic source-certified positive-duration manual streams. For example, a held control directly observed by a local instrument is a different datum from a timestamped click or a browser tab being foremost. Real integrations that lack a positive-duration source must not claim that coverage. This does not measure attention or productivity. Concurrent controls allocated to two projects count once globally and the project attribution of the overlap is disputed, not awarded twice.
- **Unclassified durations** mean no accepted duration evidence on that axis. Machine and human are different axes, not mutually exclusive partitions. Unclassified human time is not evidence of absence; machine work without a human observation is not automatically “unattended.”
- **Clocks:** only exact synthetic anchors place intervals onto a shared clock. Unanchored spans may provide local monotonic duration but not global placement, concurrency or report-day membership. Report `unplaced_work_s` as an extra diagnostic over separately scoped local run/clock spans; it is not necessarily additional wall time or even in-window. Do not add it to the person's report.
- **Origins:** `origin,id` is a source-stable fact key (not just a run ID). A documented relay preserves original identity. Same short IDs from distinct origins stay distinct; conflicting payloads for one fact mark it unresolved. The fixture normalizer is deliberately small: fully qualified run and exact clock anchor provenance were hand-provided, not inferred from production.
- **Disputed facts:** conservative cross-transport normalization drops mutually inconsistent variants within a single fact key; counts are diagnostics, not authority over the current engine. Preserve the claims in a real audit trail. Exact alignment, reliable direct control spans, and original source ID continuity are assumptions here, not promises made by all adapters.
- **Out of scope:** no policy weights, automated project acceptance, awardable milliseconds, new official scores or claim to detect productive struggle. Two traces with the same observations and drastically different real user behavior are intentionally indistinguishable.

## Files and reproduction

- `gold.json`: exact observable inputs and independent per-case judgements. Only `trace`, `window`, and optional `clock_to_global_offsets` may reach an estimator. The scenario narration in `adjudication` includes hidden story labels for exposition and must never reach it.
- `normalized.json`: same frozen cases projected into the candidate ledger's normalized millisecond schema, with six comparable metrics. Point identity, receipts and clock uncertainty cannot be tested against the ledger alone; those tests belong to the normalization stage.
- `verify.py`: standard-library checker. `python3 verify.py` checks every original, reverse, replayed and randomized-relay ordering. `python3 verify.py --emit-normalized normalized.json` re-exports the transfer file. A discrete one-second oracle and a signed-endpoint sweep both agree with the 11 manually frozen expectations for 20 cases × 35 replay histories. Both share a deliberately test-only input normalizer; agreement on these selectors is not independent source integration coverage.
- Synthetic outcomes are integrity checks, **not** time-tracker accuracy, a benchmark win against another product, proof of anti-abuse, certification of monitoring completeness or evidence that the same results hold after real installation.

## What the tests make visible

| Situation | What the instrument can say | What it cannot say |
|---|---|---|
| One root and three children | 135 distinct run-seconds occurred during 75 wall-seconds. | 135 seconds of a person's project time. |
| Two devices, overlapping claimed controls | 20s A-only, 5s B-only, 10s overlap, 35s globally. | How to split disputed 10s between projects. |
| One precise steer versus six | 1 versus 6 observed decision points, same 80 execution seconds. | Which operator learned more or was more productive. |
| Read silently versus step away | Identical observations: 2 decisions; 20s execution; 60s waiting; no confirmed manual interval. | Whether the person spent the silent time reading. |
| Device comes back online | A 40s recovered local span overlapped 5s of an already seen span, so +35s global execution. | That receipt time equals occurrence, or that an unanchored run is extra time. |
| Two traces explicitly document the same emitted event | Two transports, one fact when original source identity is preserved. | That any events merely close in timestamp are identical. |
| Three distinct human input modalities | Direct decision facts can be represented without scraping what the person typed. | Continuous attention, job quality or skill. |

The next meaningful test is a blinded, consented and cross-device paired session with actual compatible CLI/web/headless adapters. Publish coverage/abstention and error by source, clock regime and modality rather than inferring real-world accuracy from this suite.
