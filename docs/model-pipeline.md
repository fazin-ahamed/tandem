# Training, serving and replaying a model

[Back to the README](../README.md)

Everything a learned estimate does is experimental: it is shown only to its owner, `strict-v1` stays the only
counted figure, and no model trained on made-up data says anything about real work.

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
held-out builders. On made-up data that score only shows the made-up classes are easy to tell apart.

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

The server loads the bundle again every five minutes, so replacing or removing it takes that long to apply. A
model trained on real data is served only while the release registry points at its manifest digest.

Whatever a model says, it can give the person no time farther than ten minutes from something they did (a prompt,
an edit, a test they ran). Past that an agent's activity counts as unknown in the human lane. Delegated credit has
its own gates. Ten minutes is a choice, not a measurement.

On-request estimates read the newest 50,000 events and are cached until the member's events, the model, the policy
or the cutoff change. The stored `learned-human-v1` shadow still reads the whole retained history on each full
replay (see [capacity](capacity.md)).

## Replaying your own agent history

`research/local_traces.py` turns T3 Code, Claude Code, Codex, Qoder and omp logs on your computer into Tandem
events. It keeps times, kinds of event and who started each turn, and writes no prompt, answer, command, output or
path. It refuses to write inside a repository: the result is still a record of when you worked.

```sh
python3 research/local_traces.py --out ~/tandem-traces
tandem-server replay ~/tandem-traces/events.jsonl --model-dir bundle --model-trust key/trust.json
```

Each policy and pass in the output carries a `broken` list: credit that overlaps, projects or days that do not add
up, a day longer than a day. It should be empty.

These traces alone are not training data. They have no labels, they come from one person, and they miss editor,
terminal, browser, focus and lock events, so assessment of an agent's work barely appears in them. They are useful
for testing the engine on real shapes and sizes: the first replay found that the delegation experiment gave the person's
share to quiet agent execution.

## Other settings

| Setting | Default | Meaning |
|---|---:|---|
| `TANDEM_WORKERS` | 2 | Members recounted at once |
| `TANDEM_FULL_REPLAY_SECONDS` | 3600 | How often a member's whole history is replayed; 0 replays on every change |
| `TANDEM_MAX_REQUESTS_PER_SECOND` | 1000 | Requests one process answers, across everyone |
| `TANDEM_DB_CONNECTIONS` | 20 | Database connections per process |
| `TANDEM_EXPERIMENT_DAYS` | 14 | The stored experiment is computed only for members who looked this recently; 0 computes it for everyone |

Between full replays the published figure resumes from a checkpoint, which needs a quiet stretch of two hours with
no run or session crossing it. The owner-only experiments wait for the next full replay, so they can be up to that
interval behind, and catching up needs a worker running.
