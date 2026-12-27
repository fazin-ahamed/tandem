# What it would take to cut Tandem’s tracking error by three

**Decision for the recorder trial, 27 December 2026.** Measure when someone returns to a specific task, which check actually ran and where evidence is missing. Keep the new signals private. A tool running longer, or a user waiting longer, supplies no additional human time.

## What the comparison shows

The replay ran 272 synthetic four-hour histories through the native scorers. Each family has eight seeds. Half of the histories include labelled work. Half deliberately simulate activity with no labelled work. That mix is a stress test and says nothing about the prevalence of abuse.

Counts below are hours summed over the histories. Error is off-time credited plus labelled work missing from the correct project. A wrong assignment costs one error, even if the account total is right. Time spent watching the agent has a separate label and is excluded from this measure. Totals use integer milliseconds before rounding.

| Scorer | Work on correct project | Missed or misassigned | Credited during off-time | Error | Error on 136 histories containing work |
| --- | ---: | ---: | ---: | ---: | ---: |
| Tandem strict-v5, revised recorder | 264.89 | 81.45 | 188.41 | 269.86 | 86.50 |
| Tandem with a 180-second bridge limit | 266.42 | 79.91 | 189.39 | 269.30 | 85.76 |
| Kairos v18 | 271.51 | 74.83 | 308.57 | 383.39 | 92.44 |
| Hindsight default attention | 213.95 | 132.38 | 217.02 | 349.40 | 134.67 |

Kairos recovered the most labelled work. On the work histories, Hindsight counted the least off-time (2.29 hours against Tandem’s 5.05 and Kairos’s 17.61). The longer bridge recovered 1.54 hours but added 0.98 hours of off-time. It fails the no-extra-off-time test.

A threefold reduction against both peers requires **at most 116.47 error hours** on this set. Tandem would have to remove 153.39 hours, or 56.8% of its current error. Even perfect recovery of missed work would still require removing 71.94 hours of off-time. The largest three stress cases, repeated tests, simulated typing and automated prompts, account for 87.66 false hours together. Suppressing those patterns indiscriminately would also punish debugging and deliberate practice. The [simulator](../research/peer-benchmark/src/blind.rs) even uses the same edit generator for a macro and a person.

The shipped recorder at `99eafd6` scored 269.87 error hours. An experimental reset of the held-key guard after 60 quiet seconds added 12,471 seconds in the repeated-hold cases. That version was discarded. The final recorder corrects the 60-second presence boundary while preserving hold suppression. It removed 54.391 seconds of off-time across all histories and left correct-project credit unchanged. **These histories contain no T3 pane receipts. They cannot measure a gain from the new capture code.**

[The Kairos scorer](https://github.com/hackclub/kairos/blob/23885fcaf2eb11beaecab5599232aa737d82f6ad/crates/core/src/credit.rs#L474-L491) can join input from another device and estimate some remote prompts. [Kairos program totals](https://kairos.hackclub.com/docs) can also include Hackatime. [Hindsight](https://github.com/hackclub/Hindsight/blob/9a192fedd5f229e259e2156c9c0134d31f880dec/crates/hindsight-core/src/attention.rs) uses attention windows and nearby presence. The replay uses the repository’s synthetic adapters, Tandem’s window and browser inputs, Kairos with no second device or external history, and Hindsight’s default attention configuration. It cannot explain an individual’s dashboard difference or compare end-to-end service latency.

## What the council would test next

1. **Capture the return.** People often navigate before editing again after an interruption, as [Parnin and Rugaber observed](https://chrisparnin.me/pdf/parnin-icpc09.pdf). The trial now preserves completed review gestures on a quick switch to composing. It separately reports a same-task return, a form submission and a supported return to the same pane. A focus change, ambiguous project or unobserved gap cannot become new work. The next test should join a deliberate review to the exact revision opened and the next explicit check, with local consent. Count returns that lead to a correct next action and measure how long it takes to resume.
2. **Record negative outcomes without awarding minutes.** The [Codex hook implementation](https://github.com/openai/codex/blob/main/codex-rs/core/src/tools/context.rs) can send shortened command output without the exit status. [Playwright’s reporter](https://github.com/microsoft/playwright/blob/main/packages/playwright/src/reporters/base.ts#L263-L290) prints passed tests even when others failed. The trial counts a complete, consistent summary privately. Prefer native status, attempt, checkout and exact tested revision for a future link. A printed summary cannot establish which bytes were tested. Keep failed checks visible even if nobody fixes them.
3. **Keep time and learning separate.** The [SPACE framework](https://www.microsoft.com/en-us/research/publication/the-space-of-developer-productivity-theres-more-to-it-than-you-think/) describes multiple dimensions of developer productivity. [Shen and Tamkin’s study](https://arxiv.org/abs/2601.20245) measured understanding and debugging independently of task completion. A burst of activity cannot establish learning. Use the return and test history to help the builder resume. Hold judgement when two explanations fit the same observations.

## Adoption test

Freeze the cohort and minimum work, away and reference-error durations before collecting labels. Compare the shipped recorder, candidate and both peers on the same consenting accounts and exact windows. Include both trackers, either tracker alone and neither when sampling. Include quiet work, away periods, dictation, interrupted checks, remote sessions, switches and multiple devices. Keep labels blind to tracker totals. Treat missing capture as unknown. Record excluded time and unsupported workflows.

The [paired evaluator](../research/paired-accounting/README.md) tests each possible label with the same clock for all methods. Require at least threefold lower error against each peer, improvement over shipped Tandem and no increase in missed correct work, wrong-project credit or off-time. Missing coverage or results that hinge on disputed labels stay inconclusive. Report those outcomes by workflow and person before making a general claim. Neither a synthetic win nor a single matched week proves a population-wide improvement.

## Reproduce the replay

The [earlier benchmark](recorder-trial.md) retains its original pins. From the repository root, stage a temporary copy two levels below the root to use the Hindsight revision tested here. Only the scorer sources and synthetic histories are required.

```sh
mkdir -p target
stage=$(mktemp -d target/council.XXXXXXXX)
sed 's/2d26fd6e646dbabccdb99f4c7d3fcae64dd69824/9a192fedd5f229e259e2156c9c0134d31f880dec/' \
  research/peer-benchmark/recovery.sh > "$stage/replay.sh"
bash "$stage/replay.sh" > "$stage/replay.csv"
python3 - "$stage/replay.csv" <<'PY'
import collections, csv, sys
with open(sys.argv[1]) as source:
    rows = list(csv.DictReader(source))
by_history = collections.defaultdict(set)
for row in rows:
    by_history[row["offset"], row["seed"], row["family"]].add(row["tool"])
assert len(rows) == 1088 and len(by_history) == 272
assert all(v == {"v5", "wide", "kairos", "hindsight"} for v in by_history.values())
for tool in ("v5", "wide", "kairos", "hindsight"):
    scored = [r for r in rows if r["tool"] == tool]
    def loss(r):
        return int(r["work_ms"]) - int(r["correct_ms"]) + int(r["false_ms"])
    print(tool, sum(map(loss, scored)) / 3600000,
          sum(loss(r) for r in scored if int(r["work_ms"])) / 3600000)
PY
python3 -m unittest discover -s research/paired-accounting
```
