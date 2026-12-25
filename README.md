<p align="center">
  <a href="https://tandem.fazin.surf"><img src="site/share.jpg" width="820" alt="Tandem — time tracking for building with AI agents"></a>
</p>

<p align="center">
  <a href="https://tandem.fazin.surf"><strong>Open Tandem</strong></a> ·
  <a href="#install">Install</a> ·
  <a href="https://github.com/fazin-ahamed/tandem/releases">Releases</a> ·
  <a href="PRIVACY.md">Privacy</a> ·
  <a href="CONTRIBUTING.md">Contribute</a>
</p>

# Tandem

Tandem tracks the total time you spent building software alongside your agents. A recorder on your computer connects to your editor and coding agents. The dashboard shows when you worked. when your agents worked and where these intervals overlap.

Say you spend roughly 10 minutes editing while two agents run, then leave them working for about 20 minutes. With continuous tool calls and edits, Tandem counts **10 minutes of your time**. You can still see the agent's runtime as a seperate metric. (This is something that will be changed and improved once the calculation model matures)

## How to install

[Sign in with Hack Club Auth](https://tandem.fazin.surf/login), then run the installer for your operating system or use case. It shows the proposed changes that will be done and opens your browser to pair your account.

[Download Tandem for Windows, macOS or Linux](https://github.com/fazin-ahamed/tandem/releases/tag/v3.0.0-beta.16). On Windows, run the x64 setup .exe and choose to connect your tools, On macOS, open Tandem.app from the disk image and On Linux, extract the archive and run `./tandem setup` from that folder.

Open your your agent and approve any requested hooks and work for a few minutes. Run `tandem doctor` to check which tools reported activity. If the dashboard looks empty, `tandem status` shows pending events and the last upload error. Use `tandem sync` to retry if error occurs.

Working over Mosh or SSH? [Set up Tandem in tmux on the remote host](crates/daemon/README.md#remote-terminals-and-tmux) to measure prompt activity where your agent runs.

## Your dashboard

| Page | What you can do |
| --- | --- |
| [Overview](https://tandem.fazin.surf/dashboard) | See how your week went, recent sessions and time by project. |
| [Agents](https://tandem.fazin.surf/agents) | Compare the total runtime, time you worked alongside each agent and the reported token usage. Optional plan prices stay in your browser. |
| [Leaderboard](https://tandem.fazin.surf/leaderboard) | Join the rankings |
| [Settings](https://tandem.fazin.surf/settings) | Pair your devices, connect editors and agents, manage visibility and choose whether to help improve time estimates by opting in for Data Collection. |

<img width="1852" height="963" alt="image" src="https://github.com/user-attachments/assets/96509d95-447d-4be5-8e08-42508beb42ba" />

<img width="1847" height="959" alt="image" src="https://github.com/user-attachments/assets/11325ca7-a68c-43e4-ae2f-a043bdd0b884" />

See the [recorder guide](crates/daemon/README.md) for Claude Code, Codex, Cursor, Gemini CLI, VS Code, WakaTime compatible editors and other integrations. [Coverage varies by tool](docs/harness-matrix.md).

## How time counts

The default [strict-v5 rules](docs/productive-struggle.md) combine overlapping activity into one timeline. They count measured prompt typing and estimate reading time from your next action. Commits, test results and unattended agent runs add no time on their own.

In **Settings → Learning**, you can tell Tandem how many minutes you worked in a recent ten-minute window. The server tests corrections against reviews from other members. When a correction passes, **Projects → Measurement → Experimental estimates** shows it alongside the original. These experiments leave your counted hours and rankings unchanged. [How the model learns](docs/continual-learning.md#calibrating-the-time-model).

## Privacy

The recorder keeps a local journal and syncs activity metadata, including timestamps, tool names and project names. It excludes prompt text, replies, commands and file contents. A WakaTime plugin connected directly to the server sends a path that the server discards. Shared learning is optional but is deeply appreciated early on in Tandem's release.

[Data collection and deletion](PRIVACY.md) · [Report a security issue](SECURITY.md)

## Repository

| Component | Source |
| --- | --- |
| Recorder and tray | [Rust daemon](crates/daemon/) · [Desktop app](apps/recorder/) · [Installers](packaging/) |
| Integrations | [VS Code](apps/vscode-extension/) · [Browser](apps/browser-extension/) · [Agent adapters](apps/adapters/) |
| Time accounting | [Events](crates/events/) · [Engine](crates/engine/) · [Policies](policies/) · [Models](models/) |
| Service | [Rust API](crates/server/) · [PostgreSQL migrations](migrations/) · [TypeScript SDK](sdk/typescript/) |
| Web | [Dashboard](apps/dashboard/) · [Landing page](site/) |

[Local development](CONTRIBUTING.md#run-the-checks) · [Self-hosting](deploy/README.md) · [Nest releases](deploy/nest/README.md#releasing) · [Model pipeline](docs/model-pipeline.md)

Built for zrl's AI time tracking bounty. Tandem is independent of Hackatime.

[AGPL-3.0-only](LICENSE) · [Third-party notices](THIRD_PARTY_NOTICES.md)
