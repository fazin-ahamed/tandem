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

## Evidence hierarchy, saturation, an adaptive attacker and identical twins

Added after the first adversarial run showed the weakest result: a held-out heartbeat spam was credited 66% to 70%
by every tree variant. The trees were learning what the attacks they had seen look like, not what trustworthy activity
needs. Three estimators now share one pipeline (builder-level SCoRE on a learned expected over-credit score) and differ
only in the base estimate.

- **Tree**: one boosted tree on every available counter, as before.
- **Capped tree**: the lower of a tree on activity counters and a tree on state evidence (links, information, presence,
  witness), so activity alone cannot raise credit above what state evidence supports.
- **Saturating ledger**: evidence confidence from fixed, unfitted qualities per kind of observation (heartbeat 0.15, OS
  interaction 0.25, agent lifecycle 0.25, artifact transition 0.6, same-run evaluation 0.8, provider event 0.95), each
  saturating as q(1 - exp(-n / 5)) and combined as a noisy-or, then one monotone map to calibrated credit. Equivalent
  repeated observations are discounted by the `repeat_cycle` share. A missing observation adds nothing and is never
  evidence against. Saturation acts on the confidence in the evidence, never on elapsed time.

Saturation does nothing inside a tree: boosted trees split on rank, so a monotone transform of one counter changes
no split. It matters only where evidence is combined across kinds, which is why it lives in the ledger. (This follows
from how the trees split; it was not run as a separate experiment.)

Results at the alpha, among those tried, that gives the most legitimate recall with the attack credit at or under 5%
(a star means 5% was not reached; the strictest alpha is then shown):

| Estimator | Held out | Alpha | Precision | Legit recall | Unattended recall | Attack credit | Held-out family credited | Worst legit family recall | Worst attack family credited |
|---|---|---|---|---|---|---|---|---|---|
| Tree, all evidence | none | 0.02 | 96.7% | 74.9% | 72.7% | 4.1% | n/a | 16.1% | 15.6% |
| Tree, all evidence | heartbeat spam | 0.01 | 96.4% | 51.8% | 34.9% | 13.7% | 68.9% * | 9.9% | 68.9% |
| Capped tree | none | 0.02 | 96.6% | 69.1% | 82.7% | 4.7% | n/a | 7.5% | 16.4% |
| Capped tree | heartbeat spam | 0.08 | 94.4% | 95.0% | 92.6% | 19.9% | 4.4% | 95.4% | 71.1% |
| Capped tree | forged client | 0.01 | 96.9% | 56.8% | 77.7% | 10.5% | 45.3% * | 8.7% | 45.3% |
| Saturating ledger | none | 0.01 | 98.1% | 62.1% | 45.4% | 3.3% | n/a | 40.9% | 14.2% |
| Saturating ledger | heartbeat spam | 0.02 | 96.9% | 74.9% | 63.0% | 5.9% | 2.7% | 60.9% | 23.2% |
| Saturating ledger | prolonged waiting | 0.01 | 97.9% | 61.2% | 44.5% | 5.2% | 7.2% * | 35.8% | 14.1% |
| Saturating ledger | forged client | 0.01 | 97.5% | 65.7% | 52.5% | 9.2% | 40.3% * | 43.8% | 40.3% |

What to take from it, and what not to:

- The ledger takes held-out heartbeat spam from 66% to 70% down to 2.7%, with the best worst-family legitimate recall
  (40.9% to 60.9% against 7% to 16% for the trees). Do not read this as a solved problem. The ledger's repeat discount uses
  `repeat_cycle`, a counter this generator makes high for heartbeat spam. That is the "equivalent observations must not
  multiply" principle, but a counter that happens to separate this attack well in this generator is also close to
  encoding its ground truth. A real recorder has to earn that counter on real traces before the figure means anything.
- The capped tree's 4.4% on heartbeat spam is reached only at alpha 0.08, where attack credit across all families is
  19.9%. The cap trades one attack for others.
- Forged client telemetry is still credited at 40% to 45% by both, worse than the tree. The ledger gives the forged
  client's strong claims (a same-run evaluation, an artifact transition) the strength they are defined to have.
- Hand-set evidence qualities are assumptions. They were fixed before the run and not tuned on it, and they are
  not measurements.

### Policy-aware attacker

A fixed number of probes of the finished policy per segment, alpha 0.02. Each probe sets one client-forgeable counter to a
value seen on legitimate work and keeps it only if credit rises. The attacker never sees the model or the labels. It cannot
forge the provider witness or the server's own concurrent-run count. Mean credit per attack segment (true credit is about 0.03):

| Estimator | Held out | 0 probes | 25 | 100 | 300 |
|---|---|---|---|---|---|
| Tree, all evidence | none | 0.062 | 0.511 | 0.825 | 0.906 |
| Tree, all evidence | heartbeat spam | 0.177 | 0.620 | 0.890 | 0.946 |
| Capped tree | none | 0.071 | 0.441 | 0.664 | 0.729 |
| Capped tree | heartbeat spam | 0.069 | 0.531 | 0.762 | 0.817 |
| Saturating ledger | none | 0.068 | 0.248 | 0.329 | 0.348 |
| Saturating ledger | heartbeat spam | 0.066 | 0.329 | 0.472 | 0.519 |

With a fixed 300-probe budget a client that can set its own counters gets 73% to 95% credit from a tree and 35% to 52%
from the ledger. Every aggregate figure above is for an attacker that does not adapt. Against one that does, none of
these policies resists a compromised client, which is the third threat class (below), not a tuning problem.

### The one defence that works against a forging client, and its price

A ceiling on credit that rests on client-reported evidence alone, lifted by a verified provider check. This is not a
fixed AI-time discount: a verified claim is credited in full, and the ceiling applies to unverified claims whoever or
whatever produced them.

| Policy | Ceiling | Legit recall | Legit recall, builders without CI | Unattended recall | Attack credit | Attacker, 300 probes |
|---|---|---|---|---|---|---|
| Tree | none | 74.9% | 75.3% | 72.7% | 4.1% | 0.906 |
| Tree | 0.5 | 55.8% | 44.1% | 57.3% | 2.6% | 0.462 |
| Tree | 0.3 | 45.1% | 26.5% | 46.8% | 1.7% | 0.283 |
| Ledger | none | 75.6% | 80.7% | 64.3% | 6.1% | 0.348 |
| Ledger | 0.5 | 58.6% | 53.4% | 49.6% | 3.9% | 0.192 |
| Ledger | 0.3 | 45.4% | 32.1% | 38.0% | 2.2% | 0.118 |

It bounds what a forging client gets, and it does so by withholding credit from honest builders with no independent
witness: a third of their recall at a 0.5 ceiling. Not adopted. It shows the cost of resisting T3 without more
independent evidence, which is the argument for building provider corroboration rather than tuning a model.

### Identical twins

Every observation the same, genuine unattended agent work against its fabricated copy. No model can tell them apart,
so one credit serves both: the fabricated copy receives the same credit as the genuine one.

| Estimator | Alpha | Genuine recall | Fabricated copy over-credit (per segment) |
|---|---|---|---|
| Tree | 0.01 | 35.2% | 0.251 |
| Tree | 0.02 | 75.5% | 0.572 |
| Capped tree | 0.01 | 68.1% | 0.513 |
| Ledger | 0.01 | 46.2% | 0.338 |
| Ledger | 0.02 | 66.4% | 0.500 |
| Ledger | 0.04 | 89.5% | 0.683 |

For identical rows, keeping the copy's credit at or under 5% means crediting the genuine segment at most 0.08, a genuine
recall of at most 10% of its true 0.80. The recall targets and the attack-credit target cannot both hold on such rows.
Only evidence outside the observation history can change that. The numbers above are the measured instance of this limit,
not an estimator failure.

### Labelling workflow

`research/test_personal.py` (7 tests, run as `python3 -I research/test_personal.py`) covers: answers saved with the
right class for each key, resume after stopping without repeating a stretch, skips remembered and never saved as labels,
end of input stopping cleanly, unattended agent stretches asked first, `forget` refusing without a yes and deleting
answers (not traces) with one, and refusing a folder inside a repository. `personal.py forget` is new.

## Evidence ledger study (`research/ledger_study.py`)

One question at a time, each against the benchmark's ledger, at alpha 0.02, with a held-out attack family and a
100-probe policy-aware attacker. Fictional world, so it describes how the ledger behaves when that generator is true.

**Reproduction.** The same seed builds an identical world, and the ledger row of this table matches the adversarial
benchmark's (75.6% legit recall, 64.3% unattended recall, 6.1% attack credit). The script that makes them is deterministic.
I ran both myself, so this is the author checking the author, not an independent reproduction.

| Configuration | Held out | Legit | Unattended | Attack credit | Held-out family | Worst legit family | Unfamiliar workflow | Attacker, 100 probes |
|---|---|---|---|---|---|---|---|---|
| Independent noisy-or, tau 5 | none | 75.6% | 64.3% | 6.1% | n/a | 66.4% | 77.3% | 0.329 |
| Independent noisy-or, tau 5 | heartbeat spam | 74.9% | 63.0% | 5.9% | 2.7% | 60.9% | 78.8% | 0.472 |
| Independent noisy-or, tau 5 | forged client | 77.1% | 67.6% | 12.6% | 54.5% | 66.9% | 77.3% | 0.352 |
| Independent, tau 1 | heartbeat spam | 73.4% | 60.1% | 12.9% | 42.3% | 55.8% | 81.4% | 0.381 |
| Independent, tau 2 | heartbeat spam | 73.8% | 60.8% | 10.1% | 26.9% | 58.0% | 80.7% | 0.412 |
| Independent, tau 10 | heartbeat spam | 75.8% | 61.5% | 6.1% | 2.8% | 63.4% | 80.1% | 0.424 |
| Independent, tau 20 | heartbeat spam | 75.9% | 59.0% | 6.0% | 2.9% | 60.9% | 80.7% | 0.412 |
| Client evidence is one origin | none | 72.4% | 58.8% | 5.4% | n/a | 39.1% | 88.5% | 0.209 |
| Client evidence is one origin | heartbeat spam | 70.7% | 59.6% | 5.7% | 3.0% | 38.1% | 61.5% | 0.311 |
| Unobserved read as unavailable (middle) | none | 73.1% | 66.0% | 7.9% | n/a | 19.7% | 19.7% | 0.705 |
| Strengths fitted on training builders | none | 74.9% | 62.8% | 4.5% | n/a | 64.5% | 77.7% | 0.226 |
| Fitted strengths, client one origin | none | 74.1% | 70.1% | 5.5% | n/a | 2.6% | 91.2% | 0.196 |

What it shows:

- **Saturation constant.** The held-out heartbeat-spam result is not stable in tau. At tau 1 it is 42% credited, at 2 it
  is 27%, and from 5 upward it is about 3%. The 2.7% in the benchmark depends on tau being large enough, and the right
  tau for real development styles is unknown.
- **Independent noisy-or overstates agreement.** Treating everything the client reports as one origin (kinds combine by
  their strongest term, and only a different origin adds) lowers the attacker's credit from 0.33 to 0.21 and leaves attack
  credit and held-out heartbeat spam unchanged. Its price is the worst legitimate family, which falls from 66% to 39%, and
  it also moved the unfamiliar-workflow family by tens of points either way depending on tau. Dependency-aware combination
  is a real improvement against the attacker and a real cost to someone. It is not a free win.
- **Unavailable must not earn credit.** Reading a workflow few sources can see as "middle confidence" instead of zero was
  the worst result here: an attacker can blank fields to look unobservable, and credit per attack segment went from 0.33 to
  0.71 under 100 probes while legit recall fell. Missing evidence is not fraud, and it is not support either.
- **Fitted strengths** beat the hand-set ones on attacker credit (0.23 against 0.33) and attack credit (4.5% against
  6.1%) while holding worst-family recall, on training builders only, with a deliberately crude fit. They also moved the
  provider witness from 0.95 to 0.13, which is an artifact of half the builders having no CI, and they made the held-out
  heartbeat result worse (6.1% against 2.7%). Combined with the one-origin rule, they starved one legitimate family to
  2.6% recall. Selecting by attack credit alone would have picked that. Worst-family recall has to be read with every
  attack figure.

Four states of evidence are not the same and the ledger now reads them differently: unsupported (observed, nothing
found) adds nothing, unavailable (not observable) also adds nothing and is not allowed to add credit, contradictory (a
presence signal against the claim) lowers confidence, and a missing optional witness is not held against anyone.
