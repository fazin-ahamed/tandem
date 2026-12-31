# Privacy in Tandem

Tandem counts how much time you spend building on each project. This page says what it collects, what leaves your computer, what it keeps and for how long, who can see it, and how to turn things off.

> **Status.** Tandem is in beta. This page describes the code in this checkout. The hosted service may run an earlier release.

## The short version

- Most of what Tandem sees stays on your computer. The server gets small records: when something happened, which project (by folder name), what kind of work it was, and counts.
- Tandem does not keep your code, file contents, prompts, AI replies, terminal commands, keystrokes, window titles, or web addresses and page titles.
- Full file paths are not kept on the server. One exception is a WakaTime plugin set up from the dashboard. Its path reaches the server, then gets thrown away. See [WakaTime plugins](#wakatime-plugins).
- Some features are on by default. Each one is listed below with the command or screen that turns it off.
- On the hosted service, anyone with a Hack Club account can create an account. A server can also be run with sign-in codes only, and Hack Club sign-in is off unless its operator turns it on.

## Where the data comes from

### Agent tools

`tandem setup` lists detected [agent connections](docs/harness-matrix.md#connecting-local-agents). Use `tandem setup --dry-run` to preview, `--skip NAME` to omit a connection or `tandem disconnect NAME` to remove it. The fields available depend on the host.

- That a run started and ended, the tool's name, and the model name if the tool reports one.
- The category of each tool use (edit, read, search, shell, test, build, web, subagent or other), whether it worked, and a keyed hash of its arguments. The hash is made on your computer, so the server cannot read the arguments from it.
- That you sent a prompt. The prompt text is read in memory and dropped. A keyed hash of it stays on your computer for one day, so repeated prompts can be counted.
- If you turn it on, labels read from your prompts and patches. See [Prompt and patch labels](#prompt-and-patch-labels-off-by-default).
- How many words the reply had. Never the words.
- With Claude Code: how many lines an agent's edit added and removed, and how many model tokens the run used. The tokens are summed on your computer from the part of Claude Code's transcript written during the run; only the two totals are sent. Neither figure earns time.
- When a run waits for your approval.
- For test, build and lint commands: the tool name (such as `cargo test`) and pass or fail. Never the command text.

Session and task IDs are hashed on your computer before anything is saved.

### Local agent metadata

Setup can enable four read-only connections for detected agents. Background discovery never turns them on. T3 Code uses run ID, provider, start and end times, status, workspace and worktree from the local v2 database. It does not query messages. This is independent of the optional T3 Desktop trial. Warp uses exchange ID, working directory, query timestamp and status. Freebuff opens recently updated local chat and run-state files, which can contain conversations and code. Its parser skips content and uses message types, IDs, completion or error state, project directory and last activity. Freebuff Desktop is a separate connection. It reads project and thread metadata from the desktop v2 SQLite databases, including checkout paths, turn timestamps, execution type and completion state. It never queries messages or credentials. Use `tandem disconnect freebuff-desktop` to stop it. Only fresh machine observations in tracked projects enter the journal. Use `tandem disconnect t3code`, `tandem disconnect warp` or `tandem disconnect freebuff` to stop them.

`tandem connect zed-agent` explicitly enables Zed's **client trace logging**. This can put unrelated diagnostic information in Zed's local log. Tandem scans its recent tail for native agent event times and session IDs and matches them to a single workspace in Zed's thread database. `tandem disconnect zed-agent` removes the trace setting if Tandem added it and it is unchanged. Existing Zed logs remain on disk.

Roo Code task IDs and workspace paths pass through the authenticated local editor connection. Use `tandem disconnect roo` to stop recording Roo tasks while keeping the editor extension. Cline 3 CLI, Capy devices and Pi Durable report through local plugins. These connections do not report prompt text or grant human time.

`tandem aider --` assigns its child a private temporary analytics log. Aider can write diagnostic data including errors to it. Tandem uses event names and timestamps in the launch checkout, deletes the file on normal exit and leaves Aider's remote analytics preference unchanged. A crash can leave the temporary file behind.

### Optional cloud, ACP and MCP connections

[Cloud connections](docs/cloud-agents.md) use a separate key for one owner, project and provider. Cloud jobs send agent timing, random run IDs, status and coarse tool outcomes directly to Tandem. They cannot submit human time. Anyone with access to the job environment could submit machine activity using its secret. Only enable this in an environment dedicated to you. Pausing the local recorder does not stop cloud reporting. Revoke the key in Settings → Computers to stop it.

Command hooks read the host event in memory. They keep a temporary record of the random ID, provider, times and tool categories and outcomes under a hashed identifier in the remote environment. A crash can leave that record until the environment cleans up. The managed Codex hook service receives the checkout path, session and turn IDs and tool metadata to match events. Those identifiers and paths stay out of the report to Tandem. Configure the proxy to discard request logs.

The local ACP and MCP relays pass the original protocol stream between client and server. They retain request and session matching information in memory. The journal receives machine intervals with fresh IDs. Tool arguments, results and chat text are excluded. Capy keeps a random ID and time in its cloud plugin data directory under a hash of the project and thread until stop. A missed stop can leave this record behind.

### Prompt and patch labels (off by default)

`tandem features on` makes the recorder read the prompt and patch text your tools already hand it and turn each into one record of labels and numbers. The text is read in that process and dropped. It is never written to disk by this feature, logged or sent.

A record holds labels from fixed lists, for example what kind of request it was (plan, debug, test and so on), how many constraints it named, whether it referred to a failure or gave a reason, whether it repeated an earlier request, which kinds of file a patch changed and its size as a range. It also holds IDs Tandem already made. `tandem features on` prints every field before it switches anything.

- **Sent:** the records are sent to the server like other events, and kept and deleted like other events.
- **Used for:** only the experimental estimate that you alone can see. It does not change your counted time.
- **Turn off:** `tandem features off` stops new records at once. Records already sent stay until they age out, or you delete your account.
- **Research:** turning this on does not let anyone use your records to train a model. Shared learning requires a separate choice in Settings.

`tandem features status` shows whether it is on and when you agreed.

### VS Code and the editors that use the Tandem extension

The extension is for VS Code (and VS Code Insiders), VSCodium, Cursor's editor, Windsurf, Antigravity, Trae, Kiro and Positron. It only talks to the recorder on your own computer. The recorder decides what, if anything, goes to the server.

- **Focus (on by default).** Every 10 seconds, while the VS Code window is focused on a file inside a tracked project, Tandem samples which project file is in focus. Focus alone does not establish that someone is present. The file path goes to your recorder, not the server.
- **Editor interaction (on by default).** Tandem reports keyboard- or mouse-driven selection changes in a focused project editor as timing signals. Each says whether it came from the mouse, so clicking isn't taken for typing. It does not record what you typed or infer authorship of a document change from these signals.
- **Terminal results (on by default).** Pass or fail for recognised test, build and lint commands. Turn it off with the setting **Tandem: Check Results** (`tandem.checkResults`).
- **Reading time and task results (off by default).** Scrolling and build or test task results. Turn it on with **Tandem: Project Signals** (`tandem.projectSignals`).

### WakaTime plugins

There are two ways to connect a WakaTime plugin, and they behave differently:

1. **Through `tandem setup` (the default path).** The plugin reports to your own computer, at 127.0.0.1. File paths stay there.
2. **Through the dashboard** (Settings → Computers, "Use a WakaTime editor plugin", "Create key"). The plugin reports straight to the server. Each heartbeat carries the file path. The server reads the request, throws the path away, and never stores it. Until then the path does travel to the server over the connection. What is kept: the last part of the project folder name, the language, the time, whether it was a write, the editor name and the category.

### Browser extension

- **Localhost pages** (`localhost`, `127.0.0.1` and `[::1]`) count by default. The only thing sent to your computer is the port number. The recorder matches the port to a project folder on your computer. The server then sees preview time for that project.
- **Docs and AI chat sites** are off until you turn each one on in the popup. The sites are MDN, docs.rs, the Rust std docs, Python docs, Node.js docs, Svelte, React, DevDocs, Stack Overflow, GitHub Docs, Claude, ChatGPT and Gemini. When a site is on, Tandem sends only a category (docs or AI chat) and a time. Never the address, the title or the page.
- The standard probe notes recent interactions without reading text or recording which keys you pressed.
- **Local tool diagnostics** require a separate opt-in with `tandem recovery --enable --machine`. Pi and OpenCode plugins send bounded outcome, tool-category and reported token counters to the local recorder. The run status can accompany the ordinary uploaded run end. Tool and token counters from this diagnostic stay local. Only the opt-in keeps daily totals, for up to 30 days with normal pruning. Revoking recovery deletes them. Tool calls, arguments and outputs are excluded from this summary.
- **Private recovery** is optional. Running `tandem recovery --enable` starts local daily counts of prompt hook outcomes and Playwright summaries. These counts can distinguish an unrecognized folder from missing input timing and a complete test report from an inconclusive one. The trial stores no test names, command lines or output. Starting the trial in the extension on a local T3 web tab also lets the extension identify the composer, reply or diff by its interface markers. It sends the recorder the surface category, start time, a short-lived binding and aggregate elapsed and estimated active durations. It never sends the address, thread or message IDs, text, titles, key values, screenshots or audio. The trial does not upload these records or change official hours. The recorder prunes them with its 30-day journal. Run `tandem recovery --disable` to stop the trial and delete its records. [Details](docs/recovery.md)
- In Chrome, Chromium, Edge and Brave it never runs in private windows. The Firefox build does not set that rule.
- **Pause in this browser** stops it sending anything.

### Local delivery records

Ignoring a project clears its pending and paused events. At upgrade, events with a missing project mapping move into local quarantine for up to 30 days. They never upload from quarantine. The recorder keeps keyed delivery receipts for compatible adapters to prevent duplicate effects. A local hook failure marker contains no input text. Run `tandem doctor` to check for delivery issues.

### Optional T3 Desktop trial

Use `tandem recovery --desktop` to allow the private trial and foreground input estimates on supported Wayland desktops. This checks which application has focus by matching the exact T3 app ID. Screen contents, window titles, key values and pointer coordinates are never used. Short, irregular groups of input produce unassigned local estimates. The optional custom frontend can report the same interaction categories as the web trial on this machine, across the conversations you use there. No browser extension is needed. The browser pause switch applies only to the browser. Pause the recorder to suspend desktop estimates, or use `tandem recovery --disable` to revoke both trials and delete private records. [Setup, limits and removal](docs/recovery.md)

There is a separate opt-in for task matching with `tandem recovery --desktop --scope`. The custom frontend can then send the selected thread ID, a random selection ID and an observed submission time to the local recorder. It looks up the workspace and worktree in local T3 metadata, without reading messages. Only keyed identifiers and times are kept with the private estimate. The recorder can count transitions from review to drafting and returns to the same pane. It uses the intervals already on this device, with no extra time for the gap. These rows stay on this computer for up to 30 days and are erased by `tandem recovery --disable`.

### Idle check

Tandem reads only how many seconds it has been since your last keyboard or mouse input. It does not read which keys, and it does not read where the mouse is. The number stays in memory. It tells Tandem whether you were there. `tandem setup --remote` turns off desktop idle checks.

On Unix, new remote setups use tmux client activity timestamps for prompt timing. The recorder queries the tmux server for identifiers, mode flags and the last activity time for attached clients. It matches a prompt to the active pane using local numeric identifiers. These identifiers and per-second observations stay in memory. No terminal contents, session names, socket paths or keystrokes are requested from tmux. The same aggregate durations described below can accompany a prompt. To disable this signal use `tandem setup --remote --no-tmux`. Existing remote installs keep sampling off until you rerun remote setup.

The recorder looks once a second and remembers, in memory only, which of the last 15 minutes' seconds had input. A measured prompt reports how long there had been steady input, which is usually you typing it but can be a busy mouse in any app, and how long you had been at the computer. An editor interaction from the keyboard carries how long you had been typing, up to 20 seconds. A minute without input ends the current presence estimate. Continuous input for two minutes can indicate a held key. It suppresses inferred typing until the hold leaves the 15-minute memory. An editor interaction during a hold says so. A measured prompt may also report one rounded duration of varied input immediately before composition (15, 30, 60 or 90 seconds). The server uses it to estimate review on a matching task. That input may come from any app. The seconds themselves are never stored or sent. Window checks stay optional.

### Shell hook (only if you add it)

`tandem shell` prints a hook for bash, zsh or fish. With it in your startup file, each command you run is handed to a short-lived Tandem process on your computer when it finishes. Unless it is a test, build or lint command from Tandem's list, it is dropped there.

- **Sent:** the tool's name, a keyed hash that tells targets apart, pass, fail or ran, the project and the time. Never the command or its output.

### Window check (off by default)

`tandem windows on` lets the recorder also look at which app is in front, so input in a browser, a chat or a game isn't taken for work. The app's name is compared on your computer with a list of terminals, editors and agent apps, and dropped. On Wayland the desktop reports every open window, so the names of all their apps stay in memory while the check is on. Titles arrive with them and are never looked at or kept.

- The recorder sends input intervals, when you left or came back, and an inferred project ID. The app name stays on your device.
- To **estimate the project**, the recorder uses the last prompt you sent within the previous four hours. Without a recent prompt it skips the report. The server can reassign input to the project of your next action within five minutes. Switching projects in a terminal can still put time on the wrong project.
- **Works on:** Linux, on X11 and on Wayland desktops that say which window is in front, such as Hyprland, Sway and niri. Not on GNOME, Windows or macOS yet.
- **Turn off:** `tandem windows off`.

### Screen lock

On Linux with systemd, the recorder asks the system whether your session is locked and records lock and unlock as presence changes. On macOS it asks the current graphical session. On Windows 10 and 11 it checks the current session’s lock flags. Run `tandem doctor` to see whether a lock has actually been observed. An unavailable check cannot establish presence.

### Git repository links (on by default)

The recorder reads the git remote of a project folder from git's config files. It does not run git. If the remote is on `github.com`, `gitlab.com`, `codeberg.org` or `bitbucket.org`, Tandem sends a plain `https://` link to the repository. The username, password and token are removed first. Remotes on any other host are never sent.

Tandem does not check whether a repository is private. A private GitHub repository's link is sent too.

Turn it off with `tandem repo-links off`, or set up with `tandem setup --no-repo-links`.

### Projects (folder names)

A project is a folder. The server gets the folder name, not the full path. A folder becomes a project in one of three ways:

- **You add it:** `tandem add <folder>`.
- **Tandem finds it:** a git checkout under your home folder that is not inside a hidden folder, when a tool or editor works in it. This is on by default. `tandem setup --no-auto-projects` turns it off, so only folders you add get recorded.
- **You ignore it:** `tandem ignore <folder>` forgets the folder, deletes what was recorded there on your computer, and stops it coming back.

### Hack Club sign-in (optional)

If the server has Hack Club sign-in turned on, you can link your Hack Club account from Settings. Tandem requests `openid` for your account ID, `verification_status` for verification and eligibility, and `profile` and `slack_id` so you are shown by a name you recognise.

Tandem keeps only:

- your Hack Club account ID and the issuer it came from,
- your verification status and eligibility flag,
- when you linked the account and when it was last checked,
- a one-way digest of your Slack ID, to find your own rows in Hack Club's list of approved projects.

The name Tandem shows for you is your Slack display name, or your first name if there is no Slack name, with its spacing and capitals, and without anything after a bracket or bar (so pronouns are left out). It is read again each time you sign in with Hack Club, so a change of name in Slack shows up at your next sign-in; if Slack has nothing, the name already shown stays. Your handle, the short lowercase name used in links, is made from the same name when you first sign up. To read the Slack name, the server sends your Slack ID to [Cachet](https://cachet.dunkirk.sh), a Slack profile cache run by a Hack Club member. A handle that looks like `builder-1a2b3c4d` is replaced the same way at your next sign-in. Change your handle in **Settings** at any time; it is only shown to others if you make your profile or leaderboard entry public.

Hack Club also sends your full name with the `profile` permission. Tandem keeps the name it shows for you and your handle, but not your full name, email address, Slack ID or any token. The sign-in token is checked and then thrown away. Disconnect in **Settings, Profile, Disconnect Hack Club**.

### Sending a project to a program

Three things are checked after you send a project, so that reviewers can ask you about them:

- **Your activity times.** Only when things were recorded, for that project and period. The check looks for days that repeat each other, beats no hand keeps, and records that arrived long after they happened. It reads no prompts, files or code, because Tandem never has them.
- **Your public GitHub repository.** The server asks GitHub for its commit dates, when they reached GitHub, how much code was added and the fingerprints Git gives each file. It downloads no code, and does not keep commit messages, names or email addresses. GitHub learns which repository was looked at, but not who you are or why.
- **Hack Club's public list of approved projects.** The server keeps its own copy of the parts it needs: program, date, hours, repository, demo and GitHub name, with Slack IDs as one-way digests. The whole list is read every few hours, so Hack Club learns nothing about you from it.

What is kept is a short list of findings, the number of commits by day, and one-way numbers for short runs of pauses and for source files. Those numbers can show that two projects share the same work. Your activity and code can't be read back from them. A finding never changes your hours and never decides anything: a person does. Whatever they ask or take off, you see it with the reason.

### Dashboard

The dashboard writes one thing to your browser's storage: while **Add this computer** is open, the IDs of the computers you already had, kept in that tab only so a reload doesn't lose track of the new one. It is removed once the new computer reports. Your login is an HTTP-only cookie that the page cannot read.

## What leaves your computer

Only event records. Each record holds:

- random IDs: an event ID, a device ID, a boot ID, and session IDs that were hashed on your computer first,
- when it happened, and whether a person or an agent did it (a guess, with the reason shown),
- the project it belongs to, by its server ID,
- an event type, such as "agent run started", "focus sample" or "test passed",
- a small payload made of category names, pass or fail, counts, and hashes.

The recorder also sends your project names and repo links, the device name you gave it, its platform (for example `linux-x86_64`), and the device key that proves the computer is yours.

## Shared learning (optional, off by default)

Joining under **Settings → Learning** lets the server use interaction counts and timing from activity synced after you join. The activity forecast uses up to seven days of recent records. The server keeps enrollment, the current shared weights and aggregate evaluation results. It does not upload local training answers, transcripts or local model weights.

Time feedback is an additional choice. Each answer stores your account ID, the ten-minute window, the time model release, its estimate and adjustable time, and the minutes you reported. The retention worker deletes reviews older than 30 days. Members see aggregate errors. Your answers are included in your account export.

Leaving deletes your time reviews and their error scores. Estimates use only remaining scored reviews. The forecast combines four independently trained networks. Leaving clears the network that used your training or validation windows. Test windows affect only reported scores. When an included member leaves, forecast scores disappear for everyone until the next eligible evaluation. Leaving does not delete regular activity records. Neither experiment changes official hours or rankings. See [how learning works](docs/continual-learning.md).

## Research help (optional, off by default)

You can say what you would count in made-up development situations. Nothing from your own work is read for this. It is never turned on for you, and it never changes your hours or any reward.

For each example you answer, four fields are sent: `scenario_id`, `scenario_version`, `response` (one of six fixed choices) and `schema_version`. Any other field refuses the request. There is no free text.

What the server keeps:

- your choice, and which examples you have answered (so you are not asked twice, and one account cannot answer the same one repeatedly), linked to your account and removed with it,
- the answers, with the date they arrived and **no** account, device, clock time or ordered ID, for 365 days.

Limits worth knowing before you agree:

- Because an answer carries no account, it cannot be found again, so stopping or deleting your account does not remove answers already sent.
- Not linked is not the same as anonymous. Whoever can read the whole database could guess who sent an answer, from the order rows were written, when few people are taking part.
- Counts are only read out for an example once at least 10 answers exist for it.
- Tandem does **not** collect statistics worked out from your real activity. There is no route that would accept them. If that is ever proposed, it needs its own agreement and its own privacy review first.

## What never leaves your computer

These are never read, or never sent, by the code in this version:

- file contents, prompts, AI replies, and the text of terminal commands,
- tool arguments (only a hash, which the server cannot reverse),
- which keys you press, where the mouse is, and typing speed,
- window titles, lists of running apps, and the name of the app in front,
- web addresses and page titles,
- the clipboard, screenshots, camera, microphone and location,
- your email address. The server does not store one.

The one exception is the WakaTime path described above, where a file path reaches the server and is dropped on arrival.

## What stays in the local journal

The journal is one SQLite file called `recorder.sqlite3`. Its default place is:

- Linux: `~/.local/share/tandem/state/` (or `$XDG_DATA_HOME/tandem/state/` if that is set)
- macOS: `~/Library/Application Support/Tandem/state/`
- Windows: `%LOCALAPPDATA%\Tandem\state\`

The environment variable `TANDEM_HOME` can point it somewhere else. On Linux and macOS the folder is made private to your user (mode 0700) and the file too (mode 0600).

Inside the journal:

- The events waiting to be sent, and the ones already sent.
- **Your full folder paths**, in plain text, in the `projects` table. This is the only place full paths are kept.
- Repo links and folder names.
- Hashes, keyed with a random secret made on this computer: session IDs, task IDs, prompt repeat counts and file identities.
- The device key, if this computer has no system keyring. When a keyring exists (Windows Credential Manager, the macOS Keychain or the Linux Secret Service), the key goes there instead.
- The random secret used for those hashes, and the server address you paired with.

Tandem does not encrypt the journal itself. Anything that runs as your user can read it, and so can anyone with your unlocked computer. Deleted rows are overwritten, because `secure_delete` is on.

Before pairing with queued events, choose `--history keep-local` to exclude them permanently from upload or `--history send` to share the pending queue with the account you select. This applies to both `tandem login` and `tandem pair`. Decide whether to add or discard paused work before pairing. Already acknowledged events stay out of the queue.

The recorder prunes regular and paused event bodies separately at 30 days or 100 MiB per queue. Acknowledged and local-only events go before pending events under size pressure. Local status reports the number of held events removed. Database indexes, quarantine and transaction logs use additional space. Folder paths are kept until you ignore the folder. Prompt repeat hashes last one day. File identity hashes last two days. Run state lasts one day after it was last seen.

## How long things are kept

These are the periods the code applies today. The periods are enforced by the server's hourly retention job, by one-time codes expiring, or by the deletion you trigger.

| What | How long | Notes |
|---|---|---|
| Minimized events on the server | About 33 to 34 days, then deleted | 30 days of backfill, plus a day of margin and two days of look-back for the engine. The credit they produced is kept (next row). |
| Counted time per project and day | While your account exists | Older versions of the ledger are removed unless a saved measurement points to them. |
| Saved measurements (figures an app saved) | 90 days | Then removed. |
| Access log (which app read what) | 90 days | Included in your data export. |
| Time feedback | 30 days from the window | Deleted sooner if you leave shared learning or delete your account. |
| Research answers about made-up examples | 365 days | Carry no account. Only if you chose to take part. |
| Browser sign-in session | 30 days | Sign out removes it at once. |
| Access tokens for apps | 30 minutes | |
| Refresh tokens for apps | 30 days | Refresh tokens are used once and rotated. |
| OAuth codes | 5 minutes | Expired ones are removed a day later. |
| Sign-in codes | 15 minutes, once | |
| Device pairing codes | 10 minutes, or 2 minutes when started in the browser | |
| Hack Club sign-in attempts | 10 minutes | |
| Webhook delivery records | 30 days after delivery | The body holds IDs and revision numbers only. |
| Device keys | Until you remove the device, or delete your account | Revoked devices stay as rows until account deletion. Nothing expires them automatically. |
| Projects (names and repo links) | Until you delete your account | There is no delete for one project in v3. |
| Projects you sent to a program, review questions, your replies and the answers | Until you delete your account | You can take one back. Before an answer, reviewers can't open it any more. After an answer, the program keeps the total and its answer, and the day by day detail is deleted. |
| What was checked about a sent project | Until you take the project back, or delete your account | It is in your data export once you have an answer. |
| Hack Club link | Until you disconnect it, or delete your account | |
| Deleted account | Removed from the live database in one step | Backups are not controlled by this code. See the honest limits. |
| Deletion record (account ID only) | While the deletion journal is retained | The journal replays deletions when an older database backup is restored. |

The data export is made when you ask for it and is not stored by the server.

## Who can see what

| Who | Can see | Notes |
|---|---|---|
| You | Everything about your account, through the dashboard and the export | |
| Anyone, without signing in | Your handle and displayed name. Your total hours, if you turn on **Show total hours**. The names of projects you mark public. | The public profile is on by default, but it shows only your name and handle until you add more. Dashboard pages carry `noindex`. |
| Anyone, without signing in | Everyone's counted hours added together, for all time and for the last seven finished days, and how many people they come from. | Published at `/.well-known/trackertracker.json` for [TrackerTracker](https://trackertracker.getclack.club/), the public board of Hack Club's AI time trackers. It names nobody. |
| Other signed-in members | If you join the leaderboard: your displayed name, your counted time and your rank | This shows even when your profile is private. Your name links to your profile only when your profile is public. The leaderboard is off until you join. |
| Your computers' device keys | They can send events. They can list your project names and repo links. | A device key cannot read events or hours. |
| Apps you approve (OAuth) | Only the scopes you approve, for the projects you choose | Every read is logged in the access log. |
| Reviewers of a program you send a project to | Your handle, what you wrote, your links, and that project's time by day: you, with an agent, and agent alone. When Hack Club is linked, whether it is verified. Reviewers can see questions, replies and resolutions. They can recheck the total for the same time window, see which submitted dates changed, and see how many other makers submitted that repository to this program. They also see what the checks found, your commits by day, and your projects on Hack Club's public list. | The comparison stops when you remove the daily detail. It shows no new dates or other makers’ names, also when two projects share work. They never see your name, email, prompts, files or other projects. You can see who opened it and when. |
| The people who run the server | Whatever the database holds, which is the minimized data above | The code has no admin screen for member data. Whoever can open the database can still read it. |

## Turn it off, export, delete

| I want to | Do this |
|---|---|
| Pause all recording on this computer | `tandem pause`, or `tandem pause --for 30m`. Activity seen while paused is held on this computer and never sent unless you add it when you resume (`tandem resume --add`); `tandem resume --drop` deletes it. No text is read for features while paused. The pause itself is recorded as a presence change, and that record is sent. |
| Pause only the browser | Click the Tandem icon, then **Pause in this browser**. |
| Keep recording here, but stop sending | `tandem unpair`. Then remove the key in the dashboard: **Settings → Computers, Remove**. |
| Stop sending repo links | `tandem repo-links off`. Turn back on with `tandem repo-links on`. |
| Stop looking at which app is in front | `tandem windows off`. It is off unless you turned it on. |
| Forget one folder | `tandem ignore <folder>`. It deletes what was recorded there on this computer. Events already sent stay on the server. |
| Record only folders I add | `tandem setup --no-auto-projects`, then add folders with `tandem add <folder>`. |
| Stop connecting new tools on their own | `tandem auto-connect off`. |
| Disconnect one tool | `tandem disconnect <tool>`, for example `tandem disconnect claude`. The tool's name is shown by `tandem doctor`. |
| Turn off editor results or reading time | In VS Code settings, change **Tandem: Check Results** or **Tandem: Project Signals**. |
| Disconnect the editor extension | Command palette, **Tandem: Disconnect Recorder**. |
| Turn a browser site on or off | Click the Tandem icon, then the switch next to the site under **What Tandem may count**. |
| Hide your public profile | **Settings, Privacy & data, Public profile** (off). |
| Hide your total hours | **Settings, Privacy & data, Show total hours** (off). |
| Hide a project from your public profile | Open the project, then turn off **Show on your public profile**. |
| Leave the leaderboard | **Leaderboard, Leave the leaderboard**, or **Settings, Privacy & data, Leaderboard** (off). |
| Remove a computer | **Settings → Computers, Remove**. Its key stops working at once. |
| Remove an app's access | **Settings, Connected apps, Revoke**. |
| See which apps read my data | **Settings, Privacy & data, Access log**. |
| Join or leave shared learning | **Settings → Learning**. |
| Start or stop research help | **Settings, Privacy & data, Help improve Tandem**. |
| Take back a project I sent to a program | **Sent projects**, open it, then **Take it back** or **Remove the day by day detail**. |
| Disconnect Hack Club | **Settings, Profile, Disconnect Hack Club**. |
| Download my data | **Settings, Privacy & data, Download my data**. The file is `tandem-export.json`. |
| Look at the local journal | `tandem status` shows today's time and what is waiting. The journal is a plain SQLite file at the path above. There is no export command for it. |
| Delete my account and everything on the server | **Settings, Privacy & data, Delete account**. Type your handle, then **Delete everything**. |
| Remove Tandem from this computer | `tandem uninstall`. It removes the hooks, the editor extension and the sign-in entry, stops the recorder, and removes this computer's key. Add `--purge-data` to delete the journal and backups as well. |

When Hack Club sign-in is enabled and you have linked your account, disconnecting it, downloading your data or deleting your account requires a sign-in within the last 10 minutes.
| Sign out | **Sign out**, at the bottom of the side menu, or under **Settings, Developer** on a phone. |

`tandem uninstall` and `tandem unpair` do not remove the device on the server. Remove it yourself under **Settings → Computers**.

Deleting one project from the server is not possible in v3. Deleting your account removes everything. **Archived** on a project hides it from quiet weeks, but its time still counts.

## Honest limits

- A recorder is software on your computer. A modified recorder can send false time. The server checks the shape of each event, not whether it is true.
- Anything running as your user can read your files, your local journal and the local keys that protect the local server. Tandem does not stop that.
- Tandem cannot tell whether a person or an AI typed. Typing is only a timing signal.
- Offline events are accepted for 30 days, and their times are not checked against any outside clock.
- **Your host controls backup retention.** Deleted data can stay in a backup until the backup expires. The v3 [Docker Compose](deploy/v3/compose.yaml) setup uses a separate deletion journal to replay deletions after a database restore.
- The v3 Caddyfile does not turn on an access log. Your hosting provider may keep its own logs.
- Hack Club, WakaTime, your editor, and each agent tool have their own privacy terms. Tandem does not control them.
- This page describes code. It is not a promise about how a hosted service is run, and it is not a legal document.

### Fixed review questions

An app with evidence access can ask whether direct time in one pinned measurement reaches a positive requirement. You see the requirement, project and period before deciding. Approval lets the app read “established” or “unresolved” until expiry. Only direct credit in a supported, final measurement qualifies. This request returns no timeline, samples, device details or findings. An app keeps any access it already had, including the measurement it created. The same grant cannot ask another such question for an overlapping period on the same project while the original measurement remains live. Declining, missing evidence or an unresolved answer has no effect on your hours.
