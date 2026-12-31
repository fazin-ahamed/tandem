# Tandem recorder (Rust)

The `tandem` recorder follows your editors and coding agents, keeps a local journal and sends it to the server you pair with.

## Set up

Tandem is a hosted service, so there's no server to run. [The installer](../../packaging/README.md) puts `tandem` on your machine, and `tandem setup` pairs it with the hosted service in your browser. To build from source with Rust 1.90 or later, run these commands from the repository root.

```sh
cargo install --path crates/daemon
tandem setup --dry-run   # shows every file it would change
tandem setup             # sets up and pairs with the hosted service
```

One command does everything: `setup` connects every tool it finds, starts the recorder, and opens your browser so you can approve this computer. Two ways to change the pairing:

```sh
tandem setup --offline      # set up with no pairing, so nothing leaves this computer yet
tandem setup --server URL   # pair with another Tandem server instead
```

Without pairing, nothing leaves your computer. Pairing also sends what was recorded in the last 30 days. `tandem login` pairs later, with the same reach as setup.

A double click, or running `tandem` with no arguments, does the same thing as `tandem setup` on a machine that isn't set up yet, and prints how the recorder is doing on one that is. On Windows it keeps the console window open until you press Enter. Use a command for anything else; `tandem --help` is unchanged.

The device key goes into your system's credential store: Windows Credential Manager, the macOS Keychain, or the Secret Service on Linux (GNOME Keyring, KWallet and other implementations). Without one, as on a headless server, the key stays in the journal's private file. `tandem doctor` says where it is. Keys already in the journal move into the store the next time the recorder starts.

To keep the server from learning where your code lives, add `--no-repo-links` to `tandem setup`. See [repository links](#repository-links).

On a computer with no browser, such as one you reach over SSH, make a pairing code under Settings in the dashboard and run it on that computer:

```sh
tandem pair CODE
```

It pairs with the hosted service, or the server this computer was last paired with. Add `--server URL` for another one.

## Browsers

`setup` writes a native messaging host manifest, `surf.fazin.tandem`, for each of Chrome, Chromium, Edge, Brave and Firefox whose profile folder exists. It names only Tandem's two extensions (Chrome ID `mckigbklgahfapgccbfcojpppngappjd`, Firefox ID `tandem@fazin.surf`). The browser then starts `tandem` itself, and that process answers the extension over stdin and stdout. Nothing listens on a network port for it.

- `tandem setup --only browser` or `--skip browser` picks it like any other tool. `tandem setup --dry-run` lists the browsers it would connect, and `tandem uninstall` removes every manifest it wrote.
- Linux and macOS only. Windows finds hosts through registry keys, which this build doesn't write yet, so setup says so.
- The extension is built separately. Until it is installed, the host is connected but nothing reaches it.

## Which harness a report came from

Grok Build, Devin and fx also run the hooks in Claude Code's settings. The recorder tells them apart (by the variables Grok and Devin set, and by a field fx sends) and records them under their own name. When the tool also has Tandem's own hooks, the copy from Claude Code's settings is dropped, so one prompt is never counted twice. Run `tandem setup` again after updating to add those hooks.

Setup installs the Cline 3 CLI plugin when detected. Roo Code uses the shared VS Code extension. Run `tandem connect NAME` to refresh one connection or `tandem disconnect NAME` to remove it. [Check names, host versions and what each connection measures](../../docs/harness-matrix.md#connecting-local-agents).

See [cloud agents, ACP and MCP](../../docs/cloud-agents.md) for project-specific connections.

Other host requirements vary.

- **Codex**, including Codex inside T3 Code, uses seven activity hooks. The separate T3 Code connection reads completed run metadata from the local v2 database. Interactive setup lists their approval before you confirm. Unattended setup needs `--yes --approve-codex-hooks` to grant trust. Background auto-connect never grants trust. If Codex cannot verify the hooks, approve Tandem in `/hooks`. Restart open sessions and check `tandem doctor`.
- **DeepSeek Harness** uses a local plugin in `$DSH_HOME` (default `~/.dsh`). Setup adds `tandem.mjs` and one entry in `cordis.patch.yml`. Restart the harness to load it. If you installed the older Claude bridge specifically for Tandem, remove that entry first. The plugin observes top-level turn boundaries. Tool sandbox permissions stay unchanged.
- **fx** requires hook approval. Review `fx hook list` and use `fx hook trust` to approve the entries you trust.
- **Grok Build** runs your own hooks only in folders you trust (`/hooks-trust`).
- **Zed Agent** needs a separate `tandem connect zed-agent` to enable local client trace logging. Read the [privacy details](../../PRIVACY.md#local-agent-metadata) first. External agents inside Zed use their own connections.

## Screen lock

On Linux the recorder asks systemd-logind for the session's `LockedHint` every two seconds, over the system bus through `zbus`. A change becomes a `presence.change` record, so locked time is never credited. A lock whose unlock was missed can't outlast your next activity: that activity ends it at its own time. `tandem doctor` says whether the desktop's lock can be read here and whether a lock has been seen. A desktop that never reports a lock stays unconfirmed, and the recorder doesn't call its time covered. macOS and Windows don't detect the lock yet.

## Pairing through the browser

`tandem login` (also run by `setup` unless you pass `--offline`) pairs this computer without copying a code:

1. The recorder listens on `127.0.0.1` on a random port. It makes a random state and a PKCE verifier, keeps the verifier to itself, and sends only the verifier's SHA-256 challenge.
2. It opens `https://the-server/pair?...` in your browser, and prints it if no browser opens.
3. You sign in if you need to, name the device and approve. Approval asks the server for a one-time code bound to that challenge. The page hands the code back to `127.0.0.1` on the port the recorder named.
4. The recorder exchanges the code, with the verifier, for the device key. A code without the matching verifier is refused, and the first wrong answer uses the code up.

A link someone else sends you can't get the device key, because it never holds the verifier. The recorder accepts exactly one callback, the one carrying its own state, from `127.0.0.1` or `localhost` on its own port. Other requests get a 400 and don't end the wait. Then it closes the listener, so a second callback is refused. It waits 10 minutes. A denial, a timeout or a refused callback pairs nothing. `TANDEM_NO_BROWSER=1` stops the recorder from opening a browser, which is how the tests run.

The browser opens with the address as one argument, never through a shell: `xdg-open` on Linux, `open` on macOS, and `rundll32` on Windows.

Setup and `tandem login` remember the server once paired. `tandem login` and `tandem pair` without `--server` use it again, or Tandem's hosted service if this computer has never paired. A build can bake in another default with `TANDEM_DEFAULT_SERVER`; `TANDEM_SERVER` overrides it at run time.

## Commands

| Command | What it does |
| --- | --- |
| `tandem`, with no arguments | Sets this computer up if it isn't yet, otherwise prints how it's doing. A double click runs this |
| `tandem setup [OPTIONS]` | Connects the tools it finds, starts the recorder, and pairs this computer with Tandem's hosted service. `--offline` pairs with nothing, `--server URL` picks another server, `--dry-run` changes nothing |
| `tandem auto-update off` / `on` | Disable or enable signed desktop updates on this computer. Check the setting with `tandem status`. |
| `tandem --version` | The release tag a released build came from, otherwise the crate version |
| `tandem doctor` | Shows what's connected (browsers included), when each tool last reported, where the device key is kept, whether repository links are sent, and whether the screen lock can be read |
| `tandem status` | Today's time on this computer, what's waiting and how old the oldest is, the last successful send and problem, and what the server rejected or the recorder had to drop |
| `tandem sync` | Sends everything waiting now, and says what is still waiting and why |
| `tandem login [--server URL]` | Pairs this computer through your browser. Without `--server`, uses the server it was last paired with, or Tandem's hosted service |
| `tandem pair CODE [--server URL]` | Pairs with a code from Settings → Computers, for a computer with no browser, such as one you reach over SSH. The server is chosen as above |
| `tandem auto-connect on`, `tandem auto-connect off` | Connects tools installed later by themselves, about once an hour, or stops doing so. See [tools installed later](#tools-installed-later) |
| `tandem connect TOOL` | Connects one tool and leaves every other tool and setting alone. The desktop app uses it |
| `tandem disconnect TOOL` | Removes one tool's connection, and keeps Tandem from connecting it by itself again |
| `tandem repo-links on`, `tandem repo-links off` | Sends or stops sending each project's repository link |
| `tandem pause [--for 30m]`, `tandem resume [--add \| --drop]` | Stops and restarts recording. Work seen while paused stays on this computer until you add or drop it |
| `tandem add FOLDER`, `tandem ignore FOLDER` | Adds a project, or forgets one on this computer and never adds it again |
| `tandem windows on`, `tandem windows off` | Counts input only with a terminal, an editor or an agent's app in front, or stops looking |
| `tandem shell zsh`, `bash` or `fish` | Prints a hook that reports the tests, builds and lint checks you run in a terminal. Nothing is installed: add the line at its top to your shell's startup file, and remove it to stop. bash needs 4.4 |
| `tandem idle` | Shows the idle reading for a few seconds, to check it follows your keyboard and mouse |
| `tandem unpair` | Stops sending, and removes the device key from the credential store |
| `tandem uninstall` | Removes what setup added, and the device key. `--purge-data` also deletes the journal |

## Remote terminals and tmux

Install Tandem on the host where the agent runs, under the same Unix account. The terminal on your laptop or phone can be a custom app. SSH and Mosh both carry input to tmux. A recorder installed only on your laptop cannot identify a remote project or see its agent hooks.

1. On the remote host, enter the tmux session you use for work. Run `tandem setup --remote`. Add `--only claude` to limit setup to Claude Code. This also enables timing on an existing remote installation. Upgrading the binary alone leaves existing preferences unchanged.
2. For an unpaired host, create a fresh code in the dashboard under Settings → Computers. Run `tandem pair CODE` on the host, using your code. Self-hosted installations should include `--server URL`. Use `--offline` at setup to work locally.
3. Restart Claude Code so it loads the hooks. Run `tandem doctor` inside the attached pane. Look for `idle check on (tmux)`. Claude's session start and supported prompt hooks can restart the installed recorder after a reboot.

Remote mode turns off desktop idle sampling. On Unix it samples the last client activity time once a second while attached. Only input in the same active pane as a supported prompt can contribute to its composition. Switching panes, losing the client, entering copy mode or missing samples breaks the history when observed. Reattaching starts fresh. Output scrolling by, time spent connected and idle agent execution do not create typing time. A prompt consumes the sampled input so that a second prompt cannot reuse it.

Use a recent tmux (tested with 3.4 and 3.8) with a single interactive client, one server and synchronized panes off. If you use a named socket, run setup inside that server. The hook must inherit `TMUX` and `TMUX_PANE`. Outside tmux or when timing is unavailable, supported hooks still record agent activity. Command-line wrappers that clear the environment, a new attachment, rapid pane switches, pastes and buffered input after a network outage can all reduce timing accuracy. Activity timestamps cannot distinguish every automated input from a human.

To keep the remote hooks and disable tmux sampling, rerun setup with `--remote --no-tmux` and your original tool selection. The recorder does not change tmux configuration or install anything on the connecting client. Other trackers can run separately. Each service uses its own rules and account.

## What's stored and sent

An event carries a time, a type, a project, and a few short labels such as `claude-code`, `edit` or `cargo test`. The server gets each project's folder name. Prompts, replies, commands, file contents, file paths, web addresses and page titles are never written to the journal or sent. Files, tool calls and check targets are told apart by hashes keyed with a secret that stays on your computer. For an agent's final reply, only the number of words is kept.

VS Code interactions include a language label inferred from known extensions. Unknown extensions are omitted. This adds no extra time.

After sending activity, the recorder checks the active tool at most once every five minutes. Codex reports its plan and limits through its app server. Claude Code reports its plan through `claude auth status` and its five-hour or weekly limits through the status line. Setup passes the original input through to an existing status command on Linux and macOS. Existing Windows status commands are left untouched. Uninstall restores the original command. Only the tier, window length, percentage used and reset time sync. The dashboard reads the latest snapshot for 24 hours. Set `TANDEM_NO_LIMITS=1` in the recorder environment to disable this. Prices stay in the browser.

Folder paths are kept in the local journal, in the `projects` table, so activity can be matched to a project.

## Repository links

A project's git remote can identify it across folders, computers and renames. For a remote on GitHub, GitLab, Codeberg or Bitbucket, the recorder sends the plain link, `https://host/owner/repo`, as the project's `repo_url`. It reads the remote straight from git's config files, so no `git` program runs, and it handles worktrees and submodules. It uses `origin`, or the only remote if there's no `origin`.

- A remote on any other host, a local path or a self-hosted server is never sent.
- A username, password or token in a remote is dropped before anything is stored. It never reaches the journal, the logs or the server.
- A folder joins the server project that already has its repository, even if the folder has another name or another project already uses it. Two different repositories never share a project because their folders share a name. Folders without a link on either side still match by name, as before.
- Links are read about once an hour. A remote added or changed later is sent then. The server may refuse a link that its owner set differently, and the recorder then stops trying for that link.
- `tandem setup --no-repo-links`, or `tandem repo-links off` later, sends no links at all. Turning links off leaves any link the server already has in place.

## Tools installed later

Setup asks once whether tools you install later may be connected by themselves. Answer with `--auto-connect` or `--no-auto-connect`. With `--yes` and no answer, it stays off. When it's on, the recorder checks when it starts and about once an hour after that, and connects each supported tool that's now present but not connected. It uses the same code as setup: backups, your JSON keys kept in order, and unreadable files left alone.

- Never connected by themselves: a tool you skipped with `--skip`, left out with `--only`, disconnected, or that setup couldn't connect. Only a tool setup found missing can be connected later.
- Nothing is connected while the recorder is paused, and `tandem uninstall` turns the setting off before it removes anything.
- `tandem status` and `tandem doctor` list each tool connected this way, with when it happened. `tandem disconnect TOOL` undoes one and keeps it from coming back. `tandem auto-connect off` turns the feature off, and `tandem auto-connect on` turns it back on.
- Tools are found by their command on the recorder's PATH, or by their settings folder (such as `~/.codex`). The recorder starts with the PATH it was given at sign-in, so a tool found only on PATH may not be seen until setup runs again.
- A tool that was already open may need a restart before it uses its new connection. The recorder writes what setup would have said to `recorder.log`.

## Offline and retries

Hooks write to the local journal and never wait for the network, so recording works with no daemon and no connection. Events stay in the journal through restarts and reboots until the server has answered for them.

- An event is marked sent only once the server answers for it. Network errors, timeouts, server errors, malformed or truncated answers and partial answers leave events waiting. A rate limit waits as long as `Retry-After` asks, up to 15 minutes. The server counts a repeated event once, so nothing is stored twice.
- Retries after an error back off to at most 5 minutes, so sending resumes within about 5 minutes of the connection returning. Once a batch succeeds, the backlog is sent straight away, 200 events at a time.
- An event the server refuses on its own, for example one dated more than 30 days back, is kept and marked rejected with the server's reason. A batch the server refuses as a whole is split in halves until the event at fault is found, so one bad event never holds up the rest. Nothing is settled as rejected unless the server accepted other events in the same round, in case the fault is the server's.
- Events for a project the server doesn't know yet wait, and the project is created when the connection returns.
- The journal keeps events for 30 days and at most about 100 MB. Under size pressure, events already sent go first. An unsent event is dropped only once it's 30 days old or nothing else fits. Each drop is counted, and a `source.health` gap record says how long the dropped events covered. `tandem status` shows the counts.
- `tandem status` warns when the oldest waiting event is 23 days old, because the server accepts events for 30 days.

## Problem loops

The server groups failed tests, builds and lint checks with later attempts. You can read yours at `/api/v1/problem-loops`; the dashboard doesn't show them. It uses Claude Code, Codex and Cursor shell hooks, VS Code terminals and tasks, and the optional shell hook. For ambiguous exit statuses the recorder can recognize a few aggregate test reports locally. No output is stored or sent. Five seconds of editor typing between runs can count as an attempt. Each failing target has its own [problem loop](../../docs/productive-struggle.md#problem-loops). A VS Code command that finishes after more than 60 seconds without input has an unclear author.

## The idle check

The recorder reads one number: how long since your last keyboard or mouse input. It reads no keys, positions, window titles or processes, keeps the number only in memory and never sends it. `tandem doctor` shows whether it works.

It uses the number five ways:

- A prompt sent after more than 60 seconds without input is treated as sent by software.
- A focused VS Code window counts as you being there only with input in the last 30 seconds. Input is counted at the moment it happened.
- Scrolling in VS Code counts only with input in the last 2 seconds.
- Once a second it notes whether you gave any input and remembers the answer in memory for 15 minutes. It uses that pattern to estimate typing, presence and a coarse duration of varied input before composition. A measured prompt may carry one coverage flag for 15, 30, 60 or 90 seconds. This requires no window permission and cannot identify what you were doing. GNOME on Wayland skips these samples because each query starts a program.
- A WakaTime heartbeat from a moment when nobody had touched the computer for a minute is dropped: a program saved that file.

The server accepts up to 20 seconds of editor typing per interaction and up to 15 minutes of prompt typing (`typed_ms`) or presence (`present_ms`). The recorder also caps prompt typing at 5 seconds plus 2.5 seconds per word. The word count stays on your device. The engine credits at most 10 minutes of typing per prompt.

| Desktop | How it reads | State |
| --- | --- | --- |
| Linux, Wayland (Hyprland, KDE, Sway and others with `ext-idle-notify`) | The compositor's idle notifications | Reading tried on Hyprland; see Known limits |
| Linux, GNOME on Wayland | GNOME over D-Bus, through `gdbus` | Tested with a stand-in only |
| Linux, X11 | The screen saver extension | Untested |
| Windows, macOS | The system's last-input time | Never compiled or run here |

On Wayland, a short idle time is trusted only after the recorder has seen your input return at least once, and never on a compositor with only the older protocol, which reports you as active while an app keeps the screen awake. Without a trusted reading, focus and scrolling earn nothing.

### Checking prompt timing

`tandem doctor` summarizes human prompt submissions in the last seven days on this computer, grouped by integration. The rolling interval can differ from the dashboard's calendar days. A timed prompt can have zero measured typing, for example after a paste. An untimed prompt has no usable timing measurement.

When timing is available, the recorder distinguishes an omitted prompt length, an empty prompt and a length limit that shortened the observed duration. The missing-length count includes its capped subset. Five seconds is the existing ceiling when no words are available. Older records lack this diagnostic, so a five-second observation alone is never labelled as capped. The local journal stores the category with the event and deletes it on the same schedule. The category, text and exact word count are absent from the uploaded prompt event.

### Private continuity checks

Run `tandem continuity` to replay the last seven 24-hour periods on this computer. Set `--days 1` through `--days 30` and optionally `--until` with an RFC 3339 end time including the UTC offset. The command opens the journal read-only. It compares published-policy time with a second replay that removes generic window input. The report shows how much project credit depends on that input and how much of it overlaps intervals crossing a recorded interruption. A different result identifies uncertainty. It cannot prove where work happened. Account totals can also include preserved estimates from the previous policy, linked projects, later uploads and other devices.

Use `tandem handoff --task ID --revision REVISION` to revisit the same file revision after later changes in that checkout. Only retained check reports listing it for that task qualify. No check, decision or time waiting for an agent adds minutes here.

Pi and oh-my-pi need interactive UI input for a prompt. Command-line, RPC and extension input can still start a recorded run. OpenCode and Kilo skip empty or synthetic-only messages and retry missing parent information on the next event. Amp reports top-level runs only. The plugins cannot authenticate human presence. Earlier journal events cannot distinguish every input origin and are left unchanged.

## The window check

Off by default. `tandem windows on` makes input count only with a terminal, an editor or an agent's app in front. The list is in [front.rs](src/front.rs). The recorder sends stretches of input and moments you left or came back, under the source name `presence`, and never an app's name. Both `strict-v2` and `strict-v5` read them; `strict-v1` ignores that source. `tandem idle` shows what it sees. Tried on Hyprland; X11 is untested; GNOME, KDE, Windows and macOS are not supported.

The active window tells Tandem the app type, but cannot identify the project. For each stretch the recorder looks back four hours for your most recent human prompt. It marks that project as inferred, splits the stretch when you prompt in another project, and skips input without a recent prompt. Under `strict-v5`, the next action on the same device within five minutes can move the input to its project. Otherwise the original estimate can be wrong if you switched projects. Presence alone earns no time.

## Prompt and patch labels

Off by default. `tandem features on` prints every field a record can hold, then has the recorder turn each prompt and patch into one record of fixed labels and numbers; the text is dropped in the same call. Records are sent like other events and feed only the experimental estimate. `tandem features off` stops it, `tandem features status` shows it. See [PRIVACY.md](../../PRIVACY.md#prompt-and-patch-labels-off-by-default).

## What counts and what doesn't

The recorder sends facts, and the server's engine decides the credit. The rules below are the ones the recorder applies before it records anything. A source that doesn't count is recorded as nothing at all, so it can't be credited later.

| Source | What counts | What doesn't count |
| --- | --- | --- |
| Your prompt, Claude Code (and Codex, Cursor, GitHub Copilot, Gemini CLI, Qoder, Kimi Code, Grok Build, Devin, Antigravity, fx, Snowflake Cortex Code, pi, oh-my-pi, opencode) | Measured typing up to submission under `strict-v5` | Prompts the harness sends on its own (task notifications, loops, scheduled runs) and any prompt sent when the desktop shows no input. A prompt repeated word for word a third time in one session counts only when the desktop shows input in the last minute; otherwise it is kept with no author and adds no time |
| Agent runs and tool calls (Claude Code) | The agent's runtime, recorded as agent time. Test, build and lint results | Unattended agent time earns nothing in `strict-v5`. The private `delegated-v5` estimate requires both measured direction and a supported return |
| Approvals (Claude Code) | A permission prompt that you decided (permission mode `default` or `acceptEdits`), followed by its tool running, with the desktop showing input after the prompt. The approval is placed at that last input | Tools a rule or a mode allowed, classifier or policy decisions (`auto`, `bypassPermissions`, `dontAsk`, `plan`), any prompt whose mode is missing, rejections (the hooks don't say they were yours), and approvals with no input seen |
| Interruptions (Claude Code) | An aborted tool, when the desktop showed input within the last 5 seconds. The interruption is placed at that input | An abort with no recent input |
| VS Code and forks, through the Tandem extension | Your selections, typed edits and scrolling, when the desktop shows input at that moment. Focus with input in the last 30 seconds shows you were there | Focus alone, scrolling with no input, and an editor left open |
| Other editors, through WakaTime plugins | Heartbeats, as an estimate the server labels as legacy | Anything it can't say was typed by you |
| Localhost preview in a browser (`surf.fazin.tandem`) | A slice of up to 15 seconds in which the tab saw input and the desktop saw real input too. The slice is credited to the project whose process serves the port, when exactly one project does | A preview left open with no recent input, a port with no listener, a listener outside any project, a port served by two projects, the recorder's own port, a paused recorder, and any project you ignored or whose folder is excluded. No URL, title or host is ever sent |
| Documentation in a browser | A slice with input in which exactly one project had your own editor or typed-prompt activity in the last 5 minutes. Credited as research, never linked to a task | Research with no project activity nearby, research while two projects were active, and any site's address or title (never read) |
| AI chat in a browser | The same rule as documentation. The engine labels it as ordinary project work (`HUMAN_ACTIVITY`), not as research | The same as documentation |
| Screen lock (Linux, systemd-logind) | Nothing is credited for a lock. Time from the lock until the unlock is removed from your time | Anything while locked. A session that can't be read, or never shows a lock, is not called covered: `tandem doctor` and a `source.health` record say so |
| Sleep, pause and idle | Sleep and pause remove time. Idle time is never time by itself | A reading that doesn't prove input |

Folder paths stay in the local journal. Prompts, replies, commands, file contents, URLs, titles and window names are never stored or sent. The browser host reads one port number and two durations, nothing else.

## Known limits

- **Short waits can still count.** Typed prompts, previews and research slices bridge to the same project's next observation across up to 120 seconds, so some waiting for an agent can count as your time. Approvals, rejections and interruptions never fill that gap: each counts for its own moment only.
- **Approvals rest on the hooks reference, read in parts.** `PermissionRequest` carries `tool_name` and `tool_input` but no `tool_use_id`, so a prompt is matched to its tool by name and input. The field list gives `permission_mode`, and a prompt without it records nothing. Rejections have no hook signal, so none are recorded. No real Claude Code session has been run through this path.
- **Browser testing doesn't unlock delegated time yet.** A preview counts as your own time, but nothing strong links a tab to one task, so it can't be the check that a delegated run needs.
- **Browser host, tested in Chromium only.** The extension and this host were run together in a throwaway Chromium, with the desktop's idle time stood in. Edge, Brave and Firefox haven't run, and their manifest folders follow the browsers' usual locations. Firefox's argument order (manifest path, then ID) comes from its documentation.
- **macOS preview attribution is untested.** It asks `lsof` with fixed arguments. Nothing was run on macOS.
- **Screen lock on Linux only.** It needs a session that systemd-logind knows about. A remote session or a desktop that never reports `LockedHint` is reported as unconfirmed.

- **Automated prompts.** Besides the idle check, the recorder skips the harnesses' marked messages and anything sent word for word a third time in one session. A script that changes its wording and runs while you use the computer would still be counted as you. So would any such script without a working idle check, for example with `--remote` or with the daemon stopped.
- **The idle check on real hardware.** On Hyprland the reading connected and counted up while there was no input. The reset when input returns hasn't been watched on a real desktop: run `tandem idle`, wait a few seconds, then move the mouse.
- **Tested with simulated input.** The tests replay hook, editor and WakaTime requests. It hasn't run against live Claude Code, VS Code or `wakatime-cli`.
- **Linux only so far.** Windows and macOS code is there and CI is set up to build it, but it has never run.
- **Credential store on real desktops.** The Secret Service path has been run against an unreachable bus only, where it fails at once and the key stays in the journal. It hasn't stored a key on a real desktop, and the Windows and macOS stores have never run.
- **Repository links need the server's route.** `PUT /api/v1/projects/{id}/repo` is answered by the server only once it's deployed. Until then the recorder sees a 404 or 405 and tries again hourly, without an error.
- **A project deleted on the server.** Its waiting events go to a new project. A copy the server already stored under the old project reaches the server as a second copy with the same event ID, which it reports as a conflict, and is kept marked rejected.
- **Browser pairing needs the browser on this computer.** Its address is `127.0.0.1` here, so a browser on another machine can't reach it. On a computer you reach over SSH, the recorder says so, and `tandem pair CODE` is the way to pair.
- **Re-pairing leaves the old device on the server.** `tandem login` or `tandem pair` makes a new device key and replaces the local one. The earlier device stays registered until you remove it under Settings.
- **Browser pairing has run on Linux only with a fake browser opener.** The tests drive the same API calls the page makes, and a real browser on a desktop hasn't been tried. The Windows and macOS openers have never run.

## Automatic updates

If you installed beta.11 or earlier, quit the tray and [run setup once more](https://tandem.fazin.surf/setup) on each computer. Existing pairings and queued events stay on the computer.

From beta.12, the installed recorder checks tandem.fazin.surf daily when paired to hosted Tandem. It downloads newer signed v3 releases from GitHub and checks the archive and version before replacing the installed recorder and tray. The recorder restarts automatically. A running tray uses its new version when reopened. Downloaded archives, installer copies and standalone apps outside the setup folder stay unchanged.

Beta.19 can refresh already-connected, unchanged managed Pi, oh-my-pi, OpenCode, Kilo and Amp plugins and the managed VS Code extension at version 0.7.0. Restart the editor or agent to load the new version. Private Checks stays off unless you enable it. An older or customized integration can be refreshed selectively with `tandem setup --only TOOL` after reviewing your changes.

Run `tandem auto-update off` to opt out. Self-hosted users can opt in with `tandem auto-update on`. Unpaired recorders and development builds skip these requests. Update checks send no pairing credentials or activity data. Failed checks retry after an hour.
