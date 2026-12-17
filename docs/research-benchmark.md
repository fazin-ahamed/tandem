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
- The attack slice is still over-credited at every setting that keeps legitimate time. The attacks in this world look
  like real work in the features, so a better model cannot separate them. Two worlds with identical observations and
  different true time cost at least 1.938 minutes per segment (half the gap), which is most of the error left.
- Plain rules are safest on over-credit and credit 82% too little true time.

## What this is not

- Not real data. The features are abstract, not Tandem's own, and the NPZ is not a trainer input.
- Not a reason to change official hours. Official figures follow the strict rules until a model is trained on
  representative, consented labels and approved. The bounds above are a candidate policy layer for that day, and the
  percentile has to be chosen on real labels, not here.
- Builder-level intervals are in the JSON the script writes (`segment_mae_ci95`, `signed_bias_ci95`, resampling whole
  builders). With 300 builders per split they are narrow; they do not cover generator mismatch.
