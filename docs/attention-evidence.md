# How much human work did an agent turn involve?

[Strict v3](../policies/strict-v3.toml) runs in research only. The original baseline was [strict v2](../policies/strict-v2.toml). See the [current pilot](#strict-v5-follow-up). No installation or recorder permissions change. Do not use a discrepancy between the policies to accuse a builder of cheating.

## Why separate the observations?

A failed check followed by changes and a retry shows a problem being worked through. It cannot tell us how hard someone thought, who caused the fix, or how much they learned. An investigation that rules out an approach may leave no passing test. The [review of productive struggle in mathematics education](https://www.igpme.org/pub/RR_PME47/rr/VIII/PME47_RR_VIII_Kamlue_N/) discusses the variety of definitions even within that field. [SPACE](https://www.microsoft.com/en-us/research/publication/the-space-of-developer-productivity-theres-more-to-it-than-you-think/) gives a reason to avoid treating activity as a complete measure of developer productivity.

[Grounded Copilot](https://arxiv.org/abs/2206.15000) distinguishes exploring a problem from accelerating a known solution. [METR's early 2025 study](https://metr.org/Early_2025_AI_Experienced_OS_Devs_Study-paper.pdf#page=20) describes real review and correction work. Both motivate preserving evidence of direction and evaluation. Neither establishes how many seconds to credit for a reply.

[Time-on-task research](https://www.research.ed.ac.uk/en/publications/penetrating-the-black-box-of-time-on-task-estimation/) examines how gap estimation affects results. Our earlier [boosted tree and quantile experiments](research-benchmark.md) reduced false credit by also missing more real work. This experiment tests explicit limits that can be replayed from the existing event log. The thresholds are engineering hypotheses.

## What counts

1. Measured human input counts even during a concurrent agent run. The ledger counts overlapping reports on one project once and withholds equally strong conflicting project claims. A check, approval, heartbeat or agent event alone adds zero milliseconds. The existing [check history](productive-struggle.md) still records outcomes independently of elapsed time.
2. A measured prompt can sponsor one top-level run on the same device, project, adapter and task. The run identifier must match its completion. A later completion supersedes the preceding answer. A new task with an explicit different identity cannot claim that answer. An editor action without a task can still match at project level, which leaves uncertainty.
3. The next substantive action consumes the reply. Its inferred review ends at the start of that action. The maximum is the smallest of four minutes, five seconds plus visible words at 230 words per minute, and 18 times the action's measured duration. The estimate cannot begin before the reply, reported presence, the end of overlapping agent work on that project or the last lock interval. Focus changes can shorten or cancel it.
4. Ordinary gaps need observations on both sides. The limit is 90 seconds and at most 18 times their combined duration. A matching project's agent execution or a completion inside the gap blocks this rule. Nearby measured activity can support weaker window or navigation samples. Overlapping measured bursts are merged before calculating reach. Weak samples cannot extend their own reach. Window presence during an agent run on that project is excluded.
5. The problem-loop calculation indexes disjoint ledger spans and merged agent intervals. Overlapping loops share credited time. A held key, nonhuman sample or oversized editor interval cannot supply the typing evidence for a human attempt. This attribution change applies independently of the selected time policy.

For example, after ten minutes of agent work a 400-word answer appears. The builder starts typing a two-second follow-up one minute later. With no conflicting observations and sufficient reported presence, v3 allows at most 36 seconds of inferred review plus the two seconds of typing. The ten minutes earn zero. With no follow-up or other human evidence, the answer earns zero too.

## Results with the default recorder

The [peer benchmark](../research/peer-benchmark/README.md) replayed 25 synthetic days per scenario family with window and browser opt-ins off. We tried different settings on fresh, blind and held-out. The v3 settings were fixed before this run on sealed, which the project had already used in previous research. None of these sets provides independent real-world validation.

Each cell gives v2 followed by v3. Work error counts missed plus invented seconds per hour of genuine work. Unattended credit is the mean seconds credited per hour in the simulator's no-work scenarios. Watching is separate from both. Loop time error is the benchmark's percentage of wrong struggle seconds.

| Set | Work error | Unattended credit | Watching credited | Loop time error | Loop F1, both |
|---|---:|---:|---:|---:|---:|
| sealed | 1,055 → 1,219 | 896 → 677 | 25% → 1% | 37% → 39% | 0.804 |
| fresh | 1,073 → 1,301 | 626 → 397 | 28% → 2% | 24% → 27% | 0.928 |
| blind | 1,173 → 1,552 | 1,923 → 1,688 | 24% → 0% | 39% → 45% | 0.960 |
| held-out | 406 → 540 | 82 → 3 | 13% → 1% | 15% → 16% | 0.941 |

On sealed, v3 reduced invented work from 124 to 66 seconds per hour but increased missed work from 931 to 1,154. Components round separately. Kairos and Hindsight scored 941 and 1,212 seconds of work error and 1,461 and 711 seconds of unattended credit, respectively. The peers use different signals and definitions. Hindsight only reports solved problems here and Kairos has no comparable loop statistic. All eight Tandem runs reported 0.00 seconds per hour counted twice and 0.00 changed by a repeated, shuffled delivery.

**Keep v3 in shadow.** It missed more genuine work and estimated time inside problems less accurately on all four sets. It also credited 3,366 seconds per hour to the blind set's simulated human-like typing. Two identical event histories must receive the same answer even when one came from automation. Zero fraud cannot be established from these inputs. Reading, dictation, work away from the editor and unfamiliar problems with long pauses deserve particular scrutiny.

## Performance

On this machine the median of seven release runs for 4,000 independent check loops fell from 35.17 ms on `6e8442e` to 3.43 ms with indexing, including the calculation of overlapping struggle time. The synthetic test checks fractional credit and unattended runtime. A separate test checks the result against a millisecond-by-millisecond count. Dense overlaps can still require visiting many intervals.

Full replay took 146.80 ms for v2 and 145.27 ms for v3 on the same 200-hour history (109,104 events, median of nine). Treat the small difference as noise. Event digests alone took about 84 ms. Kairos took 22.15 ms for 24,221 observations and Hindsight 51.20 ms for 53,344 in the v3 run. These are local scoring times, excluding network and database work.

## Reproduce

From the repository root, with the [pinned peers](../research/peer-benchmark/README.md#run-it) available, run the following commands. For the original loop timing use the same benchmark function against the base engine.

```sh
cargo test --locked -p tandem-engine
cargo test --release --locked -p tandem-engine --test loops many_independent -- --ignored --nocapture
cd research/peer-benchmark
cargo build --release --locked
for set in fresh blind held-out sealed; do
  for policy in v2 v3; do
    target/release/peer-benchmark 25 "$set" "$policy" sums
  done
done
target/release/peer-benchmark 1 fresh v2 speed
target/release/peer-benchmark 1 fresh v3 speed
```

Before promoting v3, collect voluntary, independently labeled timelines separating active review, manual work during execution, passive watching, off-task time and uncertain intervals. Split by person, keep a fresh test group untouched, and compare both missed work and false credit with uncertainty intervals by work style. Preserve uncertainty for disputed labels. Require evidence of lower false credit without worse work or loop-time error before changing any official figure.

## Strict v4 follow-up

[Strict v4](../policies/strict-v4.toml) was the previous pilot. The first shadow candidate at `e1ab6f7` had 17 regressions across 20 paired comparisons. The revised pilot changes project boundaries, the review budget and corroboration rules. V2 remains available for replay.

### When a gap counts

- Runtime stays in agent analytics. Human credit comes from measured input or a bounded estimate. Manual work during execution still counts. A prompt cannot bridge the wait for its own run.
- A review needs a measured human prompt, a matching top-level run on the same device, project, adapter and task, a project operation, visible output and subsequent project input. A newer completion supersedes the older reply. Engine 1.4.1 makes one exception when a different task stops with an interruption and no visible output. A measured return to the original task can support review after that stop only. A prompt on another project interrupts the estimate even when its typing duration was zero.
- Review is estimated backward from the next action. A named follow-up uses 230 words per minute and an untied action uses 270. The estimate is capped at ten minutes. Reported presence, absence and focus can shorten it. These are budget parameters, not measurements of reading speed.
- Both ends of an ordinary gap must support the same project. The limit is 60 seconds. A recent check or qualified reply can support 90 seconds between observations with explicit projects if at least one is stronger than presence and no run crossed the gap. Inferred window activity yields to explicit focus on another project. Only the overlapping input for the next 30 seconds can move to that project, ending earlier on focus loss. A concurrent run there blocks this inference.
- A pair of automatic saves cannot earn time. A save needs nearby work on the same device. Without a recent check or reply, a save can bridge at most ten seconds away from the project.
- Editor and browser samples are limited to 20 seconds. Window reports allow up to 329 seconds because the recorder checks the five-minute flush threshold before joining the last input after a short silence. Older clients that send a single longer sample should split it at capture time.
- A foreground shell or editor failure followed by at least five seconds of sustained project activity can support reviewing the error for up to three times that activity, capped at 30 seconds. Leaving the project, locking, a competing prompt or overlapping agent work on the project blocks it.

### Paired evaluation

Run `python3 research/peer-benchmark/compare.py` with the pinned peers installed. Each pair uses the same 25 four-hour synthetic days per scenario family. Five generator sets run with default sensors and again with window and browser reporting. Batches start at days 0, 100 and 300. The command compares unrounded values for eight metrics, exits nonzero on any regression and never publishes a policy.

The pilot passed all 30 pairs. Missed work, invented time, their sum, struggle-time error, passive watching credit and unattended credit fell in every pair. Wrong-project credit fell in 24 pairs and tied in six. Loop detection F1 tied in all 30. In total, 204 measures improved, 36 tied and zero regressed. Struggle-time error fell by 0.48 to 3.76 percentage points. Unattended credit fell by 20 to 144 seconds per simulated hour and remains nonzero.

All three batches informed development. Passing this check covers aggregate metrics for these cases. It does not guarantee the outcome of an individual timeline, real-world attention, fraud detection or replay latency. A person thinking silently can produce the same record as someone taking a break. Independent validation should separate reading, interruption, dictation and unattended work, with voluntary labels, person-level splits and uncertainty reported separately.

## Strict V5 follow-up

[Strict V5](../policies/strict-v5.toml) is the current pilot. The [counting rules](productive-struggle.md#review-and-task-continuity) specify the limits and evidence. Run `python3 research/peer-benchmark/compare.py v4 v5` for paired replays on the same generated histories. Pass `v2 v5` to compare the older baseline. These histories exercise transitions between activities but predate the new input buckets. The engine tests in `strict_v2.rs` exercise those buckets separately, including rejected evidence. Neither test measures how often a real user was thinking.

On the 30 paired synthetic cases, V5 tied V4 in 29 cases. The remaining case (fresh, day 100, window and browser inputs) reduced missed time and total work error. None of the eight metrics regressed in either the V4 or V2 comparison. We rejected an earlier rule using just reply length and a measured return. It increased invented time in 14 cases and unattended time in four. The final rule requires varied input or a revision-linked check. We used the suite to revise that rule, so these are regression checks. Independent real-world validation still needs recordings with the new signal.

## Check capture before a session

Run `tandem doctor` on the recorder computer. It reports whether input timing is disabled, offline, unsupported, enabled without observations, or recorded on that computer over seven days. The per-source lines show which tools supplied timing. A zero is an observed value. A previous measurement cannot prove that the next prompt will have one. These timings estimate input around submissions. T3 currently supplies no verified selected-reply or composer interval.

For a local review check, use a trusted local VS Code window at the exact root of an already tracked project. Enable **Tandem › Review Capture** in user settings, open an existing file, then run **Tandem: Capture Health**. Drag to extend a selection and run the command again. A positive observation needs three distinct nonempty mouse selections from the same anchor, with consecutive gaps of at most 500 ms. The local recorder checks the canonical file and workspace against the same registered project at both ends. Pausing, locking, or a binding mismatch prevents verification. Focus, streaming output, a click, keyboard navigation and scroll alone cannot supply a review interval.

The probe uses the local editor connection. Paths stay on this computer. Selection text, coordinates, keystrokes and screenshots are never sent by the probe. At most 128 measured intervals stay in extension memory. Losing focus, changing editor, editing the document, disconnecting or disabling clears them. The probe adds no hours. The separate Project Signals setting controls legacy viewport estimates.

Run `tandem handoff` inside a tracked project for the latest local file revision and any passing or failing reports listing it for that task. Repeated reports leave the same summary. A task’s changed-file list cannot establish the exact tested snapshot. A missing report leaves the result unknown. This command does not change credit or request evidence.
