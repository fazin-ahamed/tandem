# Productive struggle

[Back to the README](../README.md)

Tandem's plan defines productive struggle as the time a builder personally spends making progress on a project problem: implementing, investigating, deciding or checking. A failed attempt counts. A beginner and an expert get the same rule.

A tracker can't see someone think. It can see a problem get worked through: a check fails, something changes, the check runs again. Tandem records that, and calls it a problem loop.

## Problem loops

| Term | What Tandem observes |
| --- | --- |
| Problem | A test, build or lint check fails |
| Attempt | Something changed, then the same check ran again. Your hand edit, your prompt or the agent's work all count as a change. Running it again with no change doesn't |
| Your attempt | You did part of it: you edited by hand, sent your agent a prompt, or ran the check on the change yourself |
| Agent's loop | The agent changed things and ran the check with nothing from you. It's shown as the agent's |
| Solved | What failed now passes. A pass of the whole suite clears every failure of that tool. A pass of one target clears only that target |
| Left open | The check didn't run again for 30 minutes. It still shows, and it can still count in review |
| Time on a problem | Your counted time, on that project, from the first failure to the last run. Loops that overlap share it |

A problem loop adds no time and changes no credit rate. It's context for time Tandem already counted: what you were working out, what you tried, and whether you or the agent did it. The reviewer still decides.

## What counts as a check

Tandem recognises common tools by name, such as pytest, Jest, Vitest, `go test`, `cargo test`, `npm test`, `npm run build`, TypeScript, ESLint, Ruff, Gradle, Maven and Make. [The full list](../poc/checks.py) is short on purpose. A command that only mentions a tool, such as a commit message, doesn't count.

An exit status only shows a result when it belongs to the check. In `npm test | tail` the status is from `tail`, so Tandem records that the check ran, with no result. With `set -o pipefail`, it believes the result. A shell that couldn't start the command, or one you interrupted, also gives no result.

## Where results come from

| Source | What reaches Tandem | Who ran it |
| --- | --- | --- |
| Claude Code, also inside T3 Code | Hooks on shell commands, running in the background | The agent |
| VS Code family terminals | Commands that finish, from VS Code's shell integration. **Tandem: Check Results** turns this off | You, unless an agent turn is open or this computer had no input for a minute. Then it's marked unclear |
| VS Code build and test tasks, with **Tandem: Project Signals** on | Pass or fail | The same rule as terminals |

Hand edits come from the VS Code extension: a keystroke that changed the file you're in. An agent writing a file doesn't count as one.

## Privacy

The command is read in the process that saw it, either the hook or your local recorder. Tandem keeps the tool's name from its list, a hash that tells targets apart (made with a key only your device has), pass, fail or ran, and the time. It stores no command text or output. When you send loops to a claim, they hold tool names, times, results, who ran each check and what changed in between. Your recorder shows them to you first, and ordinary sync never sends them.

## What it misses

- Work with no check: reading docs, design, and UI work you judge by eye. That time still counts as usual. It just has no loop.
- Terminals outside a VS Code family editor, and other coding agents' own shell commands.
- Commands run in the background, or piped without `pipefail`.
- Whether an attempt was a good idea. A loop shows activity around a failure, not its quality.
- Proof. The builder's own computer reports these results, and a changed recorder could fake them. Reviewers should weigh them with the project itself.

## How this differs from other trackers

Notes from reading their public code in November 2026. They change fast, so check before you compare.

| Tracker | How it decides what counts |
| --- | --- |
| [Kairos](https://github.com/hackclub/kairos) | Detailed timing: typing and reading time estimated from text length, the window in front, and testing a local app in the browser. We found no check pass or fail tracking |
| [Steer](https://github.com/some-du6e/steer) | The gap before your next prompt, fading with length. It gives more when a prompt reports a result and less for repeated short prompts |
| [HackAI](https://github.com/crabby605/hackai) | Counts tool calls that returned an error as struggle episodes on its server |
| Tandem | Elapsed time from editor, input and agent turn signals. Problem loops show how failures were worked through, split between you and the agent |

Kairos models reading and typing in more detail than Tandem does. Tandem's difference is the problem loop.

## Before anyone relies on it

The 30-minute limit and the rules above are starting choices, not measured ones. Check them in the [pilot](../Tandem_Plan.md#10-research-and-release-gates): have observers mark when builders were stuck on a problem and who made each attempt, then compare. Count missed loops, false loops and wrong authors, for beginners and experienced builders alike.
