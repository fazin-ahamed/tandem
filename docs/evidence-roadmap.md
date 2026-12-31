# Behavioural integrity for coding time

Written 17 December 2026 from the v3 benchmark ([research-benchmark.md](research-benchmark.md)), the temporal ablation,
the v4 behavioural-evidence note and the adversarial benchmark. Everything measured here is on fictional data. The
contribution this is aiming at: privacy-preserving, evidence-aware, adversarially evaluated accounting for human and AI
productive struggle, including autonomous agent work, that says so when genuine and fraudulent activity look the same.

## What is and is not solved

| Question | Status |
|---|---|
| Excessive aggregate over-credit | Improved (builder-level SCoRE keeps the aggregate at target) |
| Choosing which segments to trust | Improved (expected over-credit as the score) |
| Calibration under shift | Promising, not established (held on the shift split, fails for a new attack) |
| Separating fake-busy from genuine work | **Not solved.** Trees credit a held-out heartbeat spam 66% to 70%; an evidence ledger credits it 2.7% but leans on a counter that fits this generator; forged client telemetry 29% to 45% |
| Adaptive attackers | Measured once: 300 probes against the finished policy reach 73% to 95% credit (tree), 35% to 52% (ledger). Resisted only by capping unverified credit, at a large legitimate cost |
| Accuracy on real sessions | Unmeasured; no real labels beyond a few days of one person |

SCoRE bounds average deployment risk. It does not detect fraud. An aggregate bound can hide a leak concentrated in one
attack family, one builder or one task, so the measures below are reported on their own.

## Decisions

1. **Official hours stay on the strict rules** until a model is validated on representative, consented, builder-disjoint
   real data and approved. Nothing in this document changes official accounting.
2. **Never one number.** Every result is a point on a recall against attack-credit curve, with attack-specific,
   builder-level, task-level and worst-group risk beside the aggregate.
3. **Unsupported is pending, not rejected.** Withheld time stays provisional, can be released by later evidence, and is
   never shown as suspicion.
4. **No fixed AI-time discounts, no mandatory human edit quotas, no continuous surveillance, no language model
   inference.** Each of those is a policy that punishes genuine work or needs content; the evidence layer below needs
   neither.
5. **Name the denominator.** `risk_of_credited`, `coverage`, `attack over-credit share`, `precision of credited`.

## Evidence hierarchy

Quantity of activity is not strength of evidence. Each kind of observation establishes only so much, and kinds are
combined by strength and independence, never by count.

| Evidence | What it establishes | Who can forge it |
|---|---|---|
| Heartbeats | Reported activity | The client |
| OS activity | Observable interaction | The client |
| Agent lifecycle events | Reported execution | The client or the agent |
| Artifact transitions | Observable change in project state | The client, unless re-derived from the repository |
| Run-specific evaluation | Execution related to a later assessment | The client |
| Independently verified provider events | External corroboration of one specific claim | Only whoever controls the provider |

A thousand heartbeats must not equal one verified provider event. Repeated equivalent observations saturate; confidence
saturates, elapsed time never does. Missing evidence is uncertainty, not fraud. Contradictory evidence widens
uncertainty. Repeated experiments that return new relevant evidence stay eligible.

## Threat classes

| Level | Threat | Primary defence | Measured |
|---|---|---|---|
| T1 | Accidental idle-time inflation | Behavioural inference | Not run on real data |
| T2 | Deliberate artificial activity | Process consistency, evidence saturation | Ledger holds a held-out heartbeat spam at 2.7%, partly by a counter this generator makes easy |
| T3 | Fabricated client observations | Provenance, independent corroboration | 29% to 45% credited; 300-probe attacker 35% to 95%; only an unverified-credit ceiling bounds it, and it costs honest builders |
| T4 | Coordinated falsification across sources | Explicit trust boundaries, independent review | Not modelled |

One boosted tree is not expected to solve all four. A single model's job is T1 and T2. T3 needs evidence the client
does not control, and T4 needs a human or an institution.

## The behavioural integrity layer

Six mechanisms. None decides cheating alone. Together they set how much support a segment has; the policy credits what
is supported and leaves the rest pending.

| Mechanism | What it asks | Local and compact evidence it uses | Fails when |
|---|---|---|---|
| Causal consistency | Does the work connect to the stated objective and run? | Task or run id, artifact revision links, evaluation tied to the same run | Client invents the link |
| Temporal consistency | Do the stretch's timings fit one coherent run? | Order and spacing of states, concurrency, dwell, cycle length | Activity replayed with plausible spacing |
| Independent corroboration | Did a system the client does not control see it? | Provider-retrieved checks, commit and revision existence, CI results (never mandatory) | No provider, or provider unavailable |
| State-transition analysis | Did the process move through states that progress produces? | Counts of transitions between a dozen actions (hypothesis, test, failure, edit) | Attacker replays a transition script |
| Behavioural adaptation | Is this unusual for this builder? | Per-builder baselines. Unfamiliar is reported as uncertainty, never as fraud | New workflow, new tool |
| Risk-controlled accounting | How much to credit given the remaining uncertainty? | SCoRE on expected over-credit, builder-level calibration, attack-specific monitors | New attack, correlated segments |

The monotone priors added in the first run were global and wrong in principle: more loops or waiting is not less
productive struggle, since an intermittent concurrency bug can take hours of repeated tests and waiting. They changed
results by under 5 points and are reported as rejected. What replaces them are conditional constraints: equivalent
repeats do not multiply evidence, corroboration raises confidence in the claim it supports, contradiction raises
uncertainty, and a repeat that yields a new error signature stays eligible. The ledger encodes the first two and the
discount on `repeat_cycle`; the last two are not yet separated cleanly.

## Productive struggle by information gained

Repeated failure is work when it teaches something. A segment gains information when it investigates a failure
(a new normalised error signature appears), tests a hypothesis (edit then evaluate), finds a dead end (the same
signature recurs then stops), or revises on feedback (a change after a failure). Evidence is a compact local record:
artifact fingerprints that are not persistent hashes of private content, normalised error signature classes, task
dependency ids, and transition counts. No text, code, prompt or response leaves the machine. It is a supporting signal
only. A segment without it can still be credited by other evidence.

In the generator, adding information gain moved unattended recall from about 1.5% to 24% at alpha 0.01 and lowered
held-out heartbeat spam credit from 86% to 76%. That is the measured value of this signal in an assumed world.

## Build order

| # | What | Judged by | Status |
|---|---|---|---|
| 1 | Builder-level risk calibration for correlated segments | Realised risk against target on held-out builders | Done in the benchmark |
| 2 | Attack-specific, builder-level, worst-group risk, reported apart from aggregate | Table above | Done: worst legitimate family, worst attack family, builder and task 95th percentile in the JSON |
| 3 | Matched legitimate and adversarial benchmark, human-only, agent-only, collaborative | Leave-one-attack-family-out curves | Done in `research/adversarial.py`, including identical twins; not yet on real data |
| 4 | Run-specific causal evidence linking | Credit falls for unrelated evaluation, not for genuine delegated work | Needs recorder fields, not built |
| 5 | Information-gain and hypothesis, experiment, feedback transitions as a compact streaming state | Held-out harness and family | Needs real traces |
| 6 | Separate genuine repeated debugging from unsupported repetition | Debug-repeat recall against heartbeat spam credit | In the generator only |
| 7 | Independent provider corroboration that never requires commits or passing tests | Attack credit with and without it | Needs a provider token the person chooses to give |
| 8 | Adaptive adversaries and compromised client telemetry, with an explicit threat model | Best-response curve against a policy-aware attacker | Fixed-budget attacker built and run; threat classes T1 to T4 written |
| 9 | Feature ablations and recall against attack-credit curves for every method | Same table, every method | Done for tree, capped tree, ledger; still synthetic |
| 11 | Evidence saturation and diminishing returns | Held-out attack credit, legit recall | One experiment (ledger); effect depends on a counter the generator favours |
| 10 | Keep official accounting unchanged until real validation and approval | Written approval | Standing |

## Threat model detail

In scope: a builder who controls their own client and generates activity, chooses when to run agents, and learns the
credit they receive. Out of scope for this layer: a builder who controls the provider, the server, or the labelling
sample. A compromised client that forges telemetry is only separable when something outside the client holds a record;
without it the evidence is identical to the genuine case and the policy can only keep the time pending.

## Proposed research targets (targets, not results)

| Target | Proposed | Best measured, generator only |
|---|---|---|
| Precision of auto-approved minutes | at least 95% | 95.4% to 97.7% |
| Recall of legitimate productive minutes | at least 90% | 74.9% at the point where attack credit is 4.1% |
| Recall of legitimate unattended agent time | at least 85% | 72.7% at the same point |
| Unsupported attack time credited | at most 5% | 4.1% when the attack was seen; 65.8% for a held-out heartbeat spam and 28.9% for a held-out forged client |

These are not met together on any tried point. Evaluating them on independent real builders and held-out adversarial
scenarios, with builder-level intervals, is the actual research. The four are not optimised independently; the curve is
the result.

## Negative results

- A larger model, one preceding segment of context and calibration do not change attack credit.
- Width-based abstention is worse than a scale factor.
- SCoRE's near-zero attack credit with seen attacks was memorisation.
- A held-out attack family is credited at two thirds or more in the heartbeat case, whatever evidence is added.
- Forged client telemetry stays at about 30% credited with every evidence group, even with a provider witness.

## Remaining assumptions and limitations

Counters are honest. The provider witness is honest where present. Every generator relationship is assumed. Labels
beyond synthetic data are few. Builder correlation is handled only by resampling builders. Strict alpha withholds most
unattended agent time, which is a policy choice the curve makes visible and does not settle.

## Product and research run separately

Stable product releases do not wait for real labels, and research results do not ship as official accounting. A beta can
go out for installation reliability, onboarding, dashboard usability, workflow coverage and program integration on
its own schedule. The [agent matrix](harness-matrix.md#connecting-local-agents) tracks the separate evidence for Cline, Roo and Freebuff. Learned official
accounting stays off.

## Next, in order

Done: labelling tool with real negatives, forgetting and a tested workflow; task, builder and worst-group metrics;
a fixed-budget policy-aware attacker; identical-twin analysis; a saturating ledger.

1. Recorder: run-specific identities, artifact relationships and evaluation links (what makes causal and temporal
   evidence available at all). Measure unrelated-run credit on real days.
2. Independent provider corroboration, retrieved by the server, with a written statement of what each witness can and
   cannot establish. This is the only measured defence against T3.
3. Compact per-run behavioural state: counts of transitions between about a dozen actions, no content.
4. Earn or discard the ledger's repeat discount on real traces: a counter that fits a fictional generator is not evidence.
5. An opt-in real-world pilot and a public comparative evaluation against other trackers.
6. Only then train on real labels and decide whether the policy is worth proposing for official use.

## What the recorder now says about itself (17 December 2026)

The event envelope already carried a session, a root task, a run and a parent run, tool operation ids, and a device-keyed
signature per tool call. Three things were missing for evidence that ties one event to another, and they are now sent:

| Field | On | Meaning |
|---|---|---|
| `revision` | `artifact.change` | Keyed digest of the file as the change left it (the device secret, the resource id and the SHA-256 of the file are mixed, so nobody else can recompute it) |
| `parent_revision` | `artifact.change` | The revision this device last saw of the file, only when it differs. Each link names its own parent, so a chain assembles in any arrival order, after offline gaps, and across resumed sessions |
| `revisions` | `test.result`, `build.result` | The revisions of the files the check's task had changed when it ran, newest first, at most eight. A check names what it could have evaluated |

Older recorders send none of these and still parse. A server that predates them refuses the new fields (the payload is
strict), so the server is deployed before a recorder that sends them.

Derived from the events, never from a client's own count (segment window features, `crates/features/src/segment.rs`):

- `repeated_calls`: tool calls whose signature an earlier call of the same run already had.
- `linked_checks` and `unlinked_checks`: a check is linked when it names a revision that its own run produced.
  Another run's change is not this run's evidence. A check from an older recorder is unlinked, which is the absence of
  support and not a sign of fraud.
- `chained_changes`: changes whose parent revision this device had already seen.

These are observed fields only. They are not in the model's feature vector, so training and serving parity is unchanged
and official accounting is untouched. Putting them in a model is a separate step that needs real traces first.
