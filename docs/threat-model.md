# Ply Phase 0 threat model

## Purpose and honest bound

Ply credits productive human struggle. Agent runtime may be shown for context, but it is not counted as human productive time. WakaTime-compatible heartbeats are claims about activity, not proof that a person worked.

A root attacker with a second device can fabricate every client-visible signal, including input, editor, process, timing, and device evidence. Ply cannot establish human authorship from client code under that attacker. The goal is to make fabrication cost more than honest work, cap and audit residual credit, and avoid silent deflation of honest users. These are design goals, not measured guarantees.

Phase 0 separates three nested numbers: `tracked`, `engaged`, and `verified`. Its evidence states are `solid` for human work with evidence, `checker` for human work not seen, and `outline` for agent work not counted. Unseen intervals remain visible. One activity family can cap a claim at `engaged`; `verified` requires at least two independent activity families. F1 heartbeat claims alone reach only `tracked`. Credit caps, audit rates, and confidence thresholds are targets and remain unverified.

## Attacker tiers

### T0 casual

| Attacks | Signals and countermeasures | Residual risk and response |
| --- | --- | --- |
| Mouse jigglers, including USB HID; an editor left open; a held key; `curl` heartbeat forgery; video playing in front of the machine | Compare F1 heartbeat claims, F2 OS input, F3 buffer deltas, and F4 process evidence. Apply I1, I2, I7, and I10. F1 alone reaches only `tracked`; one activity family caps at `engaged`; `verified` requires two independent activity families. | Realistic HID input and replayed plausible sessions may remain indistinguishable. OS injected-event flags do not identify hardware HID jigglers. Cap residual credit and select it for consented audit rather than treating detection as certain. |

### T1 scripted

| Attacks | Signals and countermeasures | Residual risk and response |
| --- | --- | --- |
| Generated or replayed heartbeats; realistic synthetic keystrokes; backdated git history; fake test results | Use server receipt times, F5 commit receipts, F4/F6 process coupling with I4, monotonic evidence chains, and fine-grained commit-and-open. | Timing entropy is a weak signal only. A script can imitate cadence, and a receipt proves arrival time rather than authorship. Fake tests can still perform real computation, so process evidence does not establish test correctness. |

### T2 agent-driven

| Attacks | Signals and countermeasures | Residual risk and response |
| --- | --- | --- |
| An LLM types, runs tests, and commits; agent work is relabeled as human; scheduled headless runs imitate activity | Accept F7 human-origin tags only with matching F2 OS input, F3 human buffer deltas, F4 harness-process liveness, and fresh F8 challenge corroboration. Credit evidenced human prompting, review, decisions, and edits as supervision, but exclude agent runtime. | The attacker controls the harness and its logs and can imitate supervision. Missing or conflicting origin evidence cannot support verified human credit. Supervision credit needs caps and audits, both unverified. |

### T3 skilled

| Attacks | Signals and countermeasures | Residual risk and response |
| --- | --- | --- |
| A patched daemon; forged device evidence; coherent multi-signal fabrication; a second typing machine; a shared device | Anchor freshness in server time. Treat device keys only as identity badges. Bind nonces and Merkle commitments to claims, randomly open selected claims later, check cross-signal consistency, and apply trust penalties or revocation with review. Hardware attestation is an optional badge only. | Client code cannot beat this tier. Root can produce consistent lies, a second machine can supply genuine-looking input, and shared devices weaken identity inference. Server checks bound timing and mutation but do not prove human work. Residual credit must stay capped and auditable. |

### T4 collusion

| Attacks | Signals and countermeasures | Residual risk and response |
| --- | --- | --- |
| Multiple accounts; copied repositories or diffs; hour trading between people | Use F10 device-key reuse, normalized-diff MinHash with a template allowlist, cadence correlation, joint consented audits, and new-account rate limits. | Correlation creates privacy exposure and false positives. Templates, pair programming, shared machines, and common schedules can look like collusion. Similarity or cadence alone must not revoke credit. Limits and thresholds are targets, unverified. |

## Signal families and privacy

Privacy classes are C0 for counts and enums, C1 for hashes, and C2 for file or project names visible to the user. Never collect key identities, typed text, source code, prompts, model responses, screenshots, webcam, clipboard contents, window titles, or URLs. Features are computed on-device. C2 names require the declared product path and access controls; cross-account derivatives remain server-side.

| Family | Evidence | Privacy class | Main limitation |
| --- | --- | --- | --- |
| F1 | WakaTime-compatible editor heartbeats | C2 | Claims only. Alone they reach `tracked`, never `engaged` or `verified`. Plain HTTP ingestion and `curl` can forge them. |
| F2 | Per-second OS keyboard, pointer, click, and scroll counts; injected-event flags where available; lock, sleep, idle, and foreground app class | C0 | Hardware HID jigglers evade injected-event flags. No key identity or key content is collected. |
| F3 | Per-buffer inserted and deleted character counts classified as typed, paste, completion, agent write, or undo where the plugin can tell | C0 | A patched editor or agent can forge origin labels and deltas. |
| F4 | Harness and child-process liveness, process class, CPU-time deltas, and workspace write counts | C0 | Root can forge process evidence. Process class never identifies a person. |
| F5 | Commit-hash receipts, diff counts, reflog operations, branch operations, and save events | C1 and C2 | Git author and committer dates are claims. Receipt time bounds arrival, not authorship. |
| F6 | Exit codes, pass and fail counts, error-signature hashes, and time-to-green | C0 and C1 | Real CPU work can accompany a fake test. Execution is not correctness. |
| F7 | Harness event type, timestamp, tool name, approval, interrupt, and token counts | C0 | Harness logs are user-controlled claims. Prompt and response text never leaves the device. Human origin needs F2, F3, and F4 corroboration. |
| F8 | Server time, fresh nonces, monotonic counters, chained receipts, and an optional device-bound key badge | C0 and C1 | Freshness and device identity do not prove human activity. TPM or Secure Enclave support is uneven and is never required. |
| F9 | Locally generated comprehension receipts for low-trust audits | C0 and C1 | Answers are weak, consented audit evidence only. Questions derived from a diff stay local until the user approves an audit opening. |
| F10 | Device-key reuse, normalized-diff MinHash overlap, and cadence correlation across accounts | C1 and C2 | Server-side only. Similarity can expose associations and falsely match templates, pair programming, or shared devices. |

### Independence rules

Verified credit needs at least two independent activity families agreeing on the same work interval. F8 provides freshness, not human activity, so it cannot supply one of those families. F9 and F10 support audits and cannot supply a second activity family. F1 is claim intake and cannot raise a window beyond `tracked` without other evidence.

F1 and F3 can originate in the same editor plugin, so their agreement is not independent. F2 OS input and F3 buffer deltas use different collectors and can agree, subject to origin and accessibility checks. F4 process observations and F6 run outcomes can corroborate execution but still do not establish test correctness. Repeating one collector, deriving several features from one event, or adding a signature does not create another family.

Logical independence does not mean attacker independence. Root or a second machine can compromise every local family together. Cross-signal agreement raises fabrication cost; it is not proof of human work.

## Evidence invariants

These invariants are Phase 0 policy targets. Their effectiveness and honest-user error rates are unverified.

| Invariant | Required check |
| --- | --- |
| I1 | Human-typed inserted characters are at most keyboard events minus modifiers, plus declared paste, completion, and agent-write characters. Only eligible human input earns human typing credit; the other sources remain separately classified. |
| I2 | Credited edits require the relevant editor to be foregrounded, except for declared accessibility evidence or explicitly agent-originated edits. |
| I3 | Sustained human typing is capped at 25 characters per second over any 10-second window. This is a proposed policy ceiling, not a claim about every person's ability, and it requires accessibility alternatives. |
| I4 | A claimed test or build requires a corresponding child process and a plausible CPU-time delta. This proves execution only, not correctness. |
| I5 | A commit credited as current work needs a server receipt within interval `T` of the claimed commit. `T` is configurable and unverified; a late receipt may remain historical evidence but is not fresh credit. |
| I6 | Harness events require the claiming harness process to be alive and bound to the reported session. |
| I7 | No human input is credited while the device is locked or asleep. The interval is `unseen`, not inferred idle or dishonest. |
| I8 | Client timestamps and sequence numbers are monotonic within declared server clock skew. Skew tolerance is a target, unverified. |
| I9 | Every batch verifies its device key, and concurrent use of one key across accounts is flagged. Sharing is an audit signal, not automatic proof of collusion. |
| I10 | Pointer claims require spatial coupling to window geometry, the claimed editor target, and content changes. Free-floating constant-pattern motion is a jiggler signature and cannot support verified credit. |

## Commit now, open later, and offline work

At commit time, the client binds ordered evidence claims, sequence state, and a fresh server nonce into a Merkle commitment. The server receipts the commitment and its arrival time. At a later server-selected opening, Ply requests only selected paths and their authentication proofs. Fine-grained intervals limit how much coherent history an attacker can defer inventing and limit audit exposure. The mechanism binds later openings to earlier claims; it does not establish human authorship.

Daily roots belong in a public RFC 6962-style transparency log with signed checkpoints and witness cosigning. A verifier must be able to detect retroactive changes to credited hours. The public log limits the server's freedom to rewrite history; it still cannot prove that the original human-work claim was true. This is a Phase 1 design obligation, not an implemented mechanism.

Offline claims are bracketed by the last verified server receipt and the next successful sync. Claimed time cannot exceed wall-clock time between those receipts, and claim density per hour is bounded. The chain must remain monotonic. Offline intervals cannot receive fresh server corroboration while disconnected. A configurable maximum offline interval and credit cap are targets, unverified. Claims beyond the bracket remain unverified rather than being silently erased. On reconnection, normal commitment opening and audit rules apply.

Missing, contradictory, locked, asleep, offline, or unaudited intervals are drawn as `unseen`. The interface must not paint uncertainty as productive time, idle time, or fraud. Honest users need a visible reason, a way to supply alternate evidence, and an appeal path before trust penalties or revocation.

## Accessibility, consent, and audit limits

Accessibility declarations are voluntary and do not require a diagnosis. Switch control, voice input, screen readers, macros, paste-heavy work, completion-heavy work, and assisted input may invalidate ordinary typing or pointer assumptions. Users can declare an access need and offer alternate evidence such as foreground review activity, commit explanations, process-bound work sessions, or consented human review. Alternate evidence must not automatically lower credit, and an accessibility declaration is not itself proof of work.

Audits are consented and logged. Each audit records its scope, reason, evidence accessed, accessor, timestamps, outcome, and retention or deletion schedule. Random selection chooses which committed claims to open; it does not authorize covert collection. C2 evidence needs specific consent. Denial of optional content access leaves claims unverified or unseen rather than proving fraud. Joint collusion audits require consent from every included account and must minimize disclosure between them.

Trust penalties and revocation require an explanation and review. Device sharing, template similarity, cadence similarity, and accessibility-related deviations cannot be sole grounds for a finding. Any automatic credit cap must be visible and reversible when honest evidence resolves the uncertainty.

## Regression obligations for future ply-redteam tests

The following are required future tests, not tests that exist today. Each implementation must preserve the stated invariant and record false-positive behavior for honest cases.

| Future test | Attack or regression | Required assertion |
| --- | --- | --- |
| `ply-redteam/t0_usb_hid_and_idle` | USB or software jigglers, held keys, an open editor, and foreground video | F1/F3 activity without independent F2 or F4 corroboration cannot become verified; pointer claims must satisfy I10; locked or asleep time remains unseen. |
| `ply-redteam/t0_heartbeat_replay` | `curl` forgery and realistic replay | Stale nonces and non-monotonic batches fail; F1 heartbeat claims alone remain at tracked, never engaged or verified. |
| `ply-redteam/t1_synthetic_input` | Generated heartbeats and realistic synthetic keystrokes | Timing entropy alone cannot verify credit, and missing independent process or edit evidence fails closed to engaged or unseen. |
| `ply-redteam/t1_backdated_git` | Backdated commits and delayed receipts | Receipts outside `T` do not earn fresh commit credit and server arrival time is not replaced by author time. |
| `ply-redteam/t1_fake_tests` | Claimed tests without a child process or CPU delta, plus real-CPU fake tests | Missing I4 evidence fails; real execution is reported as execution rather than test correctness. |
| `ply-redteam/t2_agent_relabel` | An LLM types, tests, commits, and relabels its output | Agent runtime is excluded, F7 conflicts block verified human credit, and only separately evidenced supervision is eligible. |
| `ply-redteam/t2_headless_schedule` | Scheduled headless activity and imitation supervision | No foreground human claim is inferred from harness activity; forged supervision remains an audit risk rather than a solved case. |
| `ply-redteam/t3_root_fabrication` | Patched daemon, coherent multi-signal lies, and a second typing machine | Tests exercise server freshness, random opening, capped residual credit, and review paths without asserting client-side prevention. |
| `ply-redteam/t3_device_identity` | Forged device evidence, concurrent key use, and shared devices | Invalid signatures fail; key concurrency is flagged; shared-device or attestation evidence alone neither verifies work nor convicts a user. |
| `ply-redteam/t4_collusion` | Multiple accounts, copied diffs, and hour trading | F10 correlations select consented joint audits but cannot alone revoke credit. |
| `ply-redteam/t4_template_false_positive` | Common templates, pair programming, and similar schedules | The template allowlist and review path prevent similarity or cadence alone from becoming a collusion finding. |
| `ply-redteam/honest_offline_accessibility` | Long offline work, accessibility input, lock and sleep transitions | Uncertainty renders as unseen, alternate evidence remains available, and no silent zero-credit or fraud transition occurs. |
| `ply-redteam/audit_consent_privacy` | Refused C2 consent, scoped openings, and audit access | No unconsented C2 collection occurs, audit logs contain required fields, and refusal is not treated as fraud. |

## Measured status

No fraud acceptance, fraud yield, honest recovery, audit load, or detection latency has been measured. There are no implementation metrics from which to set numerical security thresholds. Phase 0 therefore makes no security claims. All proposed caps, rates, thresholds, detection benefits, and residual-credit limits are targets and unverified until evaluated with honest-user and adversarial studies.
