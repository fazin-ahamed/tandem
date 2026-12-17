# What to do about hours that cannot be told apart

Written 17 December 2026 from the v3 benchmark ([research-benchmark.md](research-benchmark.md)), the temporal ablation
and the v4 behavioural-evidence note. Everything measured here is on a fictional world.

## The problem, stated narrowly

On the same observations a segment can be real work or busy-looking activity. A bigger model does not fix that:
calibration gained 0.7% of error, the preceding segment under 1%, and attack credit did not move. Two things can still
help: **more evidence about the same moment**, and **a decision rule that is honest about what the evidence cannot
settle**. Neither needs content, keystroke timing or a new prompt for the person.

## Decisions

1. **Official hours stay on the strict rules.** A learned figure sets official hours only after it is checked against
   consented, builder-disjoint real labels and approved. The benchmark cannot supply that.
2. **Credit by an explicit risk target, not a percentile.** Use marginal risk control (SCoRE) with the expected
   over-credit as the score. It credits about twice as much legitimate time as one scale factor at strict targets, and
   its realized risk held on shifted builders where a scale factor overshot by 30% to 40%. Width-based abstention
   was worse and should not be built.
3. **Uncredited is provisional, not rejected.** What a policy withholds stays pending until later evidence arrives, and
   nothing the person does can lose it. Never show it as suspicion.
4. **Say what the number means.** Every figure names its denominator (`risk_of_credited`, `coverage`, marginal
   over-credit). "Over-credit" alone was ambiguous and is retired.
5. **The 40th-percentile bound stays a research setting.** It was one point on a trade-off curve.

## Build order (each step is measured before the next)

| # | What | Why it helps | How it is judged | Needs |
|---|---|---|---|---|
| 1 | Real negatives in the personal labelling tool: unproductive agent stretches, routine, unrelated | The only labelled data has almost no examples of what not to count | Held-out builders and days; over-credit per segment | Your answers |
| 2 | Run-level evaluation link: a person's follow-up counts only for the run it concerns | Removes credit for unrelated runs in the same project | Unrelated-run credit falls, legitimate delegated credit does not | Recorder events already carry run ids |
| 3 | Provider-verified checks: ask the CI provider for the check on the commit, instead of believing a client message | Proves "check X ran on commit Y", nothing more | Attack credit on runs with and without it | A provider token the person chooses to give |
| 4 | Tiny per-run state: which of about a dozen actions followed which, kept as counts | Dwell and repeat cycles that one segment cannot show | Beats the preceding-segment model on held-out harnesses | Real traces |
| 5 | SCoRE on real labels, with a monitor that falls back to strict when shift is detected | The one place the finite-sample bound can be checked | Realized risk against target on future days | Steps 1 to 3 |

## Not doing

A language model as judge, typing rhythm, paste ratio, biometric signals, mandatory check-ins, or a larger tree
ensemble. The first three cannot be tied to a proposition the program cares about, and a larger ensemble was shown here
not to move the error that is left.

## What would change this

Real labels showing the over-credit rate on real work, or a witness that separates the paired rows in the benchmark.
Until then these are designs with a synthetic benchmark behind them and no claim about real accuracy.
