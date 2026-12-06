# Cursor / Agents Window hook payloads

Derived from the published Cursor hooks reference.

- Source page: https://cursor.com/docs/agent/hooks (fetched 2026-12-06). The URL answers with a
  `308` redirect to `https://docs.grok.com/build/agents-window/hooks`, so the text was read from
  there; the event names and payload fields quoted below are the ones that page documents for
  `~/.cursor/hooks.json` and `<project>/.cursor/hooks.json`.
- Configuration schema version: `1` (the file's required top-level `version` field). The documents do
  not name an application release for these payloads; `cursor_version` is carried in each one as the
  string field `1.7.2` in the page's own example. These fixtures are therefore labelled by the date
  they were read. They have not been captured from a running editor: no live harness was exercised.

Changed from the documents, and only here:

- `__PROJECT__` and `__HOME__` stand in for the temporary folders the test creates, so that recorded
  paths exist and attribution resolves.
- `PROMPT-SECRET-CURSOR`, `__TEST_SECRET__`, `__EDIT_SECRET__`, `__FAIL_SECRET__`, `__USER_EMAIL__`
  are leak canaries in free-text fields, including `user_email`; the adapter must never store them.
- Identifier values are invented but shaped as documented.

## Files

| File | Event | Documented fields this adapter reads |
| --- | --- | --- |
| `before_submit_prompt.json` | beforeSubmitPrompt | hook_event_name, conversation_id, prompt |
| `post_tool_use_shell.json` | postToolUse | hook_event_name, conversation_id, tool_name, tool_input.command, tool_output (for `exitCode` only), tool_use_id, duration |
| `post_tool_use_write.json` | postToolUse | as above, plus tool_input.file_path |
| `post_tool_use_failure.json` | postToolUseFailure | hook_event_name, conversation_id, tool_name, tool_use_id, failure_type, duration, is_interrupt |
| `post_tool_use_denied.json` | postToolUseFailure | as above, with `failure_type` `permission_denied` |
| `post_tool_use_interrupted.json` | postToolUseFailure | as above, with `is_interrupt` true |
| `after_file_edit.json` | afterFileEdit | hook_event_name, conversation_id, file_path |
| `stop.json` | stop | hook_event_name, conversation_id, status |
| `session_end.json` | sessionEnd | hook_event_name, conversation_id, reason |
| `session_end_aborted.json` | sessionEnd | as above, with `reason` `aborted` |

Every agent hook also carries `generation_id`, `model`, `model_id`, `cursor_version`,
`workspace_roots`, `user_email`, `session_id` and `transcript_path`; the adapter uses
`conversation_id` (falling back to `generation_id`) and `workspace_roots` alone.

Cursor documents no field that says whether a successful call's result was good or bad, and none
that reports the line counts of an edit. Its permission hooks (`beforeShellExecution`,
`beforeMCPExecution`, `beforeReadFile`, `beforeTabFileRead`, `subagentStart`, `preToolUse`) block
the action when a hook replies with JSON that does not match their schema, so Tandem registers none
of them: an observation hook must not be able to stop your work.
