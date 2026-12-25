# Private context replay

Run these from the repository root. Both examples are off without their exact flag.
Neither starts a service, opens the Tandem store, writes a buffer to disk or uploads data.
Exit to discard the in-memory replay. The printed summary can remain in terminal history.

```sh
cargo run --locked -p tandem-engine --example context_shadow -- --synthetic
cargo test --locked -p tandem-engine --test strict_v2 --example context_shadow
```

The first command uses **generated data only**. It runs the native strict-v5 scorer four ways.
The first run is the baseline. The second adds generic window or browser evidence.
The third adds hypothetical project-bound interaction. The fourth keeps the baseline intact
and accepts only the portion of the third run that matches measured input.

Each input needs an independently supplied project binding, the same task when known, an
uninterrupted foreground epoch and matching monotonic and wall clocks. The simulator assumes
exact alignment. A new device boot, handoff or gap requires a fresh binding. Conflicting positive claims veto the disputed account interval. An interruption or unavailable signal only blocks its own device. Observations with an invalid clock, conflicting copies or
more than 512 distinct authorized records per input collection invalidate the batch.
Replaying without an active grant yields no observations. A new grant cannot reuse the old one.

The support mask covers one account. The replay excludes every occupied baseline interval,
including across devices, as well as conflicts in either ledger. It clips at millisecond
boundaries using the original weighted span. The proposed additions stay separate from the
ledger. Agent wall time can overlap and never funds additions. The candidate uses the
reserved `fixture.context` source and emits at most 20 seconds per generated envelope.
No example code runs in the recorder, server, exports, pins, leaderboard or delegated-v4.

## What the replay measures

The 12 scenarios each start with a 20-second prompt and an agent turn in a 150-second window.
The fixed durations are 10 to 35 seconds in five-second steps. The second batch uses 30
seeded draws from 5 to 40 seconds per scenario. The handoff omitted its seed, so the second
batch uses a new one. These are duration variations of the same scenarios.

| Synthetic seconds on 360 variations | Correct project | Missed | Outside human time | Wrong project |
|---|---:|---:|---:|---:|
| Native | 8,884 | 3,460 | 0 | 0 |
| Generic | 10,268 | 2,076 | 1,142 | 692 |
| Targeted | 10,268 | 2,076 | 450 | 0 |
| Guarded | 10,268 | 2,076 | 0 | 0 |

A wrong-project second also counts as missed. Guarded additions include 692 seconds each
of final review and related research. The guard excludes 15-second gaps before editing.
Quiet reading and an unattended window look identical. Unbound research and unverified
assistive input remain unresolved. In a separate control, a wrong authoritative binding that
agreed with the source misassigned all 20 seconds. No real-world accuracy follows from these tests.

## Local coverage

The following optional command reads the foreground class once and prints a coarse category.
It does not change `tandem windows`, read a title or save the application identifier.

```sh
cargo run --locked -p tandem-recorder --example context_coverage -- --experimental-context
```

| Source | What this experiment can establish |
|---|---|
| Linux X11 or supported wlr Wayland | Foreground category only. Unknown apps and unavailable sources give no support. Only isolated X11 was exercised here. |
| Other desktops | Unavailable until validated separately. |
| Existing window stays and device input | No independent task binding. A recent prompt or active device cannot supply one. |
| Editor or agent | Existing official events stay in the baseline. A fixed interaction bucket or hook alone cannot certify elapsed review. |
| Browser or preview | Synthetic only. Real capture would need verified private-window exclusion and exact project binding. |
| Shell, Mosh or tmux | Existing recorder behavior stays in place. No extra time from a pane, connection or process lifetime. |

## Delegated outcomes

The independent example in `receipts.rs` joins an observed decision to a specific offer and
a terminal result to its exact check, configuration, run and revision. It filters the authorized
snapshot before joining, retains contrary results and separates reported from observed use.
A runner passing an agent-proposed check establishes only that check. Recent file revisions
from today's recorder cannot prove what a runner actually evaluated. No receipt changes time.

Before any live trial, obtain separate consent and validate input origin, foreground transitions,
clock continuity and project assignment on each platform. Compare the configured baseline and
candidate on the same windows with independent labels, including no-event windows and held-out
people and workflows. Measure false additions, missed work, misattribution, abstentions and
resource cost. Any change to official policy requires a separate decision.
