# Tandem benchmark gates

Optimize money, CPU time, and human attribution separately. A faster function is not evidence of lower laptop battery use, lower hosting bills, or more accurate credited time. Use matched builds and preserve both the fast cases and the adverse controls.

| Question | Measurement | Required control |
| --- | --- | --- |
| Does the tray read faster? | Start the actual recorder's widget CLI with a synthetic SQLite journal and check output, elapsed time, CPU time, and peak RSS. | Empty, ordinary, dense, nearly all recent, and retained history. First schema upgrade is separate from steady state. Clock fields may vary; verify them and compare everything else exactly. |
| Is reconciliation cheaper? | Measure a full policy batch, including canonicalization, cutoff, and every input/output digest. | Compare all ledger fields to independent single-policy runs. Include conflicting IDs, duplicated deliveries, identical timestamps, and late arrivals. |
| Do idle webhook workers do less? | Count actual claim statements and row updates in PostgreSQL. | Two concurrent workers must not claim the same delivery; due order, leases, retries, and inactive endpoints need verification. Query count is not a hosting-cost estimate. |
| Do hook delays leak into future calls? | Check the extractor deadline and whole-hook percentiles separately. | Measure feature coverage and core event delivery alongside latency. Use a controlled blocked worker to test the next call rather than sleeping. |
| Does the mobile timeline render less work? | Measure the time to frame, sum, and bucket the same segment list. | Compare the full projection, including additive overlaps, partial final slots, and DST-sized local days. This does not include DOM rendering or network calls. |

To reproduce the mobile projection benchmark (Node 24):

```sh
git show <baseline-sha>:apps/dashboard/src/lib/timeline.ts > /tmp/tandem-baseline.mts
node scripts/bench_timeline.mjs /tmp/tandem-baseline.mts
```

The script uses the production helper for the candidate and the supplied baseline, validates the outputs, warms both paths and alternates timing order. Each round contains several repetitions; use separate process sessions if comparing noise across CPU configurations. Keep wall time and user/system CPU separate on the recorder and distinguish first process, first database open and eviction of file caches.

## Productive struggle is not agent duration

A useful failure, abandoned hypothesis or carefully chosen verification can be productive without adding a minute. Preserve the difference between an observed decision, an observed check and an inferred duration. A tool's exit code says something about the check, not who understood or fixed the problem. Focus, heartbeat density and number of agents are not independent evidence of a person's attention. Don't interpret missing data as absence or use live receipts as a research target.

For an accuracy comparison, freeze the features, the outcome rubric, and the threshold **before** evaluating; split by builder and project, not by neighboring clips from the same session. Blind the reviewers to the product; compare error at matched coverage and report abstentions and errors separately for quiet reading, interrupted work, accessibility, and remote/under-instrumented tooling. Synthetic identical-trace counterexamples can disprove an attribution claim, not establish real-world superiority. Collect only consented, minimally identifying evidence; do not send raw prompts, screenshots, or recordings into public benchmark artifacts.

There is no claim of a threefold overall lead absent matched real-device timings and held-out attribution evidence. See [productive struggle](productive-struggle.md) for the signals the current dashboard actually uses.
