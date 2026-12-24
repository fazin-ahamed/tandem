# Tandem, built around agent work
**What changed, who benefits, and what still needs to ship** · December 21, 2026

## The decision

Make the agent run, not the editor, the center of the work timeline. Separate three questions: **What did the person demonstrably do? What did the agent demonstrably do? What can't the tracker tell?** This addition is runnable shadow research and a headless replay adapter, not a new rule for official hours. No production paths import it.

Today Tandem already has terminal hooks, server replay checkpoints, and consented organizer evidence. The gap is what those hooks prove. The pinned recorder folds child activity into the parent and can infer a human approval from unrelated desktop input before a tool finishes. Some harnesses do not emit actual liveness. Treating elapsed time as execution or a later click as proof of steering would make a slicker dashboard but a worse tracker. [Recorder source](https://github.com/fazin-ahamed/tandem/blob/be3fbd313a495288eb5903ee2312fad5d4b2f0f0/crates/daemon/src/observe.rs#L980-L1258) · [Harness matrix](https://github.com/fazin-ahamed/tandem/blob/be3fbd313a495288eb5903ee2312fad5d4b2f0f0/docs/harness-matrix.md) · [Organizer kit](https://github.com/fazin-ahamed/tandem/blob/be3fbd313a495288eb5903ee2312fad5d4b2f0f0/docs/organizer-kit.md)

| Before | Change in this PR's shadow path | Why a person would care |
| --- | --- | --- |
| A run is often the only story | Separate sessions, activations, tools in flight, waiting and uncovered gaps | A terminal or headless user can see a useful sequence without installing an editor plugin. |
| Parallel activity can look bigger than elapsed time | Keep per-run work and their wall-clock union separate; no cross-device merge without comparable clocks | Running eight workers doesn't make the builder appear to have worked eight times longer. |
| An approval-like callback can look like a human decision | Bind an explicit, supported UI action to the exact proposal/check; keep other events circumstantial or unknown | A thoughtful redirect still shows up when a check fails, without claiming the person wrote the fix. |
| Many bookkeeping notices can concern one issue | Correct only mechanically proven redundancy in the experiment; group the remaining disputed windows without dropping evidence | A reviewer examines one issue, and unaffected minutes stay separate. |

![Agent time, summed worker time, and observed human duration are different measurements](charts/evidence.svg)

## What productive struggle should mean

**Evidence that a person took responsibility for a particular problem: framing it, making a consequential decision, checking an outcome, or revising the approach.** This is a record of participation, not a measure of effort, talent, or time spent thinking. A clear first attempt with one well-aimed steer counts as evidence, just as a thoughtful retry does. Back-and-forth for its own sake earns nothing. An unsuccessful or abandoned check can still evidence the decision to test. Quiet review, planning away from the keyboard, or alternate input without supported capture must not be called inactivity or suspicious.

- One receipt shows an **action point**, such as rejecting revision A. Consequence is recorded only when a versioned proposal or verified requested check links to it. Display **D of E observed requests with a bound decision** by supported capability, not a universal productivity percentage. A genuine unsolicited steer can appear separately.
- For a reporting window, keep **H = union of independently bounded human intervals**, **A = union of positively observed agent activity**, and **W = explicit waiting**, plus unknown coverage. Separately report summed worker runtime. A paired command start/end only proves a **tool-in-flight window** in the replay adapter; it is not positive execution evidence for A.
- Conditional delegated time is an optional *research* policy: intersect positively observed agent work with a run/project-bound delegation receipt, remove overlap already assigned to bounded human work, and cap the weighted union once per person and canonical day. The reference integrates at integer time precision with prefix rounding so a filter, midnight boundary, or more workers cannot refresh the allowance. Conflicting project attribution abstains instead of choosing a winner. Default experiment allowance is **zero**. Editor presence is descriptive only: turning off the editor cannot raise anyone's allowance.
- Consent and collection status travel with the evidence. Reviewer copy says **“human duration not observed”**, not “no human work.” Never use screen capture, prompt text, a green test, token count, or inferred intent as a shortcut to human credit. The reference examples are not classifiers of actual builders.

**Example:** You ask a terminal assistant to change its approach. Three child tools overlap, one waits, and a check fails. Tandem can show the redirect, overlap, wait, and failed check as distinct facts. In the frozen example, 135 summed worker seconds fit within 75 elapsed agent seconds, and no human duration is proved. The old and new traces for quiet reading versus stepping away are observably identical. Neither should be assigned a different label.

## What runs today

The [headless replay adapter](headless.cjs) reads just one explicitly supplied timestamped Codex exec JSONL invocation. It takes documented turn and tool boundaries, aliases the IDs locally, and emits neither prompts, commands, output, paths nor reasoning. It reports zero *observed human action points* because this interface cannot prove any. The paired duration is measured on receipt, not a provider clock. It does not run an agent, inspect another session, register a hook, reconstruct remote CPU time, or retain raw captures. [Codex JSONL format](https://learn.chatgpt.com/docs/non-interactive-mode#make-output-machine-readable)

The [lifecycle projector](lifecycle.cjs) pairs only within its installation, session, activation, operation and epoch. Exact redelivery is idempotent; contradictory identities abstain. Open or malformed evidence is separately counted. Native interactive providers still need a capture boundary with trusted capabilities, explicit consent, scoped aliases and a restart-safe cursor. A caller-set “explicit” marker by itself is not identity proof; the shadow capability registry assumes trusted local normalization.

The next adapters should be Claude Code child/tool lifecycle and Codex interactive app-server; OpenCode v2 also documents relevant events. A child may reactivate and share a provider ID, and an approval request can resolve automatically. The native adapters must treat those as different facts. Browser/cloud should stay unsupported without an owner-authorized native integration, not be inferred from general browser focus. [Claude Code hooks](https://code.claude.com/docs/en/hooks#subagentstart) · [Codex app-server](https://learn.chatgpt.com/docs/app-server) · [OpenCode API](https://opencode.ai/docs/build/api)

## Integrity without a person score

Tandem should operate three lanes, not label people:
1. **Reconcile:** fix independently demonstrable duplicate contribution from the same logical receipt. This is a bookkeeping correction, not a finding about intent.
2. **Unknown:** retain gaps, unsupported capture and plausibly legitimate alternatives. Do not auto-hold someone because two equally plausible workflows look alike.
3. **Review:** prepare one private case per claim and root discrepancy, scoped to an immutable revision. Include only affected windows, unaffected aggregate, reason, coverage and the smallest useful follow-up. Allow a corrected revision to update the same case and preserve appeal history. No automatic sanction or permanent person flag.

![Review packet grouping and synthetic minute accounting](charts/review.svg)

The narrow held-out fixture corrected **12,726 of 15,033 planted invalid minutes (84.7%)**, leaving 2,307 unresolved, without removing legitimate minutes in that fixture. Grouping **2,299 notices into 793 packets** preserved every affected minute. That's **65.5% fewer items**, not measured minutes saved by reviewers. This is a deliberately simple per-notice and naive-sum comparator, not PR #4, Kairos, Hindsight, or Hack Club's real fraud tools. Tandem already deduplicates existing events; don't double-count the benefit.

Hack Club's [Fraud Squad FAQ](https://fraud.hackclub.com/) distinguishes a project flag from an account ban. [Kairos's pinned trust field](https://github.com/hackclub/kairos/blob/b8a03c28d89c1527255b03f11fbc5474c14a3d7a/crates/server/src/api/read.rs#L271-L281) maps a stored status, not a probability. [Hindsight documents](https://github.com/hackclub/Hindsight/blob/11636920755bd60579ec8dc66a157e62998b97fa/docs/content/privacy/reviews.mdx) scoped reviewer evidence and access logging. None of those public interfaces establish the real catch rate or a route to automatically submit Tandem flags. Keep detailed evidence private and member-approved. New access can be revoked; don't promise that revocation erases material an organizer already exported.

To claim **90%** in the field: adjudicate confirmed invalid minutes before revealing tool results, include a randomly sampled set of unflagged claims, and compare baseline vs candidate at matched coverage and review workload. Report coverage, legitimate minutes withheld, precision, overturns, and active reviewer time including appeals. Split by people, projects, later period and harness; keep paired cases together. Cluster uncertainty by participant/project. At 1% bad-claim prevalence, 90% sensitivity and 1% false positives give only about 48% precision. More people falsely flagged would not be a win.

## Can it handle 10,000?

![Local shadow run per-batch latency distribution](charts/capacity.svg)

One cloud loopback run held **10,000 simultaneous streams**, including a reconnect of 1,000, and delivered **all 15,000 updates**. Scheduled-time to batch acknowledgement p95 was **150 ms** at 500 update pairs/second for 10 seconds and **160 ms** at 2,000 pairs/second for 5 seconds. Each pair supplies two lifecycle boundaries. Server RSS was 286 MiB at the end, client-generator memory excluded. The test has no Postgres, TLS, authentication, real network, disk backlog, real watcher cardinality, or 10,000 concurrently solving agents. It is a shadow-path sizing check, **not a claim that production can serve 10,000**.

The existing [Tandem capacity plan](https://github.com/fazin-ahamed/tandem/blob/be3fbd313a495288eb5903ee2312fad5d4b2f0f0/docs/capacity.md) already defines p95 targets and distinguishes ingest, hot stats, freshness, SSE and offline replay. At 15,488 monthly users and 109,759 tracked hours, a $500 budget is approximately **$0.032 per active user per month** or **$0.0046 per tracked hour**. A CPU-only toy does not establish those costs. Test 10k open streams with a separated generator, normal activity and an offline-backfill/reconnect mix, real database, warm/cold reads, membership ACLs, backups, network egress, and bounded backpressure. Run a longer soak, record RSS/WAL/CPU/tail/freshness and zero silent drops, and price the bill rather than extrapolating the toy.

For scale, build a disposable agent timeline projection, not an alternate official scorer. Use short committed generations and invalidate both the old and new run/project if a receipt conflicts or moves. A future event can invalidate output as its cutoff becomes visible without a new upload. Deletion suppresses stale projections until recomputed. A detached snapshot plus compare-and-install prevents expensive replay under the ingest transaction. In the independent minimal experiment, 3,200 snapshots matched a full regroup; only 13,221 lifecycle rows were touched vs 295,253 by full replay. That is work avoided on a generated fixture, not a production speed factor.

## What the five-person council changed

Ten max-effort Astra 6.2 workers contributed in waves, including five distinct council reviewers. These are ten design and evidence passes, not ten production releases.

| Pass | What failed the first design | What changed or was kept out |
| --- | --- | --- |
| 1 · Baseline | Calling editor-first attribution the only problem ignored existing CLI hooks and official checkpoints. | Preserved good existing infrastructure; changed the representation of agent evidence. |
| 2 · Source attribution | Empty prompts and unrelated later input could look human. | Scoped native decision receipts; headless replay never reports a human input. |
| 3 · Session replay | Independent probes produced a false cross-session interval and lost legitimate reused IDs. | Session-scoped pairing, phase identities, six new regressions. |
| 4 · Clock and coverage | No events and an unfinished source were indistinguishable; two printable clock labels collided. | Structured clock/epoch keys and explicit incomplete/ambiguous counters. |
| 5 · Productive struggle | Repeated replies and child runs could multiply perceived effort; pass/fail could hide a real attempt. | One bound decision per observed opportunity; decision is independent of outcome. |
| 6 · Accounting fairness | Removing the optional editor could raise proposed credit. | Editor presence became descriptive only; cap integrated globally across project views. |
| 7 · Independent gold | Checking only totals hides false splits and cross-device attribution. | Freeze examples first and compare exact per-window quantities and unsupported cases. |
| 8 · Review triage | Grouping everything as suspicious or auto-holding gaps creates reviewer burden. | Three distinct outcomes; preserve affected minute cells and legitimate unknowns. |
| 9 · Load and replay | Average throughput hid fan-out, reconnect and invalidation cost. | Execute the 10k shadow run and separate the real-stack soak from the microbench. |
| 10 · Release | A new score without live harness evidence could change awarded credit and overstate certainty. | Publish only unconnected research and demos. Protect official scoring and make field gates explicit. |

## Ship order

1. **First useful release:** one supported native terminal harness on real devices, no VS Code. Produce a private “what happened” timeline with a clear unsupported-state explanation and selectable ownership receipts. Measure time to first useful explanation and wrong human attributions. Test keyboard, remote and assistive pathways.
2. **Then reviewer pilot:** a builder previews a single disputed claim window before sharing. Pilot with authorized reviewers, include an appeal and explicit retention. Count review minutes, not just packet reduction.
3. **Then broad rollout:** expand terminal/browser/provider coverage, prove reliability and cost at 10k, run matched-coverage peer comparisons and real calibration. Keep current scorer until program owners approve any new policy. Neither a 3× peer win nor real 90% fraud prevention is shown here.

### Reproduce, or extend the dataset

Node 24 and Python 3.10+ suffice for the local synthetic evidence. Commands below do not call a model or contact a provider.

```sh
node test-lifecycle.cjs
node test-headless.cjs
node decisions/decision-receipts-probe.mjs
node ledger/test.mjs
node ledger/check-frozen.mjs
python fixtures/verify.py
python council-benchmark/bench.py
node incremental/bench.cjs
# Optional: requires at least 10,500 file descriptors per process and local loopback
node capacity.cjs
python charts/figures.py
```

Use **100 Adaption Lab scenario recipe rows** initially, not 100 labeled users. A local expansion may target 4,000 simulated person-wall hours (2,000×15 min, 2,000×45 min, 1,000×120 min) but that is not 4,000 actual hours or independent examples. No vendor generation, model call, Modal charge, user PC run, or real Hackathon telemetry was used in this pass. A real-data pilot needs an explicit participant-level consent, minimum fields, a deletion period, and a separate blinded holdout. Don't upload raw heartbeats to a recipe generator. [Adaption's limits](https://docs.adaptionlabs.ai/adaptive-data/invent-a-dataset) · [NeMo local sampler alternative](https://docs.nvidia.com/nemo/datadesigner/latest/concepts/columns)
