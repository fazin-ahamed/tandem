# Recorder beta.21 verification

The release keeps strict-v5 and its historical ledger intact. [Private recovery](recovery.md) is opt-in. [Requirement review](requirement-review.md) uses only the pinned official measurement.

## Capture and loss

- Run `tandem doctor` to check the last durable hook, queue and T3 binding separately. A hook failure can leave a local `hook-loss` marker even when the journal is unavailable. A subsequent successful sync cannot establish what that callback contained. A killed process or failed marker write can leave no marker.
- A local receipt means that an event was queued, held or already seen. The server must still acknowledge a batch. The five receipt-aware adapters reuse a callback ID on retry. An independent resend from the host may have a new ID. Legacy hooks retain the exit behavior required by their hosts.
- Resolve held work before changing accounts. When there are unsent events, use `--history keep-local` to exclude them permanently from sync or `--history send` to send them to the new account. The local quarantine expires within 30 days. Ignoring a project removes its queued and held work locally. It does not withdraw delivered events from a server.
- Unmodified managed adapters can refresh during an update. Review customized plugins separately. Restart the tool to load a replaced plugin.

## Evidence by test environment

| Exercise | Observed | Limit |
| --- | --- | --- |
| Disposable Linux journal and loopback server | In beta.20, 210 orphan rows blocked all four valid events. Beta.21 delivered four out of four, with no remaining queue. Retrying a lost acknowledgement reused the same event IDs. | Only the simulated receiver saw these events. |
| Re-pair with two synthetic accounts | The new account received zero of two old IDs with keep-local and both with send. Both paths delivered two new events. | No real account transfer was attempted. |
| OpenCode 1.19.0 run and OMP 19.8.14 print mode | Real clients with an isolated model stub each recorded one agent start and stop, with zero human prompts. | The run guard checks the CLI arguments. Other clients and API calls can still lack trustworthy authorship. |
| Electron and recorder fixtures | A custom frontend with an encoded route sent composer, reply and diff observations. Separate recorder tests covered project binding, submission, revocation and no upload. | A real composer duration alone does not demonstrate task binding. Voice input and quiet reading remain unverified. |
| Desktop presence | A loss of lock or focus capability breaks private continuity. | Windows and macOS builds and tests do not verify lock behavior on physical devices. |

## Matched synthetic replay

Run `bash research/peer-benchmark/recovery.sh > recovery.csv` from the repository root. The script stages pinned Kairos 23885fc and Hindsight 2d26fd6 sources in a temporary directory. To avoid fetching them, supply the two local Git directories in that order. Both offsets use 136 four-hour histories. The generated histories predate task receipts. They cannot measure an improvement from task binding. The wide experiment changes only the strict-v5 bridge ceiling to 180 seconds.

All durations are aggregate seconds. Correct means work credited to the right project. False counts time classified as off. Watching an agent has its own column. Missed work has no time credit at all. Wrong and unassigned are credited work with a different or unknown project. The generator supplies truth for every second. It cannot estimate unknown real-world coverage. The p95 is local scoring time per history, excluding observation generation and the server.

| Seeds | Scorer | Correct | False | Wrong | Unassigned | Watch | Missed | p95 ms |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Original | strict-v5 | 483577.514 | 343854.459 | 303.760 | 0 | 27529 | 144208.726 | 4.640 |
| Original | Wide | 487202.514 | 345513.459 | 303.760 | 0 | 27529 | 140583.726 | 4.479 |
| Original | Kairos v18 | 496986.278 | 558556.185 | 0 | 0 | 24424.231 | 131103.722 | 0.590 |
| Original | Hindsight | 388389 | 392265 | 18182 | 0 | 44416 | 221519 | 0.932 |
| New | strict-v5 | 470015.919 | 334477.822 | 111.674 | 0 | 27305 | 148583.407 | 5.027 |
| New | Wide | 471921.475 | 336329.711 | 111.674 | 0 | 27305 | 146677.851 | 4.802 |
| New | Kairos v18 | 480442.380 | 552278.082 | 0 | 0 | 22665.597 | 138268.620 | 0.572 |
| New | Hindsight | 381842 | 389008 | 15143 | 0 | 46261 | 221726 | 0.956 |

The wider ceiling recovered 1905.556 seconds of correctly assigned work on the new seeds and added 1851.889 seconds of off-time. Keep the candidate private until independently labeled, consented windows show better recovery without additional away credit, project mistakes or duplicated time. Include times seen by both tools, either and neither. Track uncertain labels separately and preserve the same devices, windows and project mappings. Missing evidence carries no penalty.
