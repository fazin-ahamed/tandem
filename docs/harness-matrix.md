# Harness capability matrix

[Back to the README](../README.md)

What Tandem can prove about a run depends on what the harness reports. This is what each one reports, and what the
recorder therefore does and does not claim about it.

Three harnesses are covered end to end: Codex and Cursor through the fixture files under `crates/daemon/tests/fixtures`,
Claude Code through payloads written in its tests. For those three every mark means three things at once: the field is
in the harness's own published payload, the adapter in `crates/daemon/src/observe.rs` reads it, and a test replays it
through the real binary, with leak canaries in the free-text fields, and checks the events that come out. The rows for
the other sources are one step weaker: they say which field names the adapter recognizes, without a replay behind
them, as their section explains. **No live Codex, Cursor or Claude Code was exercised.** The fixtures were written from
the documents, not captured from a running tool, so this matrix says what the published shapes support, not what any
particular installed build sends.

## Checking Codex locally

Run `python3 scripts/codex_limits.py` for a one-time usage check through the signed-in
[Codex app server](https://developers.openai.com/codex/app-server/). It prints available windows, usage percentages
and local reset times. It saves nothing and sends nothing to Tandem. These limits do not establish a plan price.

If `tandem doctor` shows Codex connected with no reports, open `/hooks` in Codex and review the Tandem entries.
Codex skips untrusted hooks. Put hook events under `hooks` in the Codex hooks file. A misplaced event can cause
Codex to reject the whole file.

## How to read it

| Mark | Means |
| --- | --- |
| yes | Recorded from a documented field, and covered by a fixture replay |
| part | Recorded, but from less than the signal suggests, as its note says |
| no | The documented payload has nothing to read, so nothing is recorded. Tandem does not invent evidence |
| n/a | Not something this kind of source carries |

| Signal | What it is |
| --- | --- |
| Lifecycle | A run started and ended, and how it ended: completed, interrupted, failed |
| Prompt | A prompt arrived. Its text never leaves the process: a hash of it counts how often the same one was sent, and the event itself carries only a turn id |
| Tool links | A tool call, with a key that pairs its start with its end |
| Decision | The harness stopped and asked you, and what you answered |
| Reply length | How long the agent's answer was |
| File changes | Which files the agent changed |
| Checks | Whether a test, build or lint command passed |
| Focus | Whether this project's window had focus |
| Liveness | Signs of life through a run, so a silent run can be split |
| Preview | A local preview page belonging to this project |
| Attribution | How a report is tied to a project folder |

## Agent harnesses

| Harness | Lifecycle | Prompt | Tool links | Decision | Reply length | File changes | Checks | Focus | Liveness | Preview | Attribution | Feature text |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Claude Code | yes | yes | yes | yes | yes | yes | yes | no | no | n/a | yes | yes: prompt and patch |
| Codex | yes | yes | yes | yes | part | yes | part | no | no | n/a | yes | yes: prompt and patch |
| Cursor agent | yes | yes | part | no | no | yes | part | no | no | n/a | yes | yes: prompt and edit |
| Gemini CLI | yes | yes | no | no | no | no | no | no | no | n/a | yes | no |
| GitHub Copilot CLI, Factory Droid, Qwen Code | yes | yes | no | no | no | no | no | no | no | n/a | yes | no |
| Hermes Agent | yes | yes | no | no | no | no | no | no | no | n/a | yes | no |
| opencode, Kilo, pi, omp (Tandem plugin) | yes | part | no | no | no | no | no | no | no | n/a | yes | no |
| amp (Tandem plugin) | part | no | no | no | no | no | no | no | no | n/a | yes | no |
| Qoder, Kimi Code, Devin, fx, Grok Build, Snowflake Cortex Code (CoCo) | yes | yes | yes | part | no | yes | part | no | no | n/a | yes | no |
| Antigravity agent | yes | yes | part | no | no | yes | part | no | no | n/a | yes | no |
| DeepSeek Harness (through its Claude Code bridge) | yes | yes | yes | no | no | yes | part | no | no | n/a | yes | no |
| Anything else, through the generic adapter | part | no | no | no | no | no | no | no | no | n/a | yes | no |

"Feature text" is whether a report carries the words themselves, which is all a feature record can be derived from.
Claude Code, Codex and Cursor are read: their payloads hold the prompt and the patch the tool was going to send
anyway, and nothing new is collected. The others only say that a prompt happened. Gemini CLI, Copilot, Droid, Qwen,
Hermes and the plugin sources are not wired, and none of them is documented here, or covered by a fixture, as carrying
prompt or diff text, so there would be nothing to read even if the hook were added. Nothing is read unless
`tandem features on` was run by hand: see [Privacy](#privacy).

The Qoder, Kimi Code, Devin, fx, Grok Build, Antigravity, DeepSeek Harness and Snowflake Cortex Code rows were built in December 2026 from
their published hook documentation (and, for fx and DeepSeek Harness, their source). The tests send payloads shaped
that way to the real hook. **None of those eight has been run live**, so read their rows as what should arrive, not
what has been seen to. Token counts aren't read for them.

Not connected, and why. Kairos also reads Cline, Roo Code and Freebuff from their session logs. Tandem connects through
hooks it can install and remove cleanly, and none of the three publishes a hook format that was checkable in December
2026: Cline's docs give two different global folders, Roo Code has no hooks, and Freebuff documents none. Cline and Roo
Code run inside VS Code. The Tandem extension can report supported input and checks, but cannot identify who changed a document.
Snowflake Cortex Code also loads Claude Code's user settings, so a hook installed for Claude Code runs inside it too;
the recorder tells those apart by the project variable CoCo sets, and counts them as CoCo.

Focus, liveness and preview come from elsewhere, never from an agent harness:

| Source | Lifecycle | Prompt | Tool links | Decision | Reply length | File changes | Checks | Focus | Liveness | Preview | Attribution |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| VS Code family, through the Tandem extension | n/a | n/a | n/a | n/a | n/a | no author-labelled changes | n/a | yes | no | n/a | yes |
| Editors with a WakaTime or Hackatime plugin | n/a | n/a | n/a | n/a | n/a | no | n/a | no | no | n/a | yes |
| Browser host | n/a | n/a | n/a | n/a | n/a | n/a | n/a | no | no | yes | yes |

Nothing in this repository sends `agent.run.liveness`, so the engine's liveness split is waiting for an adapter that
does. The extension's focus samples and the browser's previews are how reading a reply and a running dev server are
tied to a project.

## Claude Code

Hooks registered: `UserPromptSubmit`, `Stop`, `SessionEnd`, `StopFailure`, and in the background `PreToolUse`,
`PostToolUse`, `PostToolUseFailure`, `PermissionRequest`, each with a `*` matcher.

This is the reference shape. A call reports its name and arguments before it runs and its result after, so start and
end pair on the call's own id. `PostToolUseFailure` says whether the failure was an error or an interrupt. Edits
carry the file, so the changed files are known; a Bash call carries its command, so test, build and lint verdicts
come from the exit code; `Stop` carries the reply, so its length in words is known. Token counts come from the
transcript at `transcript_path`, whose shape this recorder reads.

## Codex

Hooks registered in `$CODEX_HOME/hooks.json`: `UserPromptSubmit`, `Stop`, `SessionEnd`, `Interrupt` in the turn
itself, and `PreToolUse`, `PostToolUse`, `PermissionRequest` marked `async` so the agent never waits for Tandem.
Every entry asks for 3 s, the ceiling Codex gives its shortest hooks (`SessionEnd` and `Interrupt`).

- **Tool links.** Every call arrives with `tool_name`, `tool_input` and `tool_use_id`, the same shape Claude Code
  uses, so calls pair start to end and carry a keyed operation signature.
- **Result class.** Codex's `PostToolUse` has no field that says whether the call went well, and its `tool_response`
  is typed "any" with no documented contents. Every finished Codex call is therefore recorded as `unknown`, never as
  `ok`: fewer claims, no wrong claim.
- **Decision.** `PermissionRequest` is a real prompt to you, so a wait is recorded, and the approval that follows it
  pairs back to the same call. A `PreToolUse` with `review_only` records nothing: Codex says the call is only reviewed,
  that no action runs and that no `PostToolUse` follows, so Tandem neither opens nor closes a call for it.
- **File changes.** `apply_patch` carries a patch in `tool_input.command`. Its `*** Update File`, `*** Add File`,
  `*** Delete File` and `*** Move to` lines give the files, resolved against the session's `cwd`, so a rename counts
  both the file it was and the one it becomes. The patch text, its hunks and its contents are not stored.
- **Checks.** A shell command is classified the same way as any other, so `cargo test` or `npm run build` counts as
  a check that ran. With no exit code in the payload, the verdict is `ran`, not `pass`.
- **Reply length.** `Stop` carries `last_assistant_message`; only its word count is kept. Token counts are not read
  here: `usage::mark` records how long the transcript was when the run began and `usage::finish` adds up the
  `message.usage` lines written after it, a shape Codex's own JSONL does not have, so those runs report no tokens.
- **Attribution.** The session's `cwd`, like Claude Code.

Setup cannot finish this alone: Codex skips a new hook until you run `/hooks` in it and approve the entry, so
`tandem setup` says so rather than claiming the tool is connected.

## Cursor agent

Hooks registered in `~/.cursor/hooks.json`, with the file's `version` set to `1`: `beforeSubmitPrompt`, `stop`,
`sessionEnd`, `postToolUse`, `postToolUseFailure`, `afterFileEdit`.

- **Tool links.** Cursor reports a call once, when it has finished. The start is placed the documented `duration`
  before the end, never earlier than when this run last reported, so the pair is real but the start is derived, not
  observed. A duration of more than 15 minutes is treated as no duration at all.
- **Result class.** `postToolUseFailure` splits failures by `failure_type`, and an interrupted call closes the run as
  interrupted. A call refused at a prompt (`permission_denied`) never ran, so its result is `unknown`, not `error`. A
  successful call has no documented verdict, so it is recorded as `ok` from the event name alone.
- **Decision.** None. Cursor's permission hooks (`beforeShellExecution`, `beforeMCPExecution`, `beforeReadFile`,
  `beforeTabFileRead`, `subagentStart`, `preToolUse`) block the action when a hook replies with JSON that does not
  match their schema. An observation hook must not be able to stop your work, so Tandem registers none of them and
  records no waits or approvals for Cursor.
- **File changes.** `afterFileEdit` names the file; the text before and after it is ignored. The documents give no
  line counts for an edit.
- **Checks.** Cursor puts the tool's own JSON in `tool_output`, and only the `exitCode` number is read from it, up to
  1 MB. That gives a real verdict for a shell call: `pass` or `fail` rather than `ran`. Without a number in the output,
  the check says only that the command ran. Anything else about the output is dropped.
- **Reply length.** No documented field carries the reply, so nothing is recorded.
- **Attribution.** `workspace_roots`, since Cursor's hooks carry no `cwd`. The conversation id names the task, with
  the generation id only as a fallback.

Cursor's payload also carries `model`, `model_id`, `cursor_version`, `session_id`, `transcript_path` and `user_email`.
Only `model` is kept, as a label on the run's start, and only when it fits 48 characters. The rest are dropped.

## The harnesses with lifecycle only

Gemini CLI, GitHub Copilot CLI, Factory Droid, Qwen Code and Hermes Agent report prompts and run boundaries.
The generic adapter can report run boundaries. Without tool calls, `delegated-v2` has no basis for additional agent credit.

The following plugin behavior is tested with simulated host events. Verify the installed host version before relying on it.

- OpenCode and Kilo queue events separately per session and timestamp them before parent lookup. Only a confirmed root
  can report a prompt. Synthetic and ignored parts and the headless run command are excluded. A missing parent lookup
  can suppress a prompt while the run itself remains visible.
- Pi and OMP require top-level interactive input in a UI for a prompt. Child runs provide machine activity and use
  a separate session identity. A child stop cannot close a top-level run.
- Amp reports confirmed top-level run boundaries only. Starting a thread gives no prompt evidence.

GitHub Copilot CLI
is connected by a Tandem-written hooks manifest that registers only `UserPromptSubmit`, `Stop` and `SessionEnd`;
Factory Droid and Qwen Code are wired with the Claude Code hook shape and labelled untested by `tandem setup`.

These rows are weaker evidence than the three above. No fixture file and no replay test covers any of them: what is
recorded here is the name each harness gives a prompt, a start and a stop, read from `phase()` in the adapter. The
engine's parity test sends events labelled `gemini-cli` and the generic adapter's source through the ledger, which
shows the policy treats them the same way, not that their payloads arrive as described.

## What was read, and when

| Harness | Where the payloads came from | Version label |
| --- | --- | --- |
| Codex | Generated wire schemas in `openai/codex`, `codex-rs/hooks/schema/generated`, read from the `main` branch on 2026-12-06, and the patch grammar in the OpenAI Codex prompting guide, same date. The hooks documentation page (`learn.chatgpt.com/docs/agents/codex/cli/hooks`) is cited in the fixtures and returns 404 as of 2026-12-06 | None available: Codex does not tie the hook schema to a release, so the fixtures are labelled by the date they were read |
| Cursor | `cursor.com/docs/agent/hooks`, which answers 308 to `docs.grok.com/build/agents-window/hooks` and now brands the app "Grok Build", read 2026-12-06 | Config schema `version: 1` and the page's own `cursor_version` example `1.7.2`. No application release is named |
| Claude Code | Payloads written in the daemon's tests from the documented hook shapes | None: no fixture files, so no version claim |

The fixture sets live in `crates/daemon/tests/fixtures/codex` and `.../fixtures/cursor`, each with a `SOURCE.md` that
lists what came from the documents and what was changed for the test. Those are the only versions this matrix calls
tested.

## Three Codex readings that are assumptions

Codex's schemas type `tool_input` as "any" and never say what it holds, so these readings rest on the shape rather
than on a sentence in the documents:

1. A patch's `PostToolUse` repeats the same `tool_input` as its `PreToolUse`, because that field names the arguments
   of the call both events report. `parent_tool_use_id` is a different call: the outer shell hook whose command Codex
   intercepted.
2. A `PermissionRequest` repeats the pending call's `tool_input`. It has no `tool_use_id`, so the tool name plus a
   hash of its arguments is the only way to pair the prompt with the call that runs after it.
3. A `*** Move to` line renames the file whose header it follows, so a rename changed both the old path and the new
   one. The grammar explains the line; it does not say which path to credit.

If a Codex build sent any of these differently, the adapter would lose that pairing and record a wait with no
approval, or a rename with one file instead of two: fewer signals, never a wrong one.

## Privacy

Nothing a harness says in free text is stored. What reaches the journal from each source is a closed vocabulary, a
bounded count or a hash, plus paths only as hashed resource ids inside a project.

Every run start also keeps which harness reported it and, when the harness names one, its model as a label of at most
48 characters. The harness name changes nothing about the credit; the dashboard shows where the time came from.

| Harness | Read and kept | Read and dropped |
| --- | --- | --- |
| Claude Code | session id as a hashed task, event name, the tool's category, a hash of its arguments, file paths as hashed resource ids, a command classified into a check with its verdict, reply length in words, token sums; with `tandem features on`, one feature record of labels per prompt and per patch | prompt text, command text, patch text, tool results, file contents, transcript paths, the reply itself |
| Codex | as above, plus the files an `apply_patch` header named, and, with the switch on, one feature record per prompt and per patch | prompt text, patch hunks and contents, `last_assistant_message`, `tool_response`, `permission_mode` beyond the two values that mean "you decide", `workspace_cwd`, transcript paths |
| Cursor | conversation id as a hashed task, event name, tool name as a category, a hash of the arguments, `failure_type`, `duration`, `exitCode`, edited file paths | prompt text, `tool_input` values, `tool_output` apart from `exitCode`, `model_id`, `cursor_version`, `session_id`, `user_email`, transcript paths, `generation_id` once a conversation id is present; with the switch on, one feature record per prompt and per edit |
| Plugins and adapters | session id as a hashed task, a phase, a project folder resolved to a project id | everything else, including prompts |
| Editors and WakaTime | which file, what kind of activity, whether the window was focused, one idle number | file paths as text, branches, line and cursor positions, diff counts |

Four tests hold this line: `no_reported_payload_leaves_a_canary_behind` replays every fixture in both sets, reads every
row the daemon stored and the journal file itself, and fails if a canary appears anywhere; the recorder's Claude Code
test checks the same way that no prompt, command, reply or file content is kept;
`switching_it_on_adds_records_and_writes_no_text` compares a run with the switch on against the same run with it off,
row for row, and reads the journal file for the canary words; and `a_record_leaves_the_machine_and_its_words_do_not`
replays a prompt and a patch that carry a live-format key, a token, an address, a name, a path and a passphrase, then
reads every outbox row, every byte of the files in the state folder and every body posted to a local server, and looks
for any run of four characters of that text that the recorder does not write for its own reasons.

### What a feature record reads

`tandem features on` is the only thing that makes the recorder read a prompt or a patch, and it prints every field a
record can hold before it moves the switch. Nothing is on by default, the agreement is dated in the journal, and
`tandem features off`, `tandem pause` and an excluded folder each stop the reading again, immediately.

When it is on, the text is read in the hook process, turned into one record of closed labels and bounded numbers, and
dropped: no identifier is derived from text, and the record's own id is a random uuid. A patch is read only from the
diff the editor adapter already handed over, capped at 256 KiB and 20,000 lines, and never for a file the rules guard:
a name holding `secret`, `token`, `password`, `credential` or `apikey`, one of the key and credential files
(`id_rsa` and friends, `.netrc`, `.npmrc`, `.pypirc`, `.git-credentials`, `.htpasswd`), a key or certificate suffix
(`.pem`, `.key`, `.p12`, `.pfx`, `.crt`, `.asc`, `.kdbx`), a binary suffix (`.png` through `.so`), a path with a
control byte in it, or anything `projects::excluded` already keeps out, which covers `.env` and the build trees. A
language or wording the rules do not reach is recorded as a missing flag, never as a negative label.

By default a hook waits up to 25 ms for an individual extractor. On timeout it writes a `source.health`
note with the code `features-late`, keeps no record, and answers the harness as if nothing happened, at most one note
per ten minutes. If another report on the same calling thread arrives before that work finishes,
it skips optional extraction rather than waiting a second time; its ordinary events are unaffected. A late answer
is never attached to a later report. The timeout limits the worker wait, not process startup, scheduler delay,
journal I/O or lock contention. The other codes are `features-too-large` (text past the cap), `features-skipped` (a path the rules
guard) and `features-refused` (a record that would not pass the server's decode).
`a_hook_answers_within_its_bound_with_extraction_on` times 120 reports with the switch on against 120 with it off,
using the production default 25 ms worker budget, and checks both against the same 50 ms in-process p95 bound.
Run the isolated test with `--nocapture` to see both p95s and how many feature records were kept; semantic tests
check their contents separately without the timing fixture's deadline.

## Latency

Hooks have to stay out of the way. `a_hook_answers_within_its_bound` in `crates/daemon/src/observe.rs` times the hook
path over every fixture and checks the 95th percentile against 50 ms. That bound covers the hook's own work (parse the
payload, write the journal) measured in process; it does not include starting the binary, which is what a harness pays
when it runs the command. The release-build figure in the build record, 3.5 ms at the 95th percentile, is the
end-to-end number.

The Codex and Claude Code tool hooks are registered to run in the background, and every hook entry ends with
`|| exit 0`, so a Tandem failure cannot block a tool call. A hook prints nothing a harness does not ask for, except
the answer Cursor's `beforeSubmitPrompt` requires, which is always to continue.

## Engine side

The events these adapters emit are the same typed events Claude Code already produced, so `crates/engine` needed no
policy change. `crates/engine/tests/harness_parity.rs` runs one timeline of payloads under different harness names and
asserts that the totals are identical: the brand of the tool changes nothing about the credit. The daemon's
`which_harness_reported_a_run_does_not_change_the_credit` proves the same thing one level down, from hook payloads to
ledger.

## What is still unverified

- No live Codex, Cursor or Claude Code was exercised. Every mark here rests on the published payload shapes and on
  fixtures replayed through the real binary.
- A Codex or Cursor build may send fields the schemas on `main` do not mention, or omit ones they do.
- Token counts come only from transcripts in the shape this recorder sums, which is Claude Code's. A Codex or Cursor
  transcript is opened just to note where the run's part begins, so those runs report no tokens.
- Cursor says nothing about how long a reply was, and a call it reports as successful carries no verdict beyond the
  fact that it finished.
- Nothing has been run on Windows or macOS. The hook code is cross-platform, with the platform-specific parts behind
  `cfg` and a fallback.
