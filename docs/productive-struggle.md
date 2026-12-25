# Productive struggle

[Back to the README](../README.md)

Tandem defines productive struggle as the time a builder personally spends making progress on a project problem: implementing, investigating, deciding or checking. A failed attempt counts. A beginner and an expert get the same rule.

A tracker can't see someone think. It can record a failure, changes seen on that project, and a later run of the check. Tandem calls this a problem loop. It is evidence about activity, not proof that the person or agent solved the underlying problem. A design decision, investigation, or useful dead end can be productive without leaving a check trace.

## Counted time

The server, recorder and tray use [strict-v4](../policies/strict-v4.toml) by default. It counts measured typing before you submit a prompt and estimates reading time back from your next action on the project. Presence alone and unattended agent runs earn zero. A pasted or dictated prompt with zero measured typing can go uncounted.

The server replays retained events. If your old recorder submitted prompts without timing, the server keeps already credited V2 time before your first timed prompt. It fills only intervals that V4 left empty and labels them as previous estimates (`PRIOR_ESTIMATE`). With no timed prompts, this protection ends at the last V2 cutoff. New untimed prompts do not earn this credit. A local replay has no record of prior published totals and may show less. Time frozen by retention carries forward, and saved measurements keep their original policy and total. Older recorders can continue uploading events. Local estimates can differ until their engine updates.

An interrupted task with no visible output does not replace another task’s answer. To count later review, you must return to the original task with measured presence. The estimate begins after the interruption.

A foreground shell or editor failure followed by sustained activity on the same project can support a brief estimate for reviewing the error. The gap cannot exceed 30 seconds or three times the follow-up activity. A failure alone earns nothing.

A reply needs a measured request, a matching run with project activity, visible output and a follow-up on the same device and project. The [evaluation](attention-evidence.md) explains gap limits, the synthetic tests and what the recorder cannot tell.

## Human + delegated work

The project overview shows a private estimate called `delegated-v3`. It adds discounted agent work to your V4 time. Programs, rankings, webhooks and saved measurements still use the human figure. Only runs with retained prompt evidence can earn an allowance. It can change as that evidence expires.

* A measured prompt needs at least five seconds of credited composition. It can direct one qualifying run starting within 30 seconds on the same device, project and task. Duplicate claims on a submission and projects marked inconsistent are excluded. Prompt text, labels and model names carry no weight.
* A run needs an observed stop, reliable timing and project activity. Each operation or file change can support up to one minute from its start, limited to active runtime. Waits, recognized repeats, conflicting intervals and time already counted for you on any project earn nothing extra. Parallel runs share one clock. The first eligible interval owns any overlap.
* Unattended work starts at 10%. The rate starts at 30% if the next measured direction on that task follows at least five seconds of estimated reading after the run and arrives within 90 minutes. This is evidence of follow-up, not proof of understanding. The allowance is capped at twice the measured direction for the lower rate or five times for the higher rate. At most one minute of each direction sets the cap.
* After `u` eligible hours across all projects, the marginal rate is `starting rate / (1 + u)²`. After one hour the next minute earns at most 1.5 seconds unattended or 4.5 seconds with follow-up. A six-hour break in eligible work resets the rate. Starting a new run or changing the date range never resets it.

These rates are pilot settings. The recorder can miss legitimate work, and fabricated but internally consistent client events can look real. The estimate measures how much execution the evidence supports under these rules. It cannot establish intent or prove fraud.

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

An agent hook can provide an explicit exit code. When the status is ambiguous, the recorder can also recognize single-run Vitest, Bun test and Python unittest summaries, and a failing Rust test summary. It cannot infer that a whole Rust workspace passed from a single passing suite. Old records without results stay unknown.

An exit status only shows a result when it belongs to the check. In `npm test | tail` the status is from `tail`, so Tandem records that the check ran, with no result. With `set -o pipefail`, it believes the result. A shell that couldn't start the command, or one you interrupted, also gives no result.

## Where results come from

| Source | What reaches Tandem | Who ran it |
| --- | --- | --- |
| Claude Code, Codex and Cursor | Hooks on completed shell commands | The agent |
| VS Code family terminals | Commands that finish, from VS Code's shell integration. **Tandem: Check Results** turns this off | You, unless an agent turn is open or this computer had no input for a minute. Then it's marked unclear |
| Other terminals, once you add the shell hook: `tandem shell zsh`, `bash` or `fish` prints it, and the line to add | Commands that finish at the prompt | The same rule |
| VS Code build and test tasks, with **Tandem: Project Signals** on | Pass or fail | The same rule as terminals |

The revised VS Code extension no longer infers hand edits from a file change paired with cursor movement. VS Code does not identify who made the change in that signal. The extension still reports supported editor interactions. Previously recorded edit signals may appear in history and are not proof of authorship.

## Privacy

The command is read on your computer, in the hook, your local recorder or, for the shell hook, a short-lived `tandem ran`. Tandem keeps the tool's name from its list, a hash that tells targets apart (made with a key only your device has), pass, fail or ran, and the time. It stores no command text or output. The server uses synced check results to show problem loops to their owner.

## What it misses

- Work with no check: reading docs, design, and UI work you judge by eye. That time still counts as usual. It just has no loop.
- Terminals outside a VS Code family editor without the shell hook, and other coding agents' own shell commands.
- Commands run in the background, or piped without `pipefail`.
- Whether an attempt was a good idea. A loop shows activity around a failure, not its quality.
- Proof. The builder's own computer reports these results, and a changed recorder could fake them. Reviewers should weigh them with the project itself.

## Before anyone relies on it

The 30-minute limit and the rules above are starting choices, not measured ones. Check them in a pilot: have observers mark when builders were stuck on a problem and who made each attempt, then compare. Count missed loops, false loops and wrong authors, for beginners and experienced builders alike.

For the separate synthetic decision/verification experiment (not official hours), see [offline work-evidence replay](shadow-work-evidence.md).
