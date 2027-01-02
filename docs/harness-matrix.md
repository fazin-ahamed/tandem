# Harness capability matrix

[Back to the README](../README.md)

What Tandem can prove about a run depends on what the harness reports. This is what each one reports, and what the
recorder therefore does and does not claim about it.

Codex and Cursor use the fixture files under `crates/daemon/tests/fixtures`. Claude Code and several other
harnesses use documented payloads in [recorder tests](../crates/daemon/tests/recorder.rs). These tests run the
actual binary and check what reached the journal. A replay does not verify a particular installed host. The
[plugin tests](../apps/adapters/test_origins.cjs) exercise simulated host callbacks.

For Amp Orbs, Capy, Claude Code on the web, Cursor and Copilot cloud agents, managed Codex, ACP or MCP,
see [setup, limitations and removal](cloud-agents.md). Those connections only report agent activity.

## Connecting local agents

Run `tandem setup` once or select **Connect** beside a detected tool in the desktop app. Preview the changes with `tandem setup --dry-run`. Restart the host and approve any new hooks it shows. Check `tandem doctor` after a turn. A configured connection means the files are present. A recent report confirms the host actually used them.

Use `tandem connect NAME` or `tandem disconnect NAME` for an individual connection. To track a checkout before the first turn, run `tandem add /absolute/path/to/project`. Local metadata readers need a running recorder and an already tracked checkout. They ignore history, pauses, changed project bindings and runs older than 15 minutes. Setup can enroll detected readers. Background discovery cannot.

| Host | Name or command | What reaches Tandem |
| --- | --- | --- |
| Cline 3 CLI | `cline` | The JavaScript plugin reports machine turns. The Cline editor extension has a different API and is outside this connection. |
| Roo Code | `code` or `roo` | The shared VS Code extension observes the active Roo API in a trusted, local, single-folder workspace. Root tasks only. Use `disconnect roo` to keep editor tracking. |
| OpenCode, OpenChamber | `opencode` or `opencode2` | The OpenCode server running the session loads one plugin. Setup selects v2 when it can identify it. For an ambiguous CLI, disconnect the other version before switching. OpenChamber shares the server's reports. |
| T3 Code | `t3code` | Completed runs from the local v2 projection. The workspace and any worktree must match the project. A matching provider hook takes precedence. |
| Freebuff / Codebuff | `freebuff` | Latest completed user and agent pair in the local Manicode project store. The reply ID and last main-agent activity bound the run. Other storage layouts are skipped. |
| Freebuff Desktop | `freebuff-desktop` | Latest finished turn in a tracked checkout from the desktop v2 store under `~/.config/freebuff-desktop/projects`. Skips unfinished, automatic, sponsored and coordinator runs. |
| Warp | `warp` | A terminal query in the local database gives a timestamp. There is no measured end, so the run adds zero duration. |
| Zed Agent | `tandem connect zed-agent` | Separate opt-in for [client trace logging](../PRIVACY.md#local-agent-metadata). Pairs native message and completion records with a single stored workspace. |
| Kiro CLI v3, JetBrains Junie, Trae and Trae CN | `kiro-agent`, `junie`, `trae-agent`, `trae-cn` | Prompt-to-stop boundaries with a session and working directory. Approve new hooks in the host when prompted. |
| Windsurf Cascade | `cascade` | Prompt and response events by trajectory, with the hook's working directory as the workspace. |
| DeepSeek Harness | `dsh` | The local plugin watches top-level session turn starts and ends. No bridge package is required. Restart DSH after setup. Child and seeded sessions are skipped. |
| [Mistral Vibe](https://docs.mistral.ai/vibe/code/cli/hooks), Crush | `vibe`, `crush` | Main-agent notifications or turn hooks. An interrupt or session exit can close a turn without declaring success. |
| [Augment / Auggie](https://docs.augmentcode.com/cli/v0/hooks), [Command Code](https://commandcode.ai/docs/hooks) | `augment`, `commandcode` | First tool through stop. A tool-free reply has no measurable start. Auggie requires one workspace root. |
| Aider | `tandem aider --` with normal Aider arguments | Launch in a tracked checkout. A private local analytics log provides send and result times to the second. Run plain `aider` to stop using the connection. |
| Capy, Pi Durable | `tandem connect capy`, `tandem connect pi-durable` | Run in the Git root. The [host must load the generated plugin](cloud-agents.md#capy-and-pi-durable). |
| ACP and MCP | [Launch commands](cloud-agents.md#local-agents-using-acp) | Local ACP turns or MCP tool and sampling calls over stdio. |

A machine interval alone earns zero human time.

### Native verification

These Linux x86-64 checks use disposable homes, test projects and a local model endpoint. Each successful run had a matching start and end in the recorder journal. The model provider and billing were outside the test. Only a recent report in `tandem doctor` confirms delivery from your installation.

| Evidence | Hosts |
| --- | --- |
| Successful run with a prompt submission event | Claude Code, Codex, Gemini CLI, Kimi Code, Qwen Code, GitHub Copilot CLI 1.0.129, Factory Droid 1.44.1, Grok Build 1.0.77, fx 0.0.20 |
| Successful run with machine events only | [Cline 3.0.61 and 3.0.77](../research/cline-native-replay.py), [Aider 0.86.2, Crush 1.2.1, Mistral Vibe 3.2.10 and OpenCode 1.19.0](../research/native-agent-replay.py), OpenCode 2.7.0, Kilo CLI 7.11.3, Hermes 0.21.3, headless Pi and Oh My Pi, Pi Durable 1.12.0 |
| Successful run after fixes to project selection or setup | JetBrains Junie 3110.7 (global hooks use `project_path`), DeepSeek Harness 0.2.2-rc.5 and 0.4.0-rc.2 (native plugin). Both record agent events only. |
| Host using a shared adapter | OpenChamber 2.12.1 created and sent a session through its managed OpenCode 2.7.0 server. The journal showed one completed OpenCode run. |
| GitHub Copilot inside VS Code | VS Code 1.151.1 with Copilot Chat 0.79.0 sent an Agent prompt to a local custom endpoint. The beta.27 journal had exactly one prompt and one matching completed run. This check used the editor's Copilot harness with user hooks enabled. |
| Zed Agent | Zed 1.33.0 returned a local model reply in one workspace. After explicit opt-in, the beta.27 recorder paired the native send and completion traces with the stored thread. It recorded one machine interval and left the outcome unknown. |
| Review boundary | Roo Code 3.54.0 on VS Code 1.110.0 returned a model answer. Tandem closed the run as unknown on `taskIdle` while Roo awaited review. On VS Code 1.151.1 and Insiders 1.147.0, Roo could not find ripgrep. Only the start event arrived. |
| Failed run only | Snowflake Cortex Code emitted start and end on a connection failure. A successful authenticated turn remains unverified. |
| Schema or fixture evidence | Ten T3 Code intervals from this checkout were replayed with fresh timestamps and anonymous IDs into an isolated v2 projection. The recorder emitted 20 machine events with no duplicates on rescan. The installed Freebuff Desktop schema matched. Freebuff / Codebuff CLI, Freebuff Desktop and Warp use isolated stores in tests. Freebuff CLI stopped at its login prompt. Warp exposes a query time only. |
| Still need a successful native turn | Cursor CLI, Kiro CLI 3.14.0, Antigravity 1.6.7, Auggie 0.37.1, Devin CLI 3000.18.13, Qoder and Command Code required sign-in. Amp, Trae, Trae CN, Windsurf Cascade, Devin Desktop and Capy on a paired device still need full native tests. |

[Run a native check](../research/native-agent-replay.py) with `python3 research/native-agent-replay.py /path/to/tandem droid /path/to/droid`. The same runner covers `aider`, `crush`, `vibe`, `opencode`, `opencode2`, `kilo`, `copilot`, `grok`, `fx`, `hermes`, `junie`, `dsh` and `pi-durable`. Use the real binary, including the standalone Copilot CLI. An editor launcher with the same name can require a separate install. The runner checks source, run ID, outcome, duplicate events and leakage of test message content.

The packaged Linux beta.27 recorder also completed two native stdio checks. OpenCode 1.19.0 answered an ACP v1 prompt and the official MCP filesystem server 1.0.0 read a test file. Each produced exactly one completed machine run. Pass `acp` with the OpenCode v1 executable or `mcp` with `mcp-server-filesystem` to the same runner. ACP v2 and MCP sampling still use simulated peers.

The six cloud adapters sent 14 test deliveries through a local receiver. Replaying those reports through the API and PostgreSQL produced eight distinct runs with zero human credit. Amp Orb, Capy Cloud, Claude Code on the web, Cursor Cloud, GitHub Copilot cloud agent and managed Codex Cloud still need provisioned workspaces with the proper keys and permissions for live verification.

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
| Gemini CLI | yes | yes | part | no | no | no | no | no | no | n/a | yes | no |
| GitHub Copilot CLI and VS Code, Factory Droid, Qwen Code | yes | yes | part | no | no | no | no | no | no | n/a | yes | no |
| Hermes Agent | part | no | no | no | no | no | no | no | no | n/a | yes | no |
| opencode, Kilo, pi, omp (Tandem plugin) | yes | part | no | no | no | no | no | no | no | n/a | yes | no |
| Cline 3 CLI (JS plugin) | yes | no | no | no | no | no | no | no | no | n/a | yes | no |
| Amp (Tandem plugin) | part | no | no | no | no | no | no | no | no | n/a | yes | no |
| Qoder, Kimi Code, Devin, fx, Grok Build, Snowflake Cortex Code (CoCo) | yes | yes | yes | part | no | yes | part | no | no | n/a | yes | no |
| Antigravity agent | yes | yes | part | no | no | yes | part | no | no | n/a | yes | no |
| DeepSeek Harness (native plugin) | yes | no | no | no | no | no | no | no | no | n/a | yes | no |
| Anything else, through the generic adapter | part | no | no | no | no | no | no | no | no | n/a | yes | no |

The feature extractor reads prompt and patch text only for Claude Code, Codex and Cursor, and only after
`tandem features on`. Other harnesses can report boundaries or counts without contributing feature text.
See [Privacy](#privacy).

Capability columns describe the adapter. See [native verification](#native-verification) for the specific hosts, versions and outcomes seen in tests. A completed model turn does not establish that every tool hook fires.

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
- **Checks.** Cursor puts the tool's JSON in `tool_output`. Tandem parses strings up to 1 MiB and checks the
  exit code and execution status. An interrupted, timed-out or background command keeps its tool activity
  without a check result. Conflicting numeric exit codes give `ran`, and an explicit error blocks a pass.
  Tandem discards the output after reading the status.
- **Reply length.** No documented field carries the reply, so nothing is recorded.
- **Attribution.** `workspace_roots`, since Cursor's hooks carry no `cwd`. The conversation id names the task, with
  the generation id only as a fallback.

Cursor's payload also carries `model`, `model_id`, `cursor_version`, `session_id`, `transcript_path` and `user_email`.
Only `model` is kept, as a label on the run's start, and only when it fits 48 characters. The rest are dropped.

## Other hooks and plugins

- Gemini CLI pairs `BeforeTool` with `AfterTool` and recognizes a reported error. Qwen Code and Factory Droid use
  Claude-shaped tool hooks. Qwen also reports failed calls and failed turns. Correlation can be approximate
  where a host omits the call ID.
- Copilot CLI and VS Code report successful and failed tool completions. A completion gives a point in time
  unless the host includes a duration. Tandem avoids pre-tool permission hooks for these hosts.
- Hermes reports model calls. A model call alone cannot establish that a person submitted a prompt.
- OpenCode and Kilo queue events separately per session. Only a confirmed root can report a prompt.
  Synthetic and ignored parts and the headless run command are excluded.
- Pi and OMP require top-level interactive input in a UI for a prompt. Each checkout and child has a separate
  session identity so a child stop cannot close a parent run.
- Amp requires a confirmed top-level thread and captures its workspace before parent lookup. A delayed end
  must match the active message. Amp and Cline can contribute daily tool outcome counts to the opt-in local
  [recovery report](recovery.md). These summaries do not establish human input.
- Setup detects Cline 3 CLI. Use `tandem connect cline` to refresh it. [The Linux replay](../research/cline-native-replay.py)
  covers successful and failed reads and a provider error. Cline 3.0.77 finished via `submit_and_exit`.
  Cline 3.0.61 aborted on that tool in the test, which the recorder marked unknown. It completed with a plain reply.
- The generic adapter binds both edges to the same checkout, project, source and session. It reports machine
  boundaries only. A missing or ambiguous end cannot transfer a run to a different checkout.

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
| Cursor | conversation id as a hashed task, event name, tool name as a category, a hash of the arguments, `failure_type`, `duration`, check verdict from exit code and execution status, edited file paths | prompt text, `tool_input` values, raw `tool_output`, `model_id`, `cursor_version`, `session_id`, `user_email`, transcript paths, `generation_id` once a conversation id is present; with the switch on, one feature record per prompt and per edit |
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
