# Productive struggle

[Back to the README](../README.md)

Tandem defines productive struggle as the time a builder personally spends making progress on a project problem: implementing, investigating, deciding or checking. A failed attempt counts. A beginner and an expert get the same rule.

A tracker can't see someone think. It can record a failure, changes seen on that project, and a later run of the check. Tandem calls this a problem loop. It is evidence about activity, not proof that the person or agent solved the underlying problem. A design decision, investigation, or useful dead end can be productive without leaving a check trace.

## Counted time

The server, recorder and tray use [strict-v5](../policies/strict-v5.toml) by default. It counts measured typing before you submit a prompt and estimates reading time back from your next action on the project. Presence alone and unattended agent runs earn zero. A pasted or dictated prompt with zero measured typing can go uncounted.

The server replays retained events. If your old recorder submitted prompts without timing, the server keeps already credited V2 time before your first timed prompt. It fills only intervals that V5 left empty and labels them as previous estimates (`PRIOR_ESTIMATE`). With no timed prompts, this protection ends at the last V2 cutoff. New untimed prompts do not earn this credit. A local replay has no record of prior published totals and may show less. Time frozen by retention carries forward, and saved measurements keep their original policy and total. Older recorders can continue uploading events. Local estimates can differ until their engine updates.

An interrupted task with no visible output does not replace another task’s answer. To count later review, you must return to the original task with measured presence. The estimate begins after the interruption.

A foreground shell or editor failure followed by sustained activity on the same project can support a brief estimate for reviewing the error. The gap cannot exceed 30 seconds or three times the follow-up activity. A failure alone earns nothing.

A reply needs a measured request, a matching run with project activity, visible output and a follow-up on the same device and project. The [evaluation](attention-evidence.md) explains gap limits, the synthetic tests and what the recorder cannot tell.

### Review and task continuity

A measured prompt can include a duration of varied input before typing began. The recorder rounds down to 15, 30, 60 or 90 seconds. The server requires two measured prompts of at least five seconds on the same device, project, source and task. A single top-level run must start within 30 seconds of the first prompt. A new submission consumes the link, even if it has no timing.

* After a visible response with project activity, a follow-up within two minutes can support reflection immediately before reading. This requires varied input or a check naming a revision changed in the run. The shorter prompt limits this additional estimate. Its ceiling is 0.1 seconds per visible word up to 15 seconds, or 30 seconds for a checked change. During agent execution only varied input can support this extension.
* A test or build that names a revision changed in that run can support a follow-up while work is ongoing. Passing and failing have the same weight. Only varied input after the check and within 90 seconds qualifies. Repeating the check cannot renew that window.
* Varied input can support at most three times the shorter composition. The two estimates overlap. Use the larger interval, limited to the last 90 seconds before typing. Exclude existing credit, conflicts, locks, focus changes and intervening work. The explanations are `TASK_REFLECTION` and `CHECK_ITERATION`.
* Switching between distinct activities on a project, such as editing and reading linked documentation, can extend a one-minute bridge by the shorter activity, up to 30 seconds. Both must last at least five seconds, with at least one substantive action and no competing activity on that device.

These limits are pilot assumptions. Input can come from unrelated work. Absence of input can also mean quiet thought. The recorder cannot recover samples it never recorded.

## Reading the overview

**What counted** groups the same credited milliseconds as the headline by the reason stored on each interval. A single interval has one winning reason. Earlier estimates are shown separately because those records predate measured prompt composition. Changing the date range clips the original interval and preserves its weighting. Displayed minutes can round down.

The private **activity across all projects** figure measures elapsed time. It combines the full intervals supporting human credit with recorded agent runs. Each instant appears once. If you work for ten minutes and two agents run from minute four through minute twenty-two, the account shows eighteen minutes of agent activity, six overlapping your work, twelve outside it, and twenty-two minutes of combined activity. Only the human ledger sets the headline.

Project rows and the CSV describe each project's own overlap. Two projects can have simultaneous runs, and work on one can overlap a run on another. Adding their separate agent durations can overstate the account clock. A run outside credited work does not establish that you were away.

## Human + delegated work

The dashboard and project overview show an automatic private estimate called `delegated-v4`. It adds a bounded share of directed agent work to your V5 time. Programs, rankings, webhooks and saved measurements still use the human figure. No labels or manual reviews are needed. The estimate can change as detailed records expire.

### How a turn qualifies

1. Match a prompt to the next top-level run within 30 seconds on the same device, project, source and task. Require an observed stop, reliable timing and project activity. Ignore ambiguous submissions and projects with inconsistent evidence.
2. Use the smaller of measured and credited composition, from five seconds up to a minute. Call this direction time `d`. Explicitly zero typing never qualifies. For an old untimed prompt, require both an existing V2 estimate starting at submission and a subsequent action. Use at most 15 seconds of that prior estimate as support. An untimed return needs at least five seconds of prior reading and must follow within five minutes.
3. Look for a return to the task. The next supported prompt contributes up to `d` for composition and up to `d` for adjacent reading and reflection together after the result. Divide that support by `1 + delay / 5 minutes`, and stop after 90 minutes. A sustained human edit or test on the project within 90 seconds can independently support up to `d`, divided by `1 + delay / 1 minute`. Use the stronger signal once. The budget `B` is `d` plus that support. A failed test can be informative too.
4. Count at most a minute from each qualifying operation or file change, limited to active runtime. Exclude waits, recognized repeats, conflicting intervals and time already counted for you on any project. Parallel agents share one clock. The earliest eligible interval owns any overlap.

### Why longer runs add less

After `u` eligible hours across all projects, the clock advances at `1 / (1 + u)²`. Each fresh measured direction that funds eligible work reduces elapsed time on this clock by its credited duration, up to a minute and never below zero. Recovery is consumed once across projects. Prior estimates cannot restore the rate. A six-hour break in eligible work resets it. Changing dates or starting another agent never resets it. The server integrates that rate and assigns each run its share `x` of clock time. With all durations in seconds, the run contributes `B × x / (2B + 120 + x)`. This stays below both the evidence budget and half the execution time. The server calculates differences between cumulative values so splitting a day does not increase credit.

These settings are hypotheses. A task return is evidence of engagement. It cannot prove understanding. The recorder can miss legitimate work, and fabricated but internally consistent client events can look real. [Research on AI-assisted coding and skill formation](https://arxiv.org/abs/2601.20245) motivates distinguishing engagement from delegation. It does not establish these time limits or rates.

## Problem loops

| Term | What Tandem observes |
| --- | --- |
| Problem | A test, build or lint check fails |
| Attempt | Something changed, then the same check ran again. Your hand edit, five seconds or more of typing in the editor, your prompt or the agent's work all count as a change. Running it again with no change doesn't |
| Attempt with human activity observed | Tandem saw an edit signal, a prompt, or a human-run check. It does not prove which activity caused the result |
| No human attempt observed | No human attempt is in the available evidence. This does not prove the agent worked alone |
| Solved | What failed now passes. A pass of the whole suite clears every failure of that tool. A pass of one target clears only that target. A pass of something that wasn't failing is other work, and doesn't make the loop longer. A different target that starts failing is a loop of its own, unless the whole suite was failing |
| Left open | The check didn't run again for 30 minutes. Loops with repeated checks remain visible. A lone failure can age out; its absence does not imply a lack of effort |
| Counted during checks | Your counted time on that project overlapping the first failure through the last run. This overlap is not a claim of causation |

A problem loop adds no time and changes no credit rate. It is context for time Tandem already counted. Same-project activity can be associated with unrelated checks or concurrent loops. Use it alongside the project, not as an ownership or eligibility verdict.

## What counts as a check

Tandem recognises common tools by name, such as pytest, Jest, Vitest, `go test`, `cargo test`, `npm test`, `npm run build`, TypeScript, ESLint, Ruff, Gradle, Maven and Make. [The full list](../crates/daemon/src/checks.rs) is short on purpose. A command that only mentions a tool, such as a commit message, doesn't count.

An agent hook can provide an explicit exit code. A tool call finishing alone cannot establish success. A contradictory working directory prevents the recorder from attaching the result to the chat’s project. When the status is ambiguous, the recorder can also recognize single-run Vitest, Bun test and Python unittest summaries, and a failing Rust test summary. It cannot infer that a whole Rust workspace passed from a single passing suite. Old records without results stay unknown. The [private trial](recovery.md) can separately count complete Playwright reports. It requires the number of scheduled tests to match the final tally, including identified failures. This diagnostic cannot close a loop or change credit.

An exit status only shows a result when it belongs to the check. In `npm test | tail` the status is from `tail`, so Tandem records that the check ran, with no result. With `set -o pipefail`, it believes the result. A timeout or interruption gives no result. For pytest, only exit code 1 indicates failed tests. Codes 2 through 6 stay unresolved under the [pytest exit code definitions](https://docs.pytest.org/en/stable/reference/exit-codes.html).

## Where results come from

| Source | What reaches Tandem | Who ran it |
| --- | --- | --- |
| Claude Code, Codex and Cursor | Hooks on completed shell commands | The agent |
| VS Code family terminals | Commands that finish, from VS Code's shell integration. **Tandem: Check Results** turns this off | You, unless an agent turn is open or this computer had no input for a minute. Then it's marked unclear |
| Other terminals, once you add the shell hook: `tandem shell zsh`, `bash` or `fish` prints it, and the line to add | Commands that finish at the prompt | The same rule |
| VS Code build and test tasks, with **Tandem: Project Signals** on | Pass or fail | The same rule as terminals |

The revised VS Code extension no longer infers hand edits from a file change paired with cursor movement. VS Code does not identify who made the change in that signal. The extension still reports supported editor interactions. Previously recorded edit signals may appear in history and are not proof of authorship.

## Privacy

The command is read on your computer, in the hook, your local recorder or, for the shell hook, a short-lived `tandem ran`. Tandem keeps the tool's name from its list, a hash that tells targets apart (made with a key only your device has), pass, fail or ran, and the time. It stores no command text or output. The server uses synced check results to work out problem loops, which only their owner can read, at `/api/v1/problem-loops`.

## What it misses

- Work with no check: reading docs, design, and UI work you judge by eye. That time still counts as usual. It just has no loop.
- Terminals outside a VS Code family editor without the shell hook, and other coding agents' own shell commands.
- Commands run in the background, or piped without `pipefail`.
- Whether an attempt was a good idea. A loop shows activity around a failure, not its quality.
- Proof. The builder's own computer reports these results, and a changed recorder could fake them. Reviewers should weigh them with the project itself.

## Before anyone relies on it

The 30-minute limit and the rules above are starting choices, not measured ones. Check them in a pilot: have observers mark when builders were stuck on a problem and who made each attempt, then compare. Count missed loops, false loops and wrong authors, for beginners and experienced builders alike.

For the separate synthetic decision/verification experiment (not official hours), see [offline work-evidence replay](shadow-work-evidence.md).
