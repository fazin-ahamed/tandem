# Tandem recorder (Rust)

The recorder for the [v3 server](../../docs/v3-build.md). It's one program, `tandem`, that follows your editors and coding agents, keeps a local journal and sends it to the server you pair with.

The live product still uses the [Python recorder](../../poc/README.md). Don't run both: this one's `setup` replaces the other's hooks and sign-in entry. Run the Python recorder's `uninstall` first.

## Set up

It isn't packaged yet, so build it with Rust 1.90 or later:

```sh
cargo install --path crates/daemon
tandem setup --dry-run   # shows every file it would change
tandem setup
```

To send your time to a server, get a pairing code under Settings in its dashboard:

```sh
tandem pair CODE --server https://your-tandem-server
```

Without pairing, nothing leaves your computer. Pairing also sends what was recorded in the last 30 days.

## Commands

| Command | What it does |
| --- | --- |
| `tandem doctor` | Shows what's connected and when each tool last reported |
| `tandem status` | Today's time on this computer, and what's waiting to be sent |
| `tandem sync` | Sends everything waiting now |
| `tandem pause`, `tandem resume` | Stops and restarts recording |
| `tandem add FOLDER`, `tandem ignore FOLDER` | Adds a project, or forgets one on this computer and never adds it again |
| `tandem idle` | Shows the idle reading for a few seconds, to check it follows your keyboard and mouse |
| `tandem unpair` | Stops sending |
| `tandem uninstall` | Removes what setup added. `--purge-data` also deletes the journal |

If you work on a machine from another one, over SSH or a remote desktop, run `tandem setup --remote`. That machine's own keyboard and mouse say nothing about you, so the idle check is turned off.

## What's stored and sent

An event carries a time, a type, a project, and a few short labels such as `claude-code`, `edit` or `cargo test`. The server gets each project's folder name. Prompts, replies, commands, file contents and file paths are never written to the journal or sent. Files, tool calls and check targets are told apart by hashes keyed with a secret that stays on your computer. For an agent's final reply, only the number of words is kept.

Folder paths are kept in the local journal, in the `projects` table, so activity can be matched to a project.

## Problem loops

Test, build and lint results become the dashboard's "Problems you worked through". They come from Claude Code's shell commands and from VS Code terminals and tasks. A VS Code command that finishes after more than 60 seconds without input is marked as unclear who ran it. See [the rules](../../docs/productive-struggle.md#problem-loops); they're unchanged.

## The idle check

The recorder reads one number: how long since your last keyboard or mouse input. It reads no keys, positions, window titles or processes, keeps the number only in memory and never sends it. `tandem doctor` shows whether it works.

It uses the number three ways:

- A prompt sent after more than 60 seconds without input is treated as sent by software.
- A focused VS Code window counts as you being there only with input in the last 30 seconds. Input is counted at the moment it happened.
- Scrolling in VS Code counts only with input in the last 2 seconds.

| Desktop | How it reads | State |
| --- | --- | --- |
| Linux, Wayland (Hyprland, KDE, Sway and others with `ext-idle-notify`) | The compositor's idle notifications | Reading tried on Hyprland; see Known limits |
| Linux, GNOME on Wayland | GNOME over D-Bus, through `gdbus` | Tested with a stand-in only |
| Linux, X11 | The screen saver extension | Untested |
| Windows, macOS | The system's last-input time | Never compiled or run here |

On Wayland, a short idle time is trusted only after the recorder has seen your input return at least once, and never on a compositor with only the older protocol, which reports you as active while an app keeps the screen awake. Without a trusted reading, focus and scrolling earn nothing.

## What each source reports

| Source | Your prompts | Agent runs | Tool calls and file changes |
| --- | --- | --- | --- |
| Claude Code | Yes | Yes | Yes, including test, build and lint results |
| Codex, Cursor agent, Gemini CLI, Copilot CLI, Hermes, pi, oh-my-pi, opencode | Yes | Yes | No |
| Droid, Qwen Code, Kilo, Amp (untested) | Yes | Yes | No |
| VS Code and its forks, through the Tandem extension | Your selections, typed edits and check results | | |
| Other editors, through WakaTime plugins | Heartbeats | | |

Under the proposed delegated-time rules, a run counts only if it shows progress and you then evaluate it. In practice that means:

- Only Claude Code runs can qualify today, because it's the only source that reports progress.
- The recorder links your review to a run in two ways. You open or edit a file the agent changed in VS Code, or you read its reply with the project's VS Code window focused and then act. It never links by timing alone.
- If you only use a terminal, delegated time stays pending. Your own time still counts.

These rules are a proposal. The published `strict-v1` figure counts only your own time, whichever tools you use.

## Known limits

- **Automated prompts.** Besides the idle check, the recorder skips the harnesses' marked messages and anything sent word for word a third time in one session. A script that changes its wording and runs while you use the computer would still be counted as you. So would any such script without a working idle check, for example with `--remote` or with the daemon stopped.
- **The idle check on real hardware.** On Hyprland the reading connected and counted up while there was no input. The reset when input returns hasn't been watched on a real desktop: run `tandem idle`, wait a few seconds, then move the mouse.
- **Tested with simulated input.** The tests replay hook, editor and WakaTime requests. It hasn't run against live Claude Code, VS Code or `wakatime-cli`.
- **Linux only so far.** Windows and macOS code is there and CI is set up to build it, but it has never run.
