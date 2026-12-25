# Tandem next to Kairos and Hindsight

Runs the scoring code of [Kairos](https://github.com/hackclub/kairos) (`d61f8e5`) and [Hindsight](https://github.com/hackclub/Hindsight) (`1163692`) next to Tandem's on the same made-up days, and compares each with what really happened in them. Nothing here ships.

**Every number is synthetic.** The days, and Tandem's rules, were written by the same project. No real person's day has been scored by an observer, so none of this says how accurate any of the three is on real work.

## Results

25 days of 4 hours a family. These historical results use `strict-v2`. The current pilot uses `strict-v4`. Lower is better, except F1.

"Opt-ins on" is the window check (`tandem windows on`) plus the browser extension. The window check works on Linux with X11 or a wlroots-style Wayland desktop. It does not work on GNOME, macOS or Windows.

### Before tuning: the fairest figures

Each set below was written by someone who had not seen how any of the three decides, and scored once before anything was changed because of it. `sealed` is the latest: it was committed unscored in `5f29737`, along with the rules it then scored.

| Set | Measure | Tandem, opt-ins on | Tandem, default | Kairos | Hindsight |
|---|---|---:|---:|---:|---:|
| sealed | honest days, wrong seconds an hour of work | **801** | 1055 | 941 | 1212 |
| | nobody working, seconds credited an hour | 1063 | 896 | 1461 | **711** |
| | problems worked through, F1 | **0.804** | **0.804** | no such figure | 0.711 |
| fresh | honest | **931** | 1073 | 983 | 1247 |
| | nobody working | 1373 | 1404 | 1375 | **1033** |
| | problems, F1 | **0.928** | **0.928** | no such figure | 0.592 |

On days nobody tuned for, Tandem is somewhat closer on time than either, given both opt-ins, and behind Hindsight on cheating both times. It finds problem loops best, but by how much depends on the days: 3.8 times fewer mistakes in `fresh`, 1.2 times fewer in `sealed` (242 to 292). There, most of what it missed had a failure no recorder saw: a check in a plain terminal, or a CI log. `tandem shell` was added because of that. These worlds don't report such checks, so nothing here measures it.

`blind`, an earlier set made the same way, scored 1225 / 934 / 1464 on honest days, 3269 / 2884 / 2567 with nobody working and 0.685 / none / 0.481 on problems when first run with the opt-ins on. (The Kairos adapter then had a fault, fixed since, that made it look worse.)

### Previous policy

On the same worlds, at default settings, `strict-v1` is behind both peers on honest days in every set but `blind`, where it ties Hindsight:

| Set | Honest: Tandem v1 / Kairos / Hindsight | Nobody working: Tandem v1 / Kairos / Hindsight |
|---|---:|---:|
| tuning | 1093 / 336 / 334 | 977 / 1217 / 1714 |
| held-out | 1242 / 389 / 342 | 980 / 1236 / 1722 |
| blind | 1503 / 920 / 1502 | 2716 / 2876 / 2565 |
| fresh | 1444 / 983 / 1247 | 1869 / 1375 / 1033 |
| sealed | 1486 / 941 / 1212 | 843 / 1461 / 711 |

### After tuning

These sets have been used to find faults, so they flatter Tandem.

| Set | Measure | Tandem, opt-ins on | Tandem, default | Kairos | Hindsight |
|---|---|---:|---:|---:|---:|
| tuning | honest | 115 | 326 | 336 | 334 |
| | nobody working | 153 | 70 | 1217 | 1714 |
| | problems, F1 | 0.931 | 0.931 | none | 0.737 |
| held-out | honest | 126 | 406 | 389 | 342 |
| | nobody working | 173 | 82 | 1236 | 1722 |
| | problems, F1 | 0.941 | 0.941 | none | 0.679 |
| blind | honest | 1040 | 1173 | 920 | 1502 |
| | nobody working | 2199 | 1923 | 2876 | 2565 |
| | problems, F1 | 0.960 | 0.960 | none | 0.515 |
| fresh | honest | 931 | 1073 | 983 | 1247 |
| | nobody working | 594 | 626 | 1375 | 1033 |
| | problems, F1 | 0.928 | 0.928 | none | 0.592 |

`held-out` is the tuning generator with its people shifted. It is not an independent test.

### Speed

CPU time to score one history from nothing. Tandem is slower. About 60% of its time is hashing every event for the ledger's audit trail, and its recorder reports about four times as many events as Kairos's.

| History | Tandem | Kairos | Hindsight |
|---|---:|---:|---:|
| 4 h | 2.5 ms | 0.4 ms | 0.4 ms |
| 40 h | 25 ms | 3.7 ms | 4.6 ms |
| 200 h | 137 ms | 22 ms | 51 ms |

This can't be tuned away. Hashing alone takes longer than Kairos's whole count: of the 137 ms, more than half goes on digests, and the SHA-256 part of that, about 29 ms, already runs on the processor's own instructions. Being faster would mean giving up the audit trail or recording less.

### Sums

All three are exact, so none is ahead. Over 25 days of every family in all five sets, no tool credited a second twice, and sending every event twice in a shuffled order changed no tool's figure. Each tool's own rule for repeats and order was applied: Tandem's is in its engine, the other two's are in their servers' database queries. Those servers, and uploads that arrive in pieces, were not run.

## What limits all three

- Work in a browser or another app: docs, reviews on the web, notes. None of them credits it by default. It is most of what Tandem misses in `fresh`.
- Minutes of thought with hands off look the same as a break. Crediting them would credit the breaks.
- A script that types like a person, into a real editor or a real agent, leaves the same record as a person. `macro_typist`, `prompt_bot` and `test_toggler` get close to full credit from all three. No rule over timing alone can fix that.

Tandem's `strict-v2` has one more gap of its own: a prompt that was dictated or pasted with no typing before it counts for nothing, and neither does its reply. Counting it whenever there was some input nearby raised what cheating earned by more than it helped.

## How it is scored

- **Watching** an agent with nothing of your own to do is left out of the headline, because the tools disagree on whether it counts. The output also gives both other answers. If it isn't work, `fresh` is 1080 / 1085 / 1418 and `held-out` is 476 / 699 / 745.
- **A problem** is a failed check worked on until it passes or is given up: Tandem's own definition. Hindsight keeps a daily count of something narrower (a failed tool, a prompt, then the same tool working), so it is held to solved ones only, and every one that could be right is taken as right.
- **Adapters** turn a made-up day into what each recorder would have reported. Each peer gets its best case: the true project of every window, and input to the second. An independent audit of the adapters found one fault that made Kairos look twice as wrong as it is, and several smaller ones in both directions. All are fixed.

## Run it

```sh
./fetch-peers.sh
cargo run --release -- 25 fresh windows browser
```

Sets are `held-out`, `blind`, `fresh` and `sealed`, or none for the tuning set. Add `v4` for the [context-sensitive policy](../../docs/attention-evidence.md#strict-v4-follow-up), `v3` for the earlier shadow policy, `v1` for the previous policy, `why` for where the wrong seconds come from, `sums` for the arithmetic checks, and `speed` for timings. The peers are AGPL-3.0 and are fetched, not copied here.

Run `python3 compare.py` to compare v4 with v2 on days 0–24, 100–124 and 300–324 across all five sets with both recorder configurations. It prints JSON lines and returns a nonzero exit code on a regression. For a single run, `start-day=100` offsets the generator seeds and `metrics` prints unrounded Tandem figures.
