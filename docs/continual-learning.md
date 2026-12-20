# Local neural learning

Tandem learns from a private snapshot and the local recorder journal. The experiment has no authority over official hours. The signed tree bundle, server policies, lock exclusions and project ownership rules stay in place. The network predicts a class for a ten-minute window. Its probabilities are not a duration.

## Evidence and targets

The initial import recognizes Claude Code, Qoder, Codex, T3 Code, oh-my-pi, OpenCode, Copilot CLI and Cline. Native sessions already identified as T3 sessions are excluded. The importer uses roles, timestamps, tool types, result status and origin markers. It discards message content and uses salted identifiers. The recorder supplies new windows after initialization. The timer never opens agent transcripts.

Each observed ten-minute interval contributes twelve features. Eight counts cover prompts, interventions, run starts, tool starts and ends, artifact changes, tests and builds. The remaining four capture distinct minutes with human evidence, the last human event's fractional position, distinct agent minutes and tool errors. The network sees this interval and its immediately preceding interval when both fall on the same local day. A gap yields zero prior features.

The main target is human work, useful delegated work, or other time. Human answers describe the majority of a window. Generated examples carry the fraction of labelled duration in each class and require at least 90% coverage. Only synthetic training builders contribute to initialization. Generated test builders are scored separately.

The auxiliary target answers one observable question. Was there human activity in the next ten-minute interval, conditional on seeing events there? Missing windows and midnight transitions give no target. A silent recorder cannot prove absence. Reading without touching a tool remains hard to detect, and an agent finishing a task cannot establish that someone used the result.

## Model and learning rule

With 24 inputs, 16 hidden units and four outputs, one checkpoint holds 468 scalar parameters.

```
h = tanh(log1p(x) W + b)
z = h V + c
p = softmax(z[0:3])
q = sigmoid(z[3])
L = mean(mask_class CE(y, p) + 0.35 mask_next BCE(return, q))
theta <- theta - 0.08 clip(gradient(L), -1, 1)
```

The two heads share the hidden layer. A new pair of observed intervals can update that layer even when no one has classified the work. Only answers and generated class targets supervise the class head directly. Prediction never becomes a training label.

Initialization takes 500 synthetic gradient steps and 250 adaptation steps. Each subsequent update takes 20 minibatches of at most 128 examples. A mix of up to 1,024 new pairs, 512 older pairs, repeated personal answers and 512 generated examples limits forgetting. The approach draws on [experience replay](https://arxiv.org/abs/1902.10486). The stored history retains answered windows plus the latest 16,384 windows. Consecutive observations must be in the same day split.

## Evaluation

The calendar split matches personal training. Three days in five train, one calibrates and one tests. The timer records next-action squared error before training on each incoming batch, following [delayed progressive validation](https://github.com/online-ml/river/blob/main/river/evaluate/progressive_validation.py). Compare this with a constant equal to the initial training prevalence. The periodic report also rescans held-out windows. Repeated reports are monitoring, not independent trials.

The candidate can replace the local reference only on a changed calibration sample with at least three days and five answers in each class. The mean multiclass Brier score must fall by more than 0.005 with no decline in human precision or recall. This is a minimum screening rule, not a statistical confidence guarantee. Promotion never changes the production model. Review fresh days, including absence and unrelated work, before making any claim about accuracy. Prompt-heavy convenience samples can distort precision through [selection bias](https://proceedings.mlr.press/v94/bekker18a.html).

## Running on Linux

Use a private directory outside Git. Python requires NumPy. Prepare events, answers and consent as described in [personal training](model-pipeline.md#a-model-from-your-own-sessions). Keep at least one pair of consecutive observed training intervals. Set `folder` to that directory and `generated` to a new scratch path.

```sh
target/release/tandem-research model synthetic "$generated" --seed 3127 --builders 120 --days 4
python3 research/continual.py "$folder" --initialize "$generated"
python3 research/continual.py "$folder"
```

The report calls the continuously updated candidate `net` and the gated reference `best`. Test support is ordered human, delegated, other. Undefined precision or recall is null. The generation counts training batches, while promotions count reference changes.

Activate the Python environment that has NumPy. The following setup checks the interpreter with the timer's flags and saves its absolute path, including a virtual environment if active. Keep that environment installed. Repeat setup if the interpreter moves or the scripts change.

```sh
python_path=$(python3 -EB -c 'import numpy, sys; print(sys.executable)') || exit 1
install -Dm700 -t ~/.local/share/tandem/learning research/continual.py research/personal.py
printf 'TANDEM_PYTHON="%s"\n' "$python_path" > ~/.local/share/tandem/learning/python.env
install -Dm600 -t ~/.config/systemd/user research/systemd/tandem-learn@.*
systemctl --user daemon-reload
instance=$(systemd-escape --path "$folder")
systemctl --user start "tandem-learn@$instance.service" &&
  systemctl --user enable --now "tandem-learn@$instance.timer"
```

The timer checks about twice an hour. It defers when paused, when any events await upload, within five minutes of a recorder event, below 512 MiB of free disk or under sustained CPU, memory or I/O pressure. The thresholds use Linux PSI some averages over 60 seconds of 20%, 5% and 5% respectively. It checks again before saving. Training waits for the following interval and ten extra minutes for late events. Events arriving after the cursor advances are omitted. Scheduling uses the local computer's workload. There is no server traffic or remote training job.

The service has a 15% single-core quota, 192 MiB memory limit, 60-second timeout and idle I/O priority. It reads SQLite in read-only mode. A lock serializes updates and an atomic rename protects the previous checkpoint. The local state contains timing metadata and model weights and must remain private.

```sh
systemctl --user disable --now "tandem-learn@$instance.timer"
systemctl --user stop "tandem-learn@$instance.service"
python3 research/personal.py forget "$folder"
```

Forgetting deletes the answers and the trained models in that directory. Event snapshots and signing keys remain separate. Stop the timer before moving the folder or changing time zones.

## Shared learning on Nest

Settings → Learning controls a separate experiment. It defaults to off. Pairing, answering fictional research questions and consenting to personal training grant no permission here. Only a member session can change enrollment. The server uses events already synced after enrollment, starting at the next full UTC interval. No local checkpoint, transcript, personal answer or local training report enters this pipeline.

The API worker checks hourly. It defers to due ledger work, takes a transaction-scoped advisory lock and limits SQL statements to three seconds. A daily rotating sample covers up to 128 accounts. Each contributes at most 3,000 recent events from seven days and 144 consecutive ten-minute pairs. The oldest window can be partial at the event cap. A full interval of grace allows for late uploads. Missing next intervals supply no label.

Inputs are log-scaled counts of human events, agent events, prompts or interventions and tool starts, plus the fraction of minutes with human activity and the position of the last human event. The target is any human event in the following observed interval. The network has eight tanh units and a sigmoid output. Its 65 parameters start with a synthetic checkpoint. Reproduce it with NumPy and the release research binary.

```sh
target/release/tandem-research model synthetic "$generated" --seed 1000 --builders 180 --days 4
target/release/tandem-research model synthetic "$retry" --seed 81293 --builders 12 --days 4 --focus retry --focus-percent 70
OPENBLAS_NUM_THREADS=1 python3 research/shared_seed.py "$generated" "$retry" > shared.json
```

The seed trained on 9,184 generated pairs plus 997 targeted retry pairs. It achieved Brier loss 0.13503 on the original 3,106 generated test pairs versus 0.22219 for training prevalence. On a retry stress set (seed 81949, 60 builders, three days, 70% retries), error fell from 0.15784 to 0.07273. On a fresh general sample (seed 714291, 150 builders, four days, 2,644 test pairs), it rose from 0.14322 to 0.14690 versus a constant 0.23702. These scores measure the simulator. The Rust parity test checks the network against NumPy.

Member ID assigns each participant to exactly one of training, validation or testing. Each group needs ten contributing members, with at least 100, 50 and 50 pairs respectively. Within the training and validation groups, each member belongs to one of four stable partitions. Each partition keeps an independent network. Changed examples trigger 24 full-batch gradient steps for that partition when it has both training and validation windows. Validation loss must improve by more than 0.0001 to keep the new weights. The update number counts evaluations, including rejected candidates. Only the held-out test loss and constant baseline are reported. Repeated measurements may reuse test windows.

The forecast averages the four predictions. A partition without a checkpoint uses the synthetic seed. Withdrawal or account deletion cancels stale in-flight fits and clears only the partition that used the member for training or validation. Test members never change weights. Aggregate scores are withheld until the next eligible evaluation. Ordinary event retention still applies. The shared forecast is an auxiliary research task. It cannot decide whether development was useful, release a signed time model, or change official hours.

## Calibrating the time model

The time model learns from a different target than the next-action forecast. Settings → Learning offers members who opt in a choice of up to twelve recent closed ten-minute windows with model credit from the last day. The review form does not display the model prediction. The member reports zero to ten minutes of their own work across projects. Unattended runs do not count. A missing answer has no target.

The server recomputes the prediction from the member's current signed model revision. It refuses fallback estimates, stale choices and duplicate answers. Each account-linked record contains the window start, release, original and adjustable milliseconds, and the answer. The retention worker removes records older than 30 days. Leaving shared learning deletes the answers. Withdrawal and retention delete each review’s error scores with the review. When a member requests an estimate, the server calculates the adjustment using only remaining scored reviews for that release. Estimates disappear if the remaining reviews fail the eligibility or accuracy checks.

For each span let H be credited human milliseconds, C total credited milliseconds, and D the duration owned by the span. The adjustable amount is min(H, D − C) for spans from the current release and zero otherwise. The calibrated estimate adds a learned fraction of this amount to H. It can never grant time in excluded intervals, take delegated time or exceed the span. Fully credited intervals stay fixed. Completely missed sessions need recorder fixes.

The hourly worker records absolute errors for nine fractions from −1 to +1 in quarter steps for up to 4,096 unscored reviews. Each estimate uses the latest 4,096 scored reviews for its release, with at most 24 per member. The server minimizes mean absolute error in milliseconds, weighting each represented member equally. If the calibration query exceeds 500 ms, the original estimate remains available without a correction. All three account groups must have at least ten members and 30 windows each. The winning training adjustment must reduce mean error by over five seconds per window in both other groups. Because these groups are reused as release checks, reported errors are monitoring results on volunteered windows, not an independent estimate for all users.

Projects → Measurement → Experimental estimates shows the calibrated personal time beside the original when the checks pass. The release digest prevents applying a correction to a different time model. This is a fitted output layer. It does not rewrite signed tree weights, historical ledgers, official hours or rankings.
