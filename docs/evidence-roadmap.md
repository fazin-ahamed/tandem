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
| Separating fake-busy from genuine work | **Not solved.** Held-out attack credit stays 66% to 70% (heartbeat spam) and about 30% (forged client) |
| Adaptive attackers | Untested beyond a best-response count; no policy-aware attacker built yet |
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
| 2 | Attack-specific, builder-level, worst-group risk, reported apart from aggregate | Table above | Done in the benchmark; task-level and worst-group by task not yet |
| 3 | Matched legitimate and adversarial benchmark, human-only, agent-only, collaborative | Leave-one-attack-family-out curves | First version done (`research/adversarial.py`); collaborative and per-task breakdown remain |
| 4 | Run-specific causal evidence linking | Credit falls for unrelated evaluation, not for genuine delegated work | Needs recorder fields, not built |
| 5 | Information-gain and hypothesis, experiment, feedback transitions as a compact streaming state | Held-out harness and family | Needs real traces |
| 6 | Separate genuine repeated debugging from unsupported repetition | Debug-repeat recall against heartbeat spam credit | In the generator only |
| 7 | Independent provider corroboration that never requires commits or passing tests | Attack credit with and without it | Needs a provider token the person chooses to give |
| 8 | Adaptive adversaries and compromised client telemetry, with an explicit threat model | Best-response curve against a policy-aware attacker | Threat model below; attacker not built |
| 9 | Feature ablations and recall against attack-credit curves for every method | Same table, every method | First version done |
| 10 | Keep official accounting unchanged until real validation and approval | Written approval | Standing |

## Threat model (draft)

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

## Next, in order

1. Extend the personal labelling tool so real negatives exist (done: answers `n` for an agent stretch with nothing
   useful, `k` for quiet work, and a third of questions go to unattended agent stretches).
2. Add run-id and evaluation-link fields to the recorder, then measure unrelated-run credit on real days.
3. Build a policy-aware attacker and report its best-response curve.
4. Add task-level and worst-group breakdowns.
5. Only then train on real labels and decide whether the policy is worth proposing for official use.
