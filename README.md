<p align="center">
  <img src="docs/images/banner.webp" alt="Tandem: time tracking for building with AI agents" width="100%">
</p>

<p align="center">
  Tandem tracks the time you spend building with AI agents. It logs your editor activity and your agent's runs on your own computer.<br>
  The minutes you were there count. A run your agent does alone shows up hollow and adds nothing to your time.
</p>

<p align="center">
  <a href="https://github.com/fazin-ahamed/tandem/actions/workflows/build.yml"><img src="https://github.com/fazin-ahamed/tandem/actions/workflows/build.yml/badge.svg?branch=main" alt="Recorder and service checks"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0-1b46d6" alt="License: AGPL-3.0"></a>
  <img src="https://img.shields.io/badge/python-3.10%2B-1b46d6" alt="Python 3.10 or later">
  <img src="https://img.shields.io/badge/status-beta-ffc53d" alt="Status: beta">
</p>

<p align="center">
  <a href="#set-up-in-one-command">Install</a> ·
  <a href="#what-counts-as-your-time">What counts</a> ·
  <a href="#works-with-your-tools">Tools</a> ·
  <a href="#how-it-works">How it works</a> ·
  <a href="#privacy">Privacy</a> ·
  <a href="#documentation">Docs</a>
</p>

Tandem is built for Hack Club's AI time tracking bounty. It is a separate project and isn't part of Hackatime.

> [!NOTE]
> Tandem is free. The hosted service at [app.tandem.fazin.surf](https://app.tandem.fazin.surf) is in beta: sign in with Hack Club, no invite needed. Expect rough edges.

## What counts as your time

Each minute is yours, shared with your agent, or your agent's alone. Solid counts, hollow doesn't.

| On your dashboard | What happened | In your total |
| --- | --- | --- |
| Blue dot | You worked on the project yourself | Yes |
| Yellow dot | You and your agent worked on it together | Yes |
| Hollow dot | Your agent ran and nothing shows you were there | No |

The work Tandem's plan wants counted is productive struggle: time you personally spend trying to make something work, or finding out what to do next. Deciding what the AI should build, checking its answer against a requirement and ruling out a failed approach can all qualify. A test can still be red when you stop.

### Problem loops

When a test, build or lint check fails, Tandem follows how it gets worked through:

| | |
| --- | --- |
| **Attempt** | Something changes, then the check runs again. A rerun with no change isn't one |
| **Yours** | You edited by hand, prompted the agent or ran the check yourself. A loop the agent works alone is marked as the agent's |
| **Solved or left open** | Solved when what failed passes. Left open after 30 minutes without a run. Open ones can still count |

Loops add no time. Your dashboard shows them, and you can send them with a claim so the reviewer sees what you were working out. [How Tandem defines and detects productive struggle](docs/productive-struggle.md).

### The rules

| Situation | What Tandem does |
| --- | --- |
| Editor reports in one project arrive up to 150 seconds apart | Counts the time between them. Marking it editor-supported takes direct editor activity or recent input in a focused VS Code window |
| You send your next prompt within 5 minutes of the agent finishing, in the same session and project | Counts the gap and marks it inferred |
| You send two prompts within 150 seconds while steering a running agent | Counts the gap and marks it inferred |
| Your agent runs and nothing shows you were there | Shows it as agent alone and adds nothing to your time |
| You work on another project between turns | Stops the reply estimate there. It can pick up again once Tandem sees you back |
| A new session sends its first prompt, as a one-shot script does | Gives no reply time |
| A harness injects a message, such as a task notification | Ignores it as your prompt |
| A prompt arrives after a minute with no local keyboard or mouse input, where idle time can be read | Doesn't count it as yours. `--remote` turns this check off for prompting over SSH or from a phone |
| A single prompt, test result or commit arrives | Adds no time by itself |

Subagent events are ignored. The [recorder guide](poc/README.md#interpret-the-report) has the exact policy. VS Code users can also turn on [Tandem: Project Signals](poc/README.md#optional-project-signals), off by default, for a bounded reading estimate and local counts of build and test results.

## See your week

<p align="center">
  <img src="docs/images/dashboard.webp" alt="The Tandem dashboard with demo data: counted time, time with your agent, agent-only time, editor-supported time, dots for each day, totals for each project and the tools that reported this week." width="73%">
  <img src="docs/images/dashboard-phone.webp" alt="The same demo week on a phone-width screen." width="24%">
</p>

The local dashboard shows your week by day and by project, which tools reported, and how much of your time editor activity supports. The screenshots show demo data.

## Set up in one command

For the hosted service, paste one command. It installs the recorder for your user, lists the changes it wants to make and pairs this computer in your browser.

```sh
curl -fsSL https://app.tandem.fazin.surf/install.sh | sh     # Linux and macOS
```

```powershell
irm https://app.tandem.fazin.surf/windows.txt | iex          # Windows
```

Unsigned macOS disk images and checksums are on the [releases page](https://github.com/fazin-ahamed/tandem/releases).

### The earlier recorder, from source

The rest of this README still describes the earlier Python recorder and Go service. You need Python 3.10 or later and Git.

```sh
git clone https://github.com/fazin-ahamed/tandem.git
cd tandem
./setup.sh          # Linux and macOS
```

On Windows, run `.\setup.ps1` in PowerShell.

Setup lists every change and asks before making it. It copies the recorder to your user data folder, starts it now and at each sign-in, and connects every supported tool it finds. Then:

1. If you use Codex, open it and approve the Tandem hooks under `/hooks`. Codex skips them until you do.
2. Restart any Claude Code sessions that were already open. Hermes asks for your consent the first time.
3. Work in any Git project. It appears on your dashboard the first time a connected tool reports from it. Linked worktrees count toward their main project.
4. Run `tandem doctor` to see each connection and when it last reported. Run `tandem dashboard` for your private dashboard link.

If `tandem` isn't on your `PATH`, run `python3 poc/tandem.py` from the cloned folder instead.

| Option or command | What it does |
| --- | --- |
| `--dry-run` | Shows what would change, then stops |
| `--only claude,codex` or `--skip hermes` | Chooses which tools to connect |
| `--yes` | Applies the changes without asking |
| `--no-auto-projects` | Tracks only folders you add yourself |
| `--remote` | Keeps prompts you send from another device, over SSH or a phone |
| `--also-wakatime` | Also sends an existing WakaTime or Hackatime setup's editor activity to Tandem |
| `tandem ignore FOLDER` | Stops tracking a project and never adds it again |
| `tandem uninstall` | Removes every connection and keeps your journal. Add `--purge-data` to delete it too |

> [!WARNING]
> Setup leaves an existing WakaTime or Hackatime configuration alone. If you add `--also-wakatime`, WakaTime sends to one destination at a time, so it delays your other uploads while the Tandem recorder is stopped. Tandem drops the AI-coding heartbeats WakaTime builds from agent transcripts.

Setup never rewrites a settings file it can't parse. It backs up each file before changing it, keeps symlinked dotfiles as symlinks, and never approves its own hooks in a tool that asks you to trust them.

## Works with your tools

| Tool | How setup connects it | How it was tested |
| --- | --- | --- |
| Claude Code, also inside T3 Code | Hooks in `~/.claude/settings.json` | Live run, Claude Code 2.1.332 |
| Codex, also inside T3 Code | Hooks in `~/.codex/hooks.json`, approved once under `/hooks` | Live `exec` and `app-server` runs, Codex 0.172.0 |
| GitHub Copilot CLI | `~/.copilot/hooks/tandem.json` | Live run, 1.0.117 |
| oh-my-pi | Extension in `~/.omp/agent/extensions/` | Live headless and RPC runs, 19.2.1 |
| pi | Extension in `~/.pi/agent/extensions/` | Live run, 1.7.0 |
| opencode | Plugin in `~/.config/opencode/plugins/` | Live run, 1.19.0 |
| Hermes Agent | Marked block in `config.yaml` | Live run |
| VS Code, VSCodium, Cursor, Windsurf and other VS Code editors | Tandem extension, which connects by itself and reports hand edits and terminal check results | Extension tests, a live VS Code session on Linux, and a package install in VS Code Insiders |
| JetBrains, Vim, Neovim, Sublime, Zed and other editors with WakaTime plugins | A new `~/.wakatime.cfg` | WakaTime CLI 2.28.4 |
| Cursor agent and Gemini CLI | Their hook files | Built from source and docs, no live run yet |
| Factory Droid, Qwen Code, Kilo and Amp | Their hook or plugin files | Untested |

The live agent runs used a local stand-in model, so they needed no account or model calls. Everyday coverage still needs a pilot. opencode installs a plugin library before it loads any plugin, so a start without a network connection can stall for about a minute.

## How it works

```mermaid
flowchart LR
  subgraph you["Your computer"]
    editors["Editors<br/>VS Code extension, WakaTime plugins"] --> recorder["Tandem recorder<br/>listens on 127.0.0.1"]
    agents["Coding agents<br/>hooks and plugins"] --> recorder
    recorder --> journal[("SQLite journal")]
    journal --> local["Local dashboard"]
  end
  journal -- "opt-in sync:<br/>project IDs, whole-second<br/>intervals, support flag" --> server["Tandem service<br/>Go and PostgreSQL"]
  server --> account["Your private account"]
  account -- "a frozen claim<br/>you choose to share" --> reviewer["Named reviewer"]
```

The recorder works without an account. When it's stopped, agent hooks can still write to the local journal.

## Privacy

| Stays on your computer | Leaves only if you pair an account |
| --- | --- |
| Prompt and reply text, which never leaves the hook process. The recorder receives only the event, session ID and folder | Project IDs |
| Code, file contents, typed text, window titles and process data | Start and end times, in whole seconds |
| Folder paths and detailed observations | Whether editor activity supports each interval |
| Build and test counts | |
| Check results (tool name, pass or fail, never the command) | |

The VS Code extension sends file paths to the recorder on your computer. The recorder uses a path to find the project, then drops it.

When you prepare a claim, you can choose to share more: totals for the sampled windows, your problem loops, your own notes, an AI-use disclosure, and the start and end times of unattended runs you pick. If you ask Tandem to check a public commit, it sends that repository and commit ID to GitHub.

| Data | Kept for |
| --- | --- |
| Local journal entries | 30 days, while the recorder runs |
| Synced days on the service | 30 days |
| A submitted claim | 90 days at most |

## Submitting time for review

1. Pick a project and a date range. The service freezes that ledger and the credit rates, then draws up to two random and two lower-coverage windows to check.
2. In your recorder dashboard, open **Submission evidence**, pick the claim and check what it would send: problem loops, counts for the sampled windows and, if you tick them, unattended runs with any tracked time cut out. Then send it.
3. Preview the claim, with its timeline and problem loops, then share it with a named reviewer. Their access lasts seven days, and you can withdraw it sooner.
4. The reviewer gives each stretch a work type, splitting mixed ones, and records a reason. You can appeal to a second approved reviewer, who gets access for up to seven days. The first decision stays on record.

Tracked time never changes. Program credit weighs what the reviewer approves, using the plan's proposed pilot rates:

| Work type | Credit |
| --- | --- |
| Human-led research, design, building, debugging or checking | 100% |
| AI-directed work: prompting, steering or inspecting work the AI did | 50% |
| An eligible unattended run, with the project result it led to | 10% |
| Idle or blocked time, or anything that still needs context | None yet |

Credit is rounded down once over the whole claim, and each moment can be awarded only once across all your claims. For example, 30 minutes of your own work, 20 minutes of steering AI and a 10-minute eligible run earn 41 minutes.

[Try the review flow on your machine](docs/self-hosting.md#try-account-sync-and-review), or [host it on Google Cloud Run](deploy/README.md).

## Project status

The [roadmap](ROADMAP.md) lists two of four phases as built, with a tested path from local tracking to review on Linux. A release still needs wider platform coverage, calibrated review results, a measured hosting bill and Hack Club's acceptance.

| Platform | Automated checks | Hands-on testing |
| --- | --- | --- |
| Linux | Ubuntu 22.04 | Fedora, plus packaged builds on Ubuntu 22.04 |
| Windows | Windows Server 2022. The setup tests don't run on Windows yet | An earlier packaged build in a Windows 11 virtual machine. One-command setup not yet tried |
| macOS | macOS 15 on Apple silicon and Intel | Not yet |

## Documentation

| Guide | What's inside |
| --- | --- |
| [Recorder guide](poc/README.md) | Capture rules, manual setup, pausing and removal |
| [Productive struggle](docs/productive-struggle.md) | The definition, problem loops, what's detected and what's missed |
| [VS Code extension](poc/vscode/README.md) | What the extension sends and how to connect it by hand |
| [Host it yourself](deploy/README.md) | One command on Google Cloud Run, or on any server with Docker |
| [Account sync, review and hosting](docs/self-hosting.md) | Running the service, review and appeals, HTTPS and restores |
| [Development](docs/development.md) | Tests, builds, benchmarks and packaging |
| [Privacy](PRIVACY.md) and [security policy](SECURITY.md) | What v3 collects and keeps, who can see it, and how to report a vulnerability |
| [Plan](Tandem_Plan.md), [roadmap](ROADMAP.md), [to-do](TODO.md) | Design decisions and open work |

<details>
<summary><b>Repository layout</b></summary>

| Path | Contents |
| --- | --- |
| `poc/` | Recorder, one-command setup, agent adapters, VS Code extension and their tests |
| `server/` | Go and PostgreSQL service for sync, claims and review |
| `deploy/` | Cloud Run and Docker Compose deployment of the service and landing page |
| `Tandem_Dashboard.html` | The local and account dashboard |
| `site/` | Landing page |
| `docs/` | Guides and README images |

</details>

## Contributing

Bug reports and pull requests are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) covers the checks to run and the rules for anything that changes how time counts.

## License

Tandem is released under the [GNU AGPLv3](LICENSE). Bundled fonts, design assets and protocol files keep their own licenses, listed in [third-party notices](THIRD_PARTY_NOTICES.md).
