# Codex CLI hook payloads

Derived from the generated wire schemas published for OpenAI Codex's command hooks.

- Source page: https://learn.chatgpt.com/docs/agents/codex/cli/hooks (fetched 2026-12-06;
  `cursor.com`-style Markdown twins are served by appending `.md`)
- Schema files: https://github.com/openai/codex/tree/main/codex-rs/hooks/schema/generated
  (`session-start.command.input`, `user-prompt-submit.command.input`, `pre-tool-use.command.input`,
  `permission-request.command.input`, `post-tool-use.command.input`, `stop.command.input`,
  `interrupt.command.input`, `session-end.command.input`), fetched 2026-12-06.
- Patch grammar: https://developers.openai.com/codex/prompting (fetched 2026-12-06).

Every field name, required-ness and enum value below comes from those schemas. Codex does not tie
the hook schema to a release version, and the linked `main` branch schemas may carry fields a given
installed build does not, so these fixtures are labelled by the date they were read rather than by a
version. They have not been captured from a running Codex: no live harness was exercised.

Changed from the documents, and only here:

- `__PROJECT__` stands in for the temporary project folder the test creates, because the recorded
  paths have to exist for attribution to resolve.
- `PROMPT-SECRET-CODEX`, `__TEST_SECRET__`, `__PATCH_SECRET__`, `__REPLY_SECRET__` are leak canaries
  in free-text fields; the adapter must never store them.
- Values in the documented shapes are invented but plausible (model name, ids, timestamps).
- `tool_response` is typed "any" by the schema and its contents are documented nowhere, so no
  fixture value is read by the adapter; it is present to show the field arrives.

## Files

| File | Event | Documented required fields |
| --- | --- | --- |
| `session_start.json` | SessionStart | cwd, hook_event_name, model, permission_mode, session_id, source, transcript_path |
| `user_prompt_submit.json` | UserPromptSubmit | cwd, hook_event_name, model, permission_mode, prompt, session_id, transcript_path, turn_id |
| `pre_tool_use_bash.json` | PreToolUse | cwd, hook_event_name, model, permission_mode, session_id, tool_input, tool_name, tool_use_id, transcript_path, turn_id |
| `permission_request.json` | PermissionRequest | cwd, hook_event_name, model, permission_mode, session_id, tool_input, tool_name, transcript_path, turn_id |
| `post_tool_use_bash.json` | PostToolUse | cwd, hook_event_name, model, permission_mode, session_id, tool_input, tool_name, tool_response, tool_use_id, transcript_path, turn_id |
| `pre_tool_use_patch.json` | PreToolUse | as above, with `tool_name` `apply_patch` |
| `pre_tool_use_review.json` | PreToolUse | as above, plus `review_only: true`: recorded, never run, no PostToolUse follows |
| `post_tool_use_patch.json` | PostToolUse | as above; `parent_tool_use_id` is the outer shell call Codex intercepted |
| `stop.json` | Stop | cwd, hook_event_name, last_assistant_message, model, permission_mode, session_id, stop_hook_active, transcript_path, turn_id |
| `interrupt.json` | Interrupt | cwd, hook_event_name, model, permission_mode, session_id, transcript_path, turn_id |
| `session_end.json` | SessionEnd | cwd, hook_event_name, reason, session_id, transcript_path (`reason` is always `other` today) |

The patch grammar in `tool_input.command` (`*** Begin Patch`, `*** Update File: <path>`,
`*** Add File: <path>`, `*** Delete File: <path>`, `*** Move to: <path>`, `*** End Patch`, `@@` and
`+`/`-`/space change lines) is from the OpenAI Codex prompting guide,
https://developers.openai.com/codex/prompting (fetched 2026-12-06). Patch paths are relative to the
session `cwd`.

Tool names Codex matches on: `Bash` for shell commands and `exec_command`, `apply_patch` (also
matchable as `Edit` or `Write`). Hosted tools such as `WebSearch` fire no tool hooks at all.

## Read from the shape, not from a sentence in the documents

The schemas type `tool_input` as "any" and never say what it holds, so these readings are assumptions
the fixtures make visible rather than documented facts:

- A patch's PostToolUse carries the same `tool_input` as its PreToolUse, because the field names the
  arguments of the call both events report. `parent_tool_use_id` is a different call: the outer shell
  hook whose command Codex intercepted.
- A PermissionRequest repeats the pending call's `tool_input`. It has no `tool_use_id`, so the tool
  name plus its arguments, hashed, are the only way to pair the prompt with the call that runs after
  it.
- `*** Move to: <path>` renames the file whose `*** Update File:` header it follows, so the path it was
  and the path it becomes are both files that call changed. The grammar says what the line means, not
  which path to credit; reading both keeps a later review of the renamed file tied to the run.

If a Codex build sent any of these differently, the adapter would lose the pairing and record a wait with
no approval: fewer signals, never a wrong one.
