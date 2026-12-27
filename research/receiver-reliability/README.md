# Recorder delivery and reordered machine endpoints

## Reproduce

Use a Linux host with a readable boot ID and uptime under `/proc`. The probe never pairs a device. Every hook runs as a separate process with a temporary home, state directory, tracked project and isolated environment. The release is [v3.0.0-beta.24](https://github.com/fazin-ahamed/tandem/releases/tag/v3.0.0-beta.24) at `55f9b910`, distribution commit `a937374c`. Use the verified x86-64 Linux archive with SHA-256 `0f33422ca6cec19b78f33fc472ae83785907cf650ef54430ba33400b2ee709ce`.

```sh
cargo build --locked -p tandem-recorder
python3 research/receiver-reliability/probe.py --release /path/to/extracted/tandem --stress 200 target/debug/tandem
cargo test --locked -p tandem-recorder -- --test-threads=2
```

[Linux results](linux-results.jsonl) include both executable digests. The local debug candidate corresponds to recorder changes through `6beb20e6`. The run used Fedora 44, Python 3.14.10, Rust 1.99.1 and synthetic Pi callbacks. Each S is the same start and each E the same terminal observation in each case. Every expected pair is exactly 700 ms. The six orders are the permutations of one duplicated endpoint. Both binaries got three ordinary pairs from the three start-first cases. Only the candidate retained three additional local shadow pairs for terminal-first cases. Across the seeded 200-turn test with exactly half reversed, both got 100 ordinary pairs. The candidate recovered the other 100 locally. These fixed cases measure behavior under known reordering. They give no estimate of field prevalence, human accuracy or actual time saved.

An initial SQLite writer lock gave exit 1 and a local loss marker. After release of the lock, retrying the exact stop, start and stop produced 3/0/2 on beta.24 and 4/0/5 on the candidate. A forced insert abort consumed no receipt. Eight concurrent processes delivering two distinct receipts produced one pair. A real v13 journal upgraded to v14, reported the earlier no-op as unconfirmed and remained writable by beta.24. Reverting to beta.24 restores its older, ambiguous duplicate acknowledgements.

The final local recorder suite passed 247 tests with four ignored. A preliminary parallel run under concurrent builds failed two existing hook timing bounds (70.557 ms and 67.529 ms p95 against 50 ms). Both passed immediately in isolation, with 3.566/4.996 ms for extraction off/on. The full rerun used two test threads. This is a contention sensitivity, not a throughput benchmark.

## Contract and limits

Receipt-aware Pi, OMP, OpenCode, Kilo and Amp invoke a single SQLite IMMEDIATE transaction per callback. Keep the original occurrence, generation, receipt and body when retrying. Exit values describe local handling. Server acknowledgement and scored revision require separate evidence.

| Exit | Meaning |
|---|---|
| 0 | An event was queued or held while paused. |
| 1 | Delivery was unconfirmed, or a receipt was reused with a different body. Never mutate the retry. |
| 2 | The existing event intake was already confirmed. |
| 3 | No event can be confirmed, for example an unsupported, expired, revoked or pre-upgrade receipt, an ended hold or a pending capacity refusal. |
| 4 | A terminal observation is waiting for an exact start. |
| 5 | The machine pair exists only in local shadow evidence. |
| 6 | A different receipt contradicts an endpoint, or the source conflicts. |

Ordinary plugin summaries carry only completion status into the run end. A host interruption maps to unknown, as it does not establish a person interrupted the run. The optional aggregate diagnostic retains counts separately. The SQLite `adapter_status` view reports one outcome per retained receipt. The `machine_turns` table stores a local project ID, plugin, keyed scope, keyed generation, times and lifecycle state. Only `disposition='shadow'` supplies a recovered half-open machine interval. It never supplies a prompt, program credit, uploaded end, or extra time in an ordinary replay. Existing immutable journal events remain intact even if later evidence quarantines a pair. The ordinary session follows the original unclosed-run path.

A stop requires an authorized tracked checkout, exact source, session, run generation, local journal, server/device binding and boot. The receiver compares wall time against Linux uptime, rejects reversed ordering and abstains if the wall/boot offset moved by over 250 ms. These checks concern the receiving machine. They do not attest producer identity or clock quality. Other platforms lack this boot witness and keep ordinary ordered handling. Expiry is 15 seconds from the observed stop. A pause, lock, direct consent reset, device change or project remap revokes a pending observation. Project removal deletes that project's lifecycle rows. After a hold ends, replay cannot requeue the work.

There are at most 32 pending stops per scope and 512 globally. The 262,144 plugin receipt ceiling fails visibly before writing a new callback while retaining prior replay guards. Pruning removes lifecycle rows at one day and receipt metadata at 30 days. Expired endpoints cannot be joined during an offline interval even before pruning. The probe exercises local failure and retry. It does not simulate a network upload, a live editor session, or recovery of events never delivered to the recorder.
