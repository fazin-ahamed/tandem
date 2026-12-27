# Native scorer replay, 28 December 2026

All seven study outputs matched byte for byte across 1,204 output rows. These
are synthetic cases, with multiple rows per world. The experiment exercises
Rust scoring functions. It cannot establish capture accuracy on a real desktop,
production defaults, or a relative accuracy multiplier.

## Direct common observations

[common.rs](common.rs) bypasses all three simulated recorders. Each engine
receives one event per edge, with the same time, source, role, project and
session. [common.jsonl](common.jsonl) records every edge and output.

All nine controls returned zero Tandem human credit, Kairos credit and
Hindsight effort. A completed 15-second run yielded 15 seconds on both
machine clocks. With 38 minutes between quiet start and completion, Tandem
retained 2,280 seconds and Hindsight reported 300. Hindsight's
`attention::collect_runs` caps a completion after a silence over 15 minutes
at five minutes past the last activity. A second run nested on another project
gave 4,360 Tandem project-seconds, still just 2,280 seconds of account time.
Hindsight's capped spans had a 400-second union. No Kairos machine metric
was queried. Missing endpoints test fallback behavior, without asserting a
known duration.

The study's `tandem.agent_wall_ms` comes from `Ledger::totals(None, window)`.
It adds the per-project walls. Use the clipped span union in the independent
control to answer the account question.

### Scope and fidelity

- Each row starts fresh. The closed input set covers one synthetic device and
  boot on 2026-12-27 from 00:00 inclusive to 01:00 exclusive UTC. Final cutoff
  is the end of that hour. There is no import, clock skew, late delivery,
  private participant data or enrollment.
- Each edge is `[second, project, session, completed]` from UTC midnight. False
  starts a Claude Code run, true finishes one with zero visible words, tools
  or file changes. Each session names only one run. All three event schemas
  are version 1. Kairos and Hindsight receive the one-device stream directly.
  Tandem also requires device, boot, task, run and sequence identifiers.
- Source mapping uses Tandem `agent.run.start/end`, Kairos
  `AgentStart/ReplyDone` and Hindsight `AgentRunStarted/AgentRunFinished`.
  No synthetic prompt, presence, editor, focus, check or liveness event was
  added. This subset cannot test real reading, productive struggle or
  attribution across multiple devices.

## Study projections

The archived and repaired recording models each produced 70 judge fixtures,
192 casebook rows and 272 peer recovery rows. Tandem's strict-v5 recovery
baseline added 136 rows. The corrected Hindsight editor adapter uses a
single synthetic document per project and timestamps the last key per
project in a 15-second batch. It assigned all ten editor controls to the
actual project. The original assigned two correctly. The repair changed
20 judge, 40 casebook and 98 peer recovery rows.

Other observation differences remain. The general Hindsight adapter loses
structured check metadata. The dedicated same-target failure, intervention
and pass fixture produced one Hindsight check loop with those fields,
zero without them, and zero effort in both cases. The recovery sweep
simulates recorder-specific observations, including Tandem window and
browser options. Its results do not measure equal-input differences.

## Reproduction

Use Python 3.12+, Git with the Tandem pin available, Rust 2024 tooling and
a C toolchain. From this repository's root, run

```sh
python3 research/peer-replay-2026-12-28/run.py /path/to/Tandem_100_Pass_Research.zip
```

The supplied ZIP is required. The runner verifies its digest before using
any adapter. GitHub codeload snapshots are independently pinned by digest and
commit. For cached archives add `--archives DIRECTORY` containing the three
`<commit>.tar.gz` files. Cargo may fetch missing registry packages. The
composite builds in disposable storage under `/var/tmp` using three build
jobs and the study release settings. A changed byte fails the comparison.
The runner prints the count and SHA-256 of each output. The saved
[receipt](receipt.txt) includes all eight checks.

- Tandem `6747d1148b3fb69e7e853131a98f97a498154832`, engine 1.5.1,
  strict-v5. The preceding replay at
  `27e280d402f1447a22c4e2b6ef49b707b3f31e71` produced the same receipt.
  The policy SHA-256 is
  `3e45723ccf9df2cf54381f28f164429505de057731d5de7945472d78b7f4e8be`.
- Kairos `23885fcaf2eb11beaecab5599232aa737d82f6ad`, core 0.1.66, credit v18.
- Hindsight `634911054649bd8c502b67eff47f084247164dad`, core 0.2.1,
  default attention rules 16. All 15 core files matched the study pin
  `657f91d7f00d87339d5e306f41b7752bb449759d`. The study's literal
  0.2.0 output labels are retained for byte comparison.
- As in the study, two temporary manifests select the correct parent
  workspaces and relax Kairos's exact dependency requirements. The study
  lock changes only Hindsight's local package version. Composite lock SHA-256
  `22d2cab7d58fdadde0b8af5e51007cfa9d9f33a569ee81d70af578e0d5266877`.
  Recovery uses salt `281220260710`. Tested with rustc and Cargo 1.99.1,
  Python 3.14.10, Linux x86_64.

The initial source-only build lacked 12 files embedded by Kairos from its
GNOME and Godot packages. Including those assets from the same pin resolved
the build. No desktop package was installed or executed. Altered study and
peer archives were tested separately and rejected before building.
