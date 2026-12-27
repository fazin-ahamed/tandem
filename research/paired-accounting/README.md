# Comparing human time locally

A four-hour difference between two totals can hide much more disagreement. If A counts hours 0–4 and B counts hours 1–9, they agree for three hours. A counts one hour on its own and B counts five. The net gap is four hours, while the disputed intervals add up to six.

## Inputs

Use the same half-open UTC window, local calendar, device and project filters, imports and sync cutoff. Record both policy versions and ledger revisions. A program API may add editor time that the personal dashboard excludes. A local replay can lack earlier estimates carried forward by the server. If the scopes differ, report that limitation.

The default format for both files is a JSON array of disjoint account-wide human intervals. Every row has three integers, `[start_ms, end_ms, weight_ppm]`. Use Unix milliseconds and weights from zero to 1,000,000. An interval at full weight contributes its entire duration. Use the original interval boundaries. Rounded dashboard seconds lose precision.

Run from this directory.

```sh
python3 compare.py tandem-normalized.json kairos-normalized.json \
  --start-ms 0 --end-ms 32400000
python3 -m unittest -v
```

The tool clips intervals to the window and rejects overlaps within either input. Output contains aggregates only. `exact_ppm_ms` holds the integer weighted integrals before rounding. No network, credentials or account changes are involved.

## Local Kairos reports

Pass `--kairos` when the second file is the JSON array from `kairos report --date YYYY-MM-DD --json --spans`. For a longer range, concatenate the rows from the daily arrays. The first file still contains normalized Tandem intervals. Keep the original reports private. The tool ignores project identifiers.

The comparison rounds each epoch-second boundary to the nearest millisecond, reports intervals that collapse at that resolution, and rejects unknown classes and overlaps across classes. For each class, `b_ms` is Kairos time, `both_ms` measures shared interval extent, and `b_excess_ms` is the weighted difference where Kairos is higher.

## Interpreting the result

Disagreement can reflect sync, device coverage or different policies. Accuracy needs independently labelled work. Include random samples of agreement, disagreement in both directions, and intervals neither tracker counted. Keep ambiguous periods separate. Test on unseen users and tasks, reporting both missed work and incorrectly credited time.

`activity_clock.summarize` unions supported human intervals and agent intervals across all projects. The owner dashboard implements the same arithmetic in Rust. Agent activity outside supported human intervals cannot establish whether the person was away. The official total still uses weighted human credit.

The optional budget in the Python prototype supplies a hypothetical upper bound on delegated time. It has no effect on program hours.

## Prospective pilot

Use `pilot.py` locally with consenting participants and prespecify the dates, quotas, seed, and tracker definitions. Freeze the baseline and candidate on identical future windows. Feed `sample` a sorted stream of nonoverlapping one-second windows with known baseline and competitor presence, including verified absence on both. Keep excluded or unavailable source windows in a separate coverage count. Include any positive overlap in a second. Only give the shuffled times to the independent labeler. Retain the stratum key and population counts locally.

Label quiet work, away, dictation, typing, multiple devices and switches with an independent opaque project token. Mark mixed or ambiguous seconds uncertain. Pass `evaluate` exact credited milliseconds for each second from the original weight origin and project tokens for both methods. A known zero is `(0, None)`. Missing entries remain unknown. Only seconds with both observations enter the paired error totals. A known observation without its counterpart contributes to unpaired coverage. Report each stratum separately, including unknown coverage. Raw totals from balanced samples do not estimate a whole week. Do not upload participant traces, use a competitor as ground truth, or backfill old gaps.

Use `pilot.by_context` to report the same evaluation for overlapping project switches, multiple devices, IME and assistive input. These are context tags only. Keep work, away and uncertain labels independent. Never sum the context groups. The offline return test in `crates/engine/examples/context_shadow/returns.rs` hides the middle of a measured interval and swaps one parent field at a time. It checks linkage and interruption behavior only. Neither this test nor a scratchpad edit identifies time spent thinking.

### Testing a threefold reduction in error

Use a complete, prespecified window on one account. Supply independent labels as `(start_ms, end_ms, possible_projects)`, where `{"A", "B"}` allows either project and `{None}` means away. All four methods need disjoint `(start_ms, end_ms, project, weight_ppm)` rows on that same clock. Use `(start_ms, end_ms, None, 0)` only for observed zero credit. Leave unavailable time uncovered. An account total or unassigned input burst cannot supply a project timeline.

```python
from pilot import threefold_gate

result = threefold_gate(start, end, labels, baseline=shipped, candidate=trial,
                        kairos=kairos, hindsight=hindsight, excluded_ms=omitted,
                        min_work_ms=work_floor, min_away_ms=away_floor,
                        min_reference_error_ms=error_floor)
```

Fix positive floors before collection. Report any excluded duration, even if removed before input. Missing labels, incomplete coverage, exclusions, too little unambiguous work or away time, or too little error from any reference make the result inconclusive.

Error is credited away time plus work missed on the correct project. Wrong-project credit incurs one error. `met_on_window` requires each peer's error to reach at least three times the candidate's error under every allowed label. The candidate must also improve on shipped Tandem without increasing missed correct work, wrong-project credit or credited away time. `bounds_ms` gives conservative ranges for losses and differences at the original integer weight precision. A result that depends on disputed labels is inconclusive. This test describes one window. Synthetic cases cannot establish real-world performance or statistical significance.
