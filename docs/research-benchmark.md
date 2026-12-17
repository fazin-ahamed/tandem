# Research benchmark on the v3 fictional dataset

`research/benchmark.py` re-runs the December 2026 fictional benchmark (288,000 ten-minute segments, 2,400 builders,
builders never shared between train, calibration, test and shift) and asks what its own report left open. Everything
is synthetic. It shows how an estimator behaves in a designed world. It says nothing about accuracy on real work, and
no model trained on it may set official figures.

```sh
python research/benchmark.py dataset.npz --out benchmark.json   # needs numpy and scikit-learn
```

## Results (17 December 2026, seed 20261217, test and shift builders)

Error in minutes per ten-minute segment. "Over" is credited time that was not there, as a share of true time. "Under"
is true time that was not credited. "Attack" is the mean credit on segments built to look busy with no real work
(true mean 1.45 on test, 1.52 on shift).

| Estimator | Test MAE | Test over | Test under | Test attack | Shift MAE | Shift over | Shift attack |
|---|---|---|---|---|---|---|---|
| Rules (interaction, only when linked to an objective) | 4.279 | 5.6% | 82.1% | 3.54 | 4.618 | 6.0% | 2.42 |
| Boosted trees, as reported | 1.958 | 20.3% | 19.8% | 4.72 | 2.287 | 24.2% | 5.14 |
| Boosted trees, calibration fitted on calibration builders | 1.945 | 20.7% | 19.1% | 4.75 | 2.276 | 24.8% | 5.21 |
| Lower bound, 40th percentile | 1.963 | 13.4% | 26.8% | 3.67 | 2.306 | 16.3% | 4.02 |
| Lower bound, 25th percentile | 2.351 | 6.4% | 41.7% | 2.37 | 2.747 | 7.7% | 2.46 |
| Lower bound, 15th percentile | 4.235 | 0.7% | 86.0% | 0.36 | 4.426 | 0.9% | 0.35 |

What this says:

- The reported error reproduces (1.958 against 1.959 reported; 2.287 against 2.283 on shift).
- Fitting the calibration builders, which the original report scored but never used, helps by about 0.7% of error.
  Calibration is not where the error is.
- A 40th percentile lower bound costs nothing in error (1.963 against 1.958) and cuts over-credit by a third and the
  attack slice's credit by a fifth. Going lower trades legitimate time for safety quickly: the 25th percentile
  credits 42% too little true time to remove most over-credit.
- The attack slice is still over-credited at every setting that keeps legitimate time, because the attacks look like real
  work in these 20 features. Two rows with the same 20 features and different true time must get the same answer from
  an estimator that sees only those features, so on those 1,600 pairs its error is at least half the truth gap
  (1.938 minutes). That bounds this input on those pairs. It is not a floor for the corpus or for real work: more
  evidence about the same moment can separate them.
- Plain rules are safest on over-credit and credit 82% too little true time.


## Metrics, with their denominators

| Name | Meaning |
|---|---|
| Over (`overcredit_share`) | credited time that was not there, over all **true** time. Not a share of what was paid |
| `risk_of_credited` | credited time that was not there, over all **credited** time: the false-credit share of what is paid |
| `coverage` | true time that was credited, over all true time: how little legitimate work is left out |
| `worst_day_risk` | the 95th percentile of `risk_of_credited` over builder-days that were credited anything |
| marginal over-credit per segment | mean over-credit per segment with uncredited segments counted as zero. This is the quantity the SCoRE bound below controls |

## Temporal context

Adding the preceding ten-minute segment of the same builder (all a live estimate has) moves test error from 1.958 to
1.943 and shift error from 2.287 to 2.278. Attack credit barely moves (4.72 to 4.72 on test, 5.14 to 5.07 on shift). A
supplementary ablation sent with the dataset got the same picture (1.959, 1.940, 1.936 for none, preceding, and
preceding plus following; the following segment is retrospective only). Context helps by under 1%.

Read the pair result with care. Every pair is identical on its row, and none stays identical once the preceding
segment is added, but the pairs were made by copying a row to another place in the timeline, so their neighbours differ
by construction and the neighbours say nothing about the swapped label. That "no pair is identical" is true and says
nothing about information. The error change above is the honest measure.

## Choosing how much to credit

A single percentile such as the 40th is an arbitrary choice. Two principled alternatives were run, each chosen on the
calibration builders only and then read unchanged on test and shift.

**Scale and abstain by width.** One scale factor reaches 10% `risk_of_credited` at 31% coverage and 15% at 69%; on shift
the realized risk rises to 13.5% and 19.6%. Crediting only where the estimate is narrow does worse (4% to 8% coverage):
interval width is not a useful signal in this world. 5% was not reachable at all.

**SCoRE marginal risk control** (Bai and Jin, arXiv 2603.24704, algorithm 1). A segment is credited only when
(1 + the calibration over-credit at scores no higher than its own) / (n + 1) is at most alpha. Under exchangeability
this bounds expected over-credit per segment. The best score is the expected over-credit itself (their theorem 4.6),
learned here from out-of-fold training predictions.

| Target alpha (per segment) | Test realized | Test coverage | Shift realized | Shift coverage | One scale factor: shift realized, coverage |
|---|---|---|---|---|---|
| 0.005 | 0.0047 | 19.6% | 0.0041 | 14.7% | 0.0069, 10.1% |
| 0.010 | 0.0095 | 25.3% | 0.0075 | 19.6% | 0.0136, 19.2% |
| 0.020 | 0.0197 | 36.8% | 0.0158 | 29.5% | 0.0279, 34.5% |
| 0.040 | 0.0406 | 54.2% | 0.0358 | 45.0% | 0.0560, 55.0% |

At strict targets SCoRE credits about twice as much legitimate time as one scale factor at the same risk (19.6% against
10.0% on test at 0.005). At loose targets the two tie. More important here, the realized risk stays at or under the
target on the shifted builders, while a plain scale factor overshoots by 30% to 40% there. The bound is a finite-sample
guarantee only under exchangeability. Segments of one builder are not exchangeable, and the test figure overshoots the
target by up to 1.5%. The shift partition breaking it on purpose and not breaking the result is encouraging for this
generator and is not evidence about real work.

## What this is not

- Not real data. The features are abstract, not Tandem's own, and the NPZ is not a trainer input.
- Not a reason to change official hours. Official figures follow the strict rules until a model is trained on
  representative, consented labels and approved. The bounds above are a candidate policy layer for that day, and the
  percentile has to be chosen on real labels, not here.
- Builder-level intervals are in the JSON the script writes (`segment_mae_ci95`, `signed_bias_ci95`, resampling whole
  builders). With 300 builders per split they are narrow; they do not cover generator mismatch.
