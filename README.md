<p align="center">
  <a href="https://tandem.fazin.surf"><img src="site/share.jpg" width="820" alt="Tandem, a time tracker built for two"></a>
</p>

<p align="center">
  <a href="https://tandem.fazin.surf"><strong>Open Tandem</strong></a> ·
  <a href="#install">Install</a> ·
  <a href="https://github.com/fazin-ahamed/tandem/releases">Releases</a> ·
  <a href="PRIVACY.md">Privacy</a> ·
  <a href="CONTRIBUTING.md">Contribute</a>
</p>

# Tandem

When you build stuff with your agents, Tandem tracks the total time you spent doing it. A recorder on your machine links to your editor and coding agents like how hackatime does. The dashboard shows when you worked, when your agents worked and where those times overlap (The overlapped time is credited as one).

Imagine if: two agents run for about 10 minutes as you edit some stuff in a seperate editor, and then for about 20 minutes after that they continue on without you with nonstop tool calls and edits, Tandem counts **10 minutes of your time**. You can still see the agent's runtime, as a separate metric in the dashboard. (We'll change and improve this as the calculation model matures.)

## How to install

After you [Sign in with Hack Club Auth](https://tandem.fazin.surf/login), pick the installer for your OS or use case and run it. It shows you what it's going to change within your agent configs and opens your browser to pair your account with your device.

[Download Tandem for Windows, macOS or Linux](https://github.com/fazin-ahamed/tandem/releases/tag/v3.0.0-beta.29). If you're on Windows, just run the x64 setup .exe and pick the option to connect your tools. If you're on macOS, just open Tandem.app from the disk image, and if you're on Linux, unpack the archive and run `./tandem setup` from that folder.

Open your agent, approve any hooks it asks for and work for a few minutes to check if activity is being sent and then use the `tandem doctor` command to find out which tools sent activity. Nothing on the dashboard? Entering `tandem status` shows what's still pending and the last upload error. If an error occurs then use `tandem sync` to retry.

Run `tandem setup` once to connect detected local agents, including Cline 3 CLI, OpenCode, T3 Code, Freebuff and Freebuff Desktop. [Check agent support and exceptions](docs/harness-matrix.md#connecting-local-agents) or [connect a cloud agent, ACP or MCP](docs/cloud-agents.md).

Working over Mosh or SSH? [Set up Tandem in tmux on the remote host](crates/daemon/README.md#remote-terminals-and-tmux) so it measures prompt activity wherever your agent may run.

## Your dashboard

| Page | What you can do |
| --- | --- |
| [Overview](https://tandem.fazin.surf/dashboard) | See an overview of how you week was. |
| [Agents](https://tandem.fazin.surf/agents) | Compare the total runtime, time you worked alongside each agent and the reported token usage. Optional plan prices stay in your browser. |
| [Leaderboard](https://tandem.fazin.surf/leaderboard) | Join the rankings of Tandem |
| [Settings](https://tandem.fazin.surf/settings) | Pair your devices, connect editors and agents, manage visibility and choose whether to help improve time estimates by opting in for Data Collection. |

<img width="1852" height="963" alt="image" src="https://github.com/user-attachments/assets/96509d95-447d-4be5-8e08-42508beb42ba" />

<img width="1847" height="959" alt="image" src="https://github.com/user-attachments/assets/11325ca7-a68c-43e4-ae2f-a043bdd0b884" />

The [recorder guide](crates/daemon/README.md) covers Claude Code, Codex, Cursor, Gemini CLI, VS Code, WakaTime compatible editors and other integrations. [Coverage varies by tool](docs/harness-matrix.md).

## How time counts

By default, the [strict-v5 rules](docs/productive-struggle.md) merge overlapping activity into one timeline. They count the prompt typing they measure and estimate your reading time from what you do next. A commit, a test result or an agent running alone won't add any time by itself.

In **Settings → Learning**, you can tell Tandem how many minutes you worked on a project in a recent ten minute window. The server tests corrections against reviews from other members. Say, if a correction passes, **Projects → Measurement → Experimental estimates** shows it next to the original. None of these experiments change your counted hours or your rank, as these are purely for the sake of improving and making calculations better and more accurate. [How the model learns](docs/continual-learning.md#calibrating-the-time-model). (FYI these are also temporary, the correction-based learning ends once Tandem is off of Beta)

## Privacy

The recorder keeps a local journal and syncs activity metadata such as timestamps, tool names and project names. Prompt text, replies, commands and what's in your files all stay private and out of Tandem. If you connect a WakaTime plugin directly to the server, it sends a path, and the server throws that path away. I'd really appreciate it if you joined shared learning, since it helps a lot this early in Tandem's beta release and it doesn't really take anything private, but it's entirely up to you.

[Data collection and deletion](PRIVACY.md) · [Report a security issue](SECURITY.md)

## Repository

| Component | Source |
| --- | --- |
| Recorder and tray | [Rust daemon](crates/daemon/) · [Desktop app](apps/desktop/) · [Older tray app](apps/recorder/) · [Installers](packaging/) |
| Integrations | [VS Code](apps/vscode-extension/) · [Browser](apps/browser-extension/) · [Agent adapters](apps/adapters/) |
| Time accounting | [Events](crates/events/) · [Engine](crates/engine/) · [Policies](policies/) · [Models](models/) |
| Service | [Rust API](crates/server/) · [PostgreSQL migrations](migrations/) · [TypeScript SDK](sdk/typescript/) |
| Web | [Dashboard](apps/dashboard/) · [Landing page](site/) |

[Local development](CONTRIBUTING.md#run-the-checks) · [Self-hosting](deploy/README.md) · [Nest releases](deploy/nest/README.md#releasing) · [Model pipeline](docs/model-pipeline.md)

Built for zrl's AI time tracking bounty. Tandem is not related to Hackatime.

[AGPL-3.0-only](LICENSE) · [Third-party notices](THIRD_PARTY_NOTICES.md)
