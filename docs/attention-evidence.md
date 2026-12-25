# How much human work did an agent turn involve?

[Strict v3](../policies/strict-v3.toml) runs in research only. The published policy remains [strict v2](../policies/strict-v2.toml). No installation or recorder permissions change. Do not use a discrepancy between the policies to accuse a builder of cheating.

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

Before promotion, collect voluntary, independently labeled timelines separating active review, manual work during execution, passive watching, off-task time and uncertain intervals. Split by person, keep a fresh test group untouched, and compare both missed work and false credit with uncertainty intervals by work style. Preserve uncertainty for disputed labels. Require evidence of lower false credit without worse work or loop-time error before changing any official figure.

## Strict v4 follow-up

[Strict v4](../policies/strict-v4.toml) is a shadow policy. It reduced total work error and unattended credit in every comparison below. **Keep v2 published.** V4 missed more genuine work in nine comparisons, increased invented time in two and assigned more time to the wrong project in four. Two struggle-time results were worse. The tests use synthetic data and cannot establish fraud or attention on a real device.

### When a gap counts

The recorder already tracks the agent's runtime. A ten-minute run can leave the same record whether someone is thinking or away. V4 adds no human credit for runtime itself. It keeps measured edits made during execution and separately estimates gaps supported by activity. This distinction matters when a person reviews one answer while another agent is still running.

- V4 shares v3's prompt-to-run matching and excludes unmeasured prompts, autosave heartbeats, held input and oversized samples. Lock and replay exclusions cut through samples. An edit that starts a second before unlock and lasts ten seconds can still supply nine seconds after unlock.
- A review estimate needs a requested reply with visible output, a completed run with a recorded project operation and a subsequent interaction on the same device and project. A later reply supersedes the earlier one. The baseline reading cap uses 255 words per minute. A follow-up on the same task with reported presence spanning the reply uses 110. A different named task requires a presence sample, and a late return after an absence can support at most a minute in the reduced-budget case. Neither rate is a measured reading speed.
- Ordinary gaps have a 35-second ceiling, rising to 60 seconds with nearby project context or window reporting. A recent check or qualified reply can support up to 150 seconds when activity brackets the gap and at least one observation is stronger than presence alone. The result of the check makes no difference. A prompt cannot bridge the wait for its own run.
- During execution, overlapping direct work still counts. Short gaps of up to 25 seconds can count between interactions. A window stay overlapping execution needs nearby project input to count the overlapping portion. Passive watching can therefore still be overestimated, especially with the window check enabled.

### Paired evaluation

Each comparison uses 25 four-hour synthetic days per scenario family. Five generator sets ran with the default sensors and with both the window check and browser extension. Days 0–24 were used during development. We fixed the candidate before replaying days 100–124. The new days use different seeds from the same generators, so they test repeatability within those generators. These 20 comparisons are related and are not 20 independent trials.

| Measure | V4 improved | Tied | V4 regressed |
|---|---:|---:|---:|
| Work error, missed plus invented | 20 | 0 | 0 |
| Unattended credit | 20 | 0 | 0 |
| Passive watching credited | 20 | 0 | 0 |
| Struggle-time error | 18 | 0 | 2 |
| Missed work | 11 | 0 | 9 |
| Invented time | 18 | 0 | 2 |
| Wrong project | 11 | 5 | 4 |
| Problem detection F1 | 0 | 20 | 0 |

The two struggle-time regressions were 12.09% to 12.20% on the tuning set with defaults (days 0–24), and 35.34% to 35.45% on sealed with both opt-ins (days 100–124). The same problem loops are detected by both policies. The time attributed to them can differ. All ten v4 arithmetic checks on days 100–124 reported 0.00 seconds per hour credited twice or changed by shuffled redelivery.

Full replay of 109,104 events in a 200-hour history took 134.89–141.51 ms with v2 and 137.05–137.64 ms with v4. These are the ranges of two run medians per policy, in v2, v4, v4, v2 order. Both use the same reusable canonical JSON buffer. There is no clear speed win between policies.

From the repository root with pinned peers available, run the comparison below. It builds the release benchmark, prints unrounded JSON for each pair and exits nonzero on any regression. It never publishes a policy. The second command reproduces a single comparison member with arithmetic checks.

```sh
python3 research/peer-benchmark/compare.py
cd research/peer-benchmark
cargo run --locked --release -- 25 sealed v4 windows browser start-day=100 metrics sums
```

**Remaining measurement limit.** Someone reading a difficult reply without typing can generate the same observations as someone taking a break. More tuning on these days cannot settle that distinction. To decide whether to change the estimate, evaluate independently labeled review, waiting, dictation, interruption and off-screen work with consenting participants, keeping uncertain intervals separate.
