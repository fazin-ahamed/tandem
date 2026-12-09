# Training, serving and replaying a model

[Back to the README](../README.md)

A learned estimate is experimental and shown only to its owner, and `strict-v1` is the counted figure, unless the
operator [lets a model set it](#letting-a-model-set-the-official-hours). No model trained on made-up data says
anything about real work.

## From labelled sessions to a signed bundle

A dataset is a folder with `dataset.json` ([format](../crates/research/src/dataset.rs)): sessions of events and
labelled stretches, with each builder in one split only. Real sessions need a consent reference. To try the whole
route without any, write a made-up one:

```sh
tandem-research model synthetic data --seed 1 --builders 40 --days 3
tandem-server export-features data --out rows.jsonl          # the same projection serving uses
python3 research/train.py rows.jsonl --out tree.json --parity parity.json
tandem-research model keygen key                             # keep key/signing.seed to yourself
tandem-research model package --rows rows.jsonl --tree tree.json --parity parity.json \
  --key key/signing.seed --out bundle --name synthetic-1 --delegation --report report.json
tandem-research model verify bundle --trust key/trust.json
```

Packaging refuses to sign unless the Rust runtime reproduces the trainer's predictions. The report scores the
held-out builders, row by row. On made-up data that score only says how well the model recovers the generator's own
assumptions.

## Scoring whole days

Row scores skip most of what serving does (abstention, the bounds below, overlap between projects), so score the
count itself:

```sh
cargo build --release -p tandem-server
python3 research/evaluate.py data --bundle bundle --trust key/trust.json --split calibration
```

It replays each held-out day through the server's code, up to the dataset's cutoff, and compares every way of
counting with the labels: `strict-v1`, `delegated-v2`, both model lanes, and a plain timeout rule whose length is
chosen on the calibration days. Only labelled time is judged; unlabelled time and time labelled `unknown` are
neither right nor wrong, and the report says what share of the observed span was labelled. It stops if any count
breaks its own invariants. Settle settings with `--split calibration` and look at `--split test` once.

## A model from your own sessions

With nobody else's labels, you can still train on your own and keep improving it:

```sh
cargo build --release -p tandem-server -p tandem-research
python3 research/local_traces.py --out ~/tandem-traces --names   # what happened, from your agent logs
python3 research/personal.py label ~/tandem-traces               # ten questions about recent stretches
python3 research/personal.py train ~/tandem-traces               # train, sign, score and replay
```

Run the first two again every few days and train when you have new answers. `train` writes the bundle, its key and
a report into the same folder, and prints the settings that serve it.

What goes in:

| Source | Used for | Share of training weight |
|---|---|---:|
| Your answers | Training; calibration and scoring once 12 fall on held-out days | 0.5 |
| Rules: two silent minutes before a typed prompt are work, long input-free stretches are absence | Training only | 0.2 |
| Made-up days | Training; calibration and scoring until you have enough answers | the rest |

Whole days are held out (every fifth day scores, every fifth calibrates). The bundle is marked `personal`: it loads
only where unrepresentative models are allowed. Until the report says it was scored on your days, its numbers
describe made-up data. Even then they describe one person, and answers given from memory.

## Serving it

| Setting | Meaning |
|---|---|
| `TANDEM_MODEL_DIR` | The bundle folder |
| `TANDEM_MODEL_TRUST` | `trust.json`: the keys allowed to sign |
| `TANDEM_MODEL_ALLOW_SYNTHETIC` | Needed for a model trained on made-up data or on one person |
| `TANDEM_MODEL_MEMBERS` | Member ids (the `id` in `/api/v1/me`), comma separated, that the model may serve. Required for a model trained on one person. Without it any other model serves everyone |

The server loads the bundle again every five minutes, so replacing or removing it takes that long to apply. A
model trained on real data is served only while the release registry points at its manifest digest.

### Letting a model set the official hours

`TANDEM_OFFICIAL_MODEL=true` publishes the model's estimate of the person's own time as the official figure, under
its own policy, `model-v1` (`metric_definition: model_estimated_human_time`), so a program can tell it from the
strict count. Give the setting to the server, the worker and retention alike.

- The dashboard says the hours are estimates, and that the model was trained on made-up data when it was.
- `strict-v1` is still computed and kept, and history frozen by retention is carried over, so turning the setting
  off returns to the strict figure.
- Where no model answers (none loaded, expired, it failed, or the history passes 200,000 events) the strict rules
  count, and the figure's `metric_definition` says so.
- Every recount reads the whole retained history; there are no checkpoints in this mode.
- A member's hours can go down as well as up compared with the strict count.

The bundle in `models/synthetic-v1` was trained on made-up days. Nothing is known about its accuracy on real work.

### What a model may claim

A model is asked about each recorded segment and about the quiet stretches near something the person did, cut into
two-minute pieces. Its answer is then bounded, whatever it says:

- **Observed is not inferred.** A quiet piece records no observation. It carries separately how much of it lies
  within reach of the person's acts, which permits an estimate there and nothing more.
- **The person's time** goes only within ten minutes of something they did (a prompt, an edit, a test they ran).
  The span is cut at that boundary, so credit never lands past it. Ten minutes is a choice, not a measurement.
- **Delegated time** goes only while the linked task's own agent was observed executing. Another task running in the
  same project does not count.
- **Evaluation** of agent work is a check, a preview, an intervention, a commit, or an edit that names the task or
  changes a file the agent changed. Typing something else later is not evaluation.
- **Devices** keep lock, sleep and pause apart (waking does not end a pause), one locked device is not absence while
  the person acts on another, and a device's "still here" lapses when it falls silent.

### Reading the experiments

On-request estimates read the newest 50,000 events and say so (`partial`) when older ones were left out. They are
cached until the member's evidence revision (a counter that moves when events are added or removed), the model, the
policy or the cutoff changes. The cutoff is never ahead of the request. The stored `learned-human-v1` shadow still
reads the whole retained history on each full replay (see [capacity](capacity.md)).

## Replaying your own agent history

`research/local_traces.py` turns T3 Code, Claude Code, Codex, Qoder and omp logs on your computer into Tandem
events. It keeps times, kinds of event and who started each turn, and writes no prompt, answer, command, output or
path. It refuses to write inside a repository: the result is still a record of when you worked.

```sh
python3 research/local_traces.py --out ~/tandem-traces
tandem-server replay ~/tandem-traces/events.jsonl --model-dir bundle --model-trust key/trust.json
```

Each policy and pass in the output carries a `broken` list: credit that overlaps, projects or days that do not add
up, a day longer than a day. It should be empty. `--labels <file>` also judges each count against labelled
stretches, and `--cutoff-ms` reads up to a given instant.

These traces alone are not training data. They have no labels, they come from one person, and they miss editor,
terminal, browser, focus and lock events, so assessment of an agent's work barely appears in them. They are useful
for testing the engine on real shapes and sizes: the first replay found that the delegation experiment gave the person's
share to quiet agent execution.

## Other settings

| Setting | Default | Meaning |
|---|---:|---|
| `TANDEM_WORKERS` | 2 | Members recounted at once |
| `TANDEM_RECOUNT_SECONDS` | 3 | How long new activity waits before a recount; reading the member's hours ends the wait ([capacity](capacity.md)) |
| `TANDEM_FULL_REPLAY_SECONDS` | 3600 | How often a member's whole history is replayed; 0 replays on every change |
| `TANDEM_MAX_REQUESTS_PER_SECOND` | 1000 | Requests one process answers, across everyone |
| `TANDEM_DB_CONNECTIONS` | 20 | Database connections per process |
| `TANDEM_EXPERIMENT_DAYS` | 14 | The stored experiment is computed only for members who looked this recently; 0 computes it for everyone |

Between full replays the published figure resumes from a checkpoint, which needs a quiet stretch of two hours with
no run or session crossing it. The owner-only experiments wait for the next full replay, so they can be up to that
interval behind, and catching up needs a worker running.
