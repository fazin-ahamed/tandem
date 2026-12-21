# Working on two projects while agents run

Running agents in several projects at once is normal. It is not evidence of fraud, a reason to stop a review, or extra human time. Tandem should show what each agent did and separately credit the person's supported minutes once.

## What changed

On one device, Project A and Project B may independently give their agent the same local run name. The old engine used only the device and that name to match starts, waits, tool calls, completion and parentage. In a regression with two explicit project IDs, it returned **one run instead of two**. A separate two-parent, two-child case returned **two runs instead of four**. A stop from B could also finish a still-open run in A.

Engine 1.3.2 matches on **device, run (or session fallback), and project**, including parent lookups. Validated agent events already require a project, so no project is guessed. No change is made to who is a human actor or how human minutes are weighted. Missing boundaries still produce uncertainty. The patch does not claim to separate two sources that issue the same identifier inside a single device and project.

## What the operator sees

The following synthetic example goes through Tandem's event parser and strict rules, without a model. The person works in A from minute 7 to 10 and in B from minute 12 to 19. A's agent runs 0–30. B's runs 5–20 and waits from 8–10. We run it with different agent names, and again with the same local name.

| Result | Without the agents | With both agents |
|---|---:|---:|
| Human time in A | 3 min | 3 min |
| Human time in B | 7 min | 7 min |
| Human total | 10 min | 10 min |
| Agent runtime in A / B | 0 / 0 | 30 / 13 min |
| Evidence coverage for A / B | Supported / Supported | Supported / Supported |
| Added evidence findings | 0 | 0 |

The 30 and 13 are project-level machine durations; they overlap. They are **not** another 43 minutes of human work. A child inherits its own project's parent task, and a wait in one project cannot pause the other.

## What this doesn't excuse or establish

- Two equal-strength records that claim the **same human moment** for different projects still yield an unallocated conflict rather than duplicate credit. A replayed delivery is counted once. Conflicting payloads for one event still cannot earn time. These are about the records, not judgments of a person's intent.
- The review API's request state depends on the owner's authorization and which extra details a program asked for, not on how many agents or projects overlap. Selection into an evidence sample is not a fraud ruling. These fixtures do not measure a reviewer's accuracy, prove a fraud rate, or determine third-party program policy.
- This is a versioned change to newly computed ledgers, **not** a migration, deployment or recalculation of old pins. With a previously colliding name, per-project runtime and coverage can change; run-dependent models or optional delegated allowances should be validated separately before any policy rollout. The engine version is part of a new ledger's digest, including where the numeric result is unchanged.
- Checkpoint eligibility remains conservative: reusing a raw run name on the same device across the checkpoint boundary can require a full replay, not a guess about a missing project.

## Reproduce

```sh
cargo test --locked -p tandem-engine --test acceptance
```

See the parallel-project fixtures, the cross-project orphan stop, and the existing duplicate-delivery and equal-human-claim controls in [the acceptance tests](../crates/engine/tests/acceptance.rs). [Run reconstruction](../crates/engine/src/reconstruct.rs), [actor and project validation](../crates/events/src/lib.rs), and [evidence request states](../crates/server/src/evidence_requests.rs) are independent of any organizer application.
