# Tandem: productive struggle, without made-up minutes

**What changes for a builder.** The local explanation can say which scoped decision was recorded: for example, reject a proposed revision, request a specific test, or revise an approach. A decision can be shown even if the test fails or its result isn't known. A complete agent run does not assert complete human coverage. The display keeps three different things separate: direct human interaction windows, agent and tool activity, and missing information. It cannot measure thought or infer time between decisions. The existing official scorer, balances, dashboard, and deployment are unchanged.

**What changes for a reviewer.** Project, question, exact revision, referenced check or proposal, and the builder's stated purpose are shown together. A failed tool is not a failed session or a claim about the person's effort. The draft does not link a generic machine failure to a named check without an independently established correlation. Nothing here automatically awards, holds, or deducts minutes. The source aliases in examples are synthetic. The allowlisted JSON shape does not anonymize arbitrary caller-provided identifiers. The fixture-owned attribution interface is not a live consent or identity verifier; CLI terminal imports cannot invoke it. No real reviewer or telemetry was used.

## Accuracy and supported inputs

- Fixed a reproduced bug in the preceding draft: two installations both naming their clocks `local/one` now each keep an independent tool-time total. Overlapping operations on one clock still union once. Independent clocks never imply simultaneous human time.
- For supported bounded interaction windows, allocate only the exclusive time to each project. Shared overlap counts once globally within one attested clock and is left unallocated by project. Separate clocks must never be supplied to the same sweep. When all coverage is unavailable or filtered, the explanation reports null, not zero work. A scoped capture gap cannot be overridden by a different project's valid evidence.
- Exact normalized retries are idempotent; conflicting versions are excluded without penalizing a builder. This is not end-to-end deduplication of delayed native callbacks. If a raw provider frame lacks proven delivery identity, the previous observer can still abstain on a duplicate-looking event rather than guess. No assertion of native replay parity.
- Pi: native successful and failed reads both passed again in [the new native Pi run](native-pi-results.json) using a scripted loopback provider. Only machine evidence is imported. Codex: app-server protocol fixtures include tool and approval waits but do not prove a native end-to-end model turn or human timing. IDEs, the production dashboard, user studies, and real deployments are outside this prototype.

## Performance

![Matched median time, old comparator and new](performance.svg)

Run on the Dot Cloud with Node 24.24.0. Both sides received the same synthetic events; each scenario used 40 alternating paired measurements, each averaging three calls, after four warm-up pairs. [Raw pairs and workload details](benchmark-results.json).

The first metric is the existing research lifecycle projector with versus without cached sort keys **after applying the same clock correctness fix on both sides**. For 3,456 receipts (1,536 operation pairs plus retransmits), median calculation time was **48.22 → 39.08 ms** in the recorded run. At 1,152 receipts it was **9.88 → 7.29 ms**. Small lanes use the previous sort path. Small-case p95 varied and was worse in one recorded 144-event run despite its unchanged sort path; there is no general tail-latency claim. Shared-machine p95 is a percentile of 40 three-call measurements, not production request latency.

The separate interval calculation took **0.06–0.74 ms median** across the five synthetic workloads. It matched an independent rescan reference on **60 exact workload comparisons** and a separate millisecond oracle on **2,304 tested variants**. The independent rescan is not an older Tandem version. These numbers do not establish product-wide speed, RAM savings, real-world scoring accuracy, or that Tandem beats Kairos or Hindsight. No 10,000-user or cost claim.

## Reproduce
```sh
node research/productive-struggle/preview.cjs --demo
node research/productive-struggle/preview.cjs --terminal research/terminal-pilot/native-pi-negative-evidence.json
node --test research/productive-struggle/*.test.cjs research/terminal-pilot/*.test.cjs research/terminal-pilot/test-*.cjs research/agent-first/test-*.cjs
node research/productive-struggle/bench.cjs --correctness-only
```
To reproduce the matched baseline, extract `research/agent-first/lifecycle.cjs` from parent `8cce9810398a1c452694c7871f2932b2cba5a994` and apply only the installation clock key and output change (not cached sorting). Pass that local module to `bench.cjs --lifecycle-reference FILE`.

## Review and next gate
[Round log](PLAN.md). Three implementation streams and three independent reviewers worked through the design, source and measurements. Fifteen scoped passes are not fifteen deployments. The council rejected attributing idle-looking time, trusting terminal choices from imported records, reporting numeric zero for unknown human time, and showing receipt-level microbenchmarks as app performance. The remaining work is a real owned-input capture that preserves opt-in and accessibility, followed by a consented pilot that separately measures attribution accuracy, unknown coverage, and the time a reviewer actually needs to make a correct decision. Pi and Codex should use matched real sessions before claiming cross-harness parity.
