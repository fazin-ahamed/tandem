# Private terminal pilot for Tandem

This is a terminal-only, opt-in **shadow** runner, not a system-wide hook or official-hours integration. It does not change program policy, score, billing, or account status. There are two separate activities: seeing a native timeline, and rehearsing a reviewer decision on fictional data.

## Run the tested integration: Pi 1.10.0

Pi's [JSON output](https://github.com/pi0/pi-mono/blob/main/packages/coding-agent/docs/json.md) provides native agent and tool lifecycle events. The tested route supplies those to an explicit pipeline the builder owns:

```sh
pi --mode json --no-session "Your task" \
  | node research/terminal-pilot/pi-preview.cjs --capture-first-run --out tandem-preview.json
node research/terminal-pilot/explain.cjs tandem-preview.json
```

That first command uses **your normal Pi model configuration** (and may incur its normal costs). Use the no-spend command below to try the pilot itself. The preview receives a real-time stream; replaying a file through the pipe later doesn't recover original timings. It keeps only the first invocation, and raw content is never saved by Tandem.

```sh
# Requires official Pi 1.10.0 (@earendil-works/pi-coding-agent) on PATH, or set TANDEM_PI_BINARY.
node research/terminal-pilot/native-pi.cjs --run-loopback-fixture
node research/terminal-pilot/native-pi.cjs --run-loopback-fixture --missing-file-control
```

[Native run evidence](native-pi-evidence.json): real Pi CLI, actual read of one newly created synthetic file, one agent envelope, two native turns, one paired tool window, zero attributed human points and zero official minutes changed. The file marker returned through Pi's read tool, confirming this isn't just an event-stream fixture. The two model requests went to the **scripted localhost** endpoint only; no model credits or user data. The separate [missing-file control](native-pi-negative-evidence.json) exits successfully as an agent run while native tool metadata says the read failed. The timeline makes that difference visible. Neither test establishes actual builders’ behavior or cross-platform rollout.

## Codex prototype: supported protocol shape, native runtime blocked here

Point an app-server client you own at an alternative stdio spawn command for one run:

```sh
node research/terminal-pilot/proxy.cjs --capture-first-thread --out tandem-preview.json
```

For a readable text timeline after the capture, run `node research/terminal-pilot/explain.cjs tandem-preview.json`.

This is a stdio process wrapper for a **client that already speaks the [Codex App Server protocol](https://learn.chatgpt.com/docs/app-server)**. It is not a replacement for the stock interactive TUI and does not automatically capture another program. It forwards the ordinary upstream protocol, observes only the first started thread, then saves the normalized preview exclusively to a new local file on clean exit. It does not overwrite an existing file. Use a private output directory (POSIX permissions 0600 on the new file; OS ACLs apply elsewhere). Ctrl-C while the wrapper is running discards the preview. This does not change the Codex client's own data or model settings.

The preview shows turn envelopes, matched tool-in-flight windows, observed approval waits, and missing or conflicting edges. A tool window is **not CPU time or human attention**. The wrapper intentionally does not read input as human evidence. In the capture library only, a trusted owned interactive terminal UI may explicitly bind an observed consent choice to the exact outstanding request. Automatic resolution, a later background callback, or a stock client event never counts as human action. Native identifiers are aliased; raw strings such as prompts, commands, tool output and paths are excluded from the preview. The proxy passes protocol bytes to the intended client unchanged, which keeps its existing raw-data behavior.

```sh
node --test research/terminal-pilot/test-terminal.cjs \
  research/terminal-pilot/test-proxy.cjs \
  research/terminal-pilot/test-pi.cjs \
  research/terminal-pilot/test-explain.cjs \
  research/terminal-pilot/reviewer-dry-run.test.cjs

# Separate end-to-end test: real Codex process, fictional local Responses stream.
# Calls no remote model and uses a temporary HOME, Codex home, and project.
node research/terminal-pilot/native-smoke.cjs --run-loopback-fixture
```

The bundled Codex 0.172.0-alpha.2 and official standalone 0.179.0 both reached initialization but failed at thread creation in the managed sandbox, before any model request. The Codex path therefore has subprocess/protocol coverage only here; the Pi path above is the native validation. No sandbox settings were weakened. Cross-platform install, native approvals, alternative input and opt-in retention/revocation all still need field testing. Native approvals are tested here only by protocol fixtures, not as a model-backed terminal run.

## Review a fictional claim with no sharing by default

```sh
node research/terminal-pilot/reviewer-dry-run.cjs --demo
```

The builder sees the exact case, revision, intended recipient, expiry and fields. Declining shares nothing. In the local rehearsal, an approved recipient sees only two disputed windows and can record “cannot determine” without changing a minute of official time. Re-previewing can't erase a completed disposition. Revocation stops future reads but does not erase someone else's existing copy. Read the [two-person study guide](REVIEWER_PILOT.md) before inviting a real reviewer or involving any participant data. None has been contacted here. The synthetic numeric IDs used in this exercise are not production identities or permission checks.
