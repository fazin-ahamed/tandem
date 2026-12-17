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

## Attack-specific, builder-level and unseen-attack risk

Marginal risk per segment is an average over everything, so it can look controlled while the attack rows carry
nearly all of the leak. (1000 segments with 10 fully credited fraudulent ones is 0.1 minutes on average and 100% on the
ten.) The benchmark now reports these separately, from the same v3 dataset and splits, so read them beside the table
above and not instead of it.

| Policy (test builders) | Attack over-credit share | Best-response attack minutes (of 10) | Worst builder, p95 | Builders with heavy attack share |
|---|---|---|---|---|
| Unmanaged boosted model | 33.6% | 7.69 | n/a | n/a |
| One scale factor, alpha 0.02 | 8.9% | 2.96 | 21.4% | 23.0% |
| SCoRE alpha 0.02, attacks seen in training | 0.2% to 0.3% | not reported | not reported | not reported |
| SCoRE alpha 0.04, attacks seen in training | 1.6% to 1.9% | 2.5 to 2.9 | about 25% | about 24% |
| SCoRE alpha 0.02, attack unseen in training | 10.0% (test), 9.1% (shift) | 8.5 | n/a | n/a |
| SCoRE alpha 0.02, attack unseen in training and calibration | 12.5% (test), 11.0% (shift) | about 8.9 | n/a | n/a |

Three readings, none of them comfortable:

1. SCoRE bounds the aggregate it was told to bound. For the attack it had seen in training it also drove attack credit
   to near zero, but that is the learned score memorising one attack family, not a detector of fake-busy work.
2. When the attack was withheld from training, the realized aggregate (0.0191 test, 0.0224 shift at target 0.02) still
   looked controlled while 10% of the attack time was credited and an attacker choosing the best-looking rows got
   8.5 of 10 minutes through. With the attack also withheld from calibration the aggregate itself exceeded the target
   (0.0235, 0.0273). The guarantee needs exchangeability, and a new attack is not exchangeable with the calibration set.
3. Builder-level calibration (resampling whole builders, 90th percentile of the resampled risk) removes the 1.5% test
   overshoot: realized 0.0043, 0.0089, 0.0191, 0.0394 at targets 0.005, 0.01, 0.02, 0.04, with coverage 18.6%, 24.7%,
   36.2%, 53.5%. That fixes correlation inside a builder. It does nothing about a new attack.

So the earlier status stands corrected: SCoRE manages aggregate deployment risk and selects segments to trust. It does
not distinguish fake-busy from genuine work, and no result here says it does.

## Matched adversarial benchmark (`research/adversarial.py`)

A second generator, written independently of the v3 dataset, builds matched legitimate and fraudulent segments from
mechanisms: 900 builders, 20 days, 12 slots a day. Legitimate families are human coding, human reading, repeated
debugging with failures, unattended agent work, collaboration, and unfamiliar workflow. Attack families are heartbeat
spam, an agent loop, unrelated evaluation, duplicate concurrent agents, prolonged waiting, and forged client telemetry.
One builder in eight cheats on about 35% of segments with one favourite family. Evidence comes in five cumulative groups:
activity, causal links (objective link, same-run evaluation), information (new error signatures, artifact changes, state
transitions), presence (contradiction with a human-absent signal), and an independent witness (provider-verified check).
Estimation is the same pipeline as above (builder-level SCoRE on a learned expected over-credit score). Attack families
are held out one at a time: the family is absent from training and from calibration, then scored on test builders.

Precision and recall at alpha 0.01, the strictest tried (`precision of credited` is legitimate minutes among credited
minutes):

| Evidence | Held-out family | Precision | Legit recall | Unattended recall | Attack unsupported share | That family credited |
|---|---|---|---|---|---|---|
| Activity only | none (all seen) | 97.5% | 46.5% | 0.3% | 0.9% | n/a |
| Activity only | heartbeat spam | 95.8% | 47.3% | 0.9% | 16.7% | 90.0% |
| + causal links | heartbeat spam | 95.9% | 47.9% | 1.8% | 15.9% | 86.1% |
| + information gain | heartbeat spam | 96.3% | 50.8% | 24.5% | 14.6% | 75.7% |
| + presence | heartbeat spam | 96.5% | 51.5% | 29.7% | 13.2% | 68.3% |
| + independent witness | heartbeat spam | 96.4% | 51.8% | 34.9% | 13.7% | 68.9% |
| + monotone evidence priors | heartbeat spam | 96.4% | 50.7% | 29.4% | 13.5% | 65.8% |
| Activity only | forged client | 97.1% | 47.1% | 2.2% | 4.6% | 18.9% |
| + independent witness | forged client | 97.2% | 53.6% | 42.5% | 7.1% | 30.1% |
| + monotone evidence priors | forged client | 97.2% | 53.7% | 42.7% | 6.8% | 28.9% |

Legitimate-recall against attack-credit curve for the full evidence set, attacks all seen in training:

| alpha | Precision | Legit recall | Unattended recall | Attack unsupported share |
|---|---|---|---|---|
| 0.01 | 97.7% | 50.8% | 34.2% | 1.4% |
| 0.02 | 96.7% | 74.9% | 72.7% | 4.1% |
| 0.04 | 95.4% | 95.9% | 95.3% | 16.7% |

With the independent witness and a held-out heartbeat spam, 70% of that attack is credited at alpha 0.02 and 72% at 0.04.
With a held-out forged client it is 64% and 75%.

What this supports, and what it does not:

- Precision of credited minutes sits at 95% to 98% everywhere. The proposed target of 95% or more is met in this
  generator for every row. That is the cheap number, because withholding most of the time keeps precision high.
- The other targets are not met together. At alpha 0.02 with all attacks seen, legit recall is 74.9% (target 90%),
  unattended recall 72.7% (target 85%) and attack credit 4.1% (target at most 5%). At alpha 0.04 recall passes (95.9% and
  95.3%) and attack credit is 16.7%. No tried point satisfies all four. A held-out attack never reaches 5%: the best
  held-out heartbeat spam figure is 65.8%, the best forged client is 28.9%.
- Evidence helps in the order one would hope, but not enough. Each extra evidence group lowers held-out heartbeat spam
  credit from 90.0% to about 66%, and lifts unattended recall from 0.3% to about 35% at alpha 0.01. The independent
  witness adds little on top of presence in this generator.
- Forged client telemetry stays credited at about 30% even with the independent witness. A builder with CI does better
  than one without (25.0% against 33.4%). The reason is structural, not tuning: when the client lies and nothing outside
  it checks, genuine and fraudulent activity are the same observations. No estimator can separate them, and a better
  one would be overfitting the generator.
- Monotone priors (more progress evidence may only raise credit, more loop or wait evidence may only lower it) were set
  before any result. They lowered held-out credit slightly (66%, 29%) and cost almost nothing in recall. They are
  kept as a guard against inventing credit for an unfamiliar pattern.
- Every relationship in the generator is my assumption. The legit recall of about 50% at strict alpha and the
  attack-credit levels are a property of those assumptions, not measurements of real work. They show which comparisons
  fail, not how much real work would be credited.

## Mathematical limits and costs

- Marginal risk control is an expectation over the segment population. It says nothing about a given family, builder or
  task. It needs exchangeability between calibration and deployment. Builder-level resampling fixes within-builder
  correlation, not a new attack or drift.
- Where genuine and fraudulent behaviour produce the same observations the posterior is flat and no score can
  separate them. The only honest outputs are to leave the time pending or to ask for outside evidence.
- Cost: the full pipeline over 900 builders and 5 estimator sets and 4 held-out settings runs in about 21 seconds of
  wall time on a laptop-class machine (100 seconds of CPU); the cluster bootstrap is 300 draws over 201 cuts per
  calibration set. A segment is scored by one small tree ensemble with at most a dozen counters. No language model, no
  content, no continuous capture.
- Assumptions to carry forward: segment features are honest counters, the provider witness is honest when present, the
  attacker is aware of the model only through realised credits, and no attacker controls the provider.
