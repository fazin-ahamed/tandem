<p align="center">
  <a href="https://tandem.fazin.surf"><img src="site/share.jpg" width="820" alt="Tandem — time tracking for building with AI agents"></a>
</p>

<p align="center">
  <a href="https://app.tandem.fazin.surf/login"><strong>Open Tandem</strong></a> ·
  <a href="#install">Install</a> ·
  <a href="https://github.com/fazin-ahamed/tandem/releases">Releases</a> ·
  <a href="PRIVACY.md">Privacy</a> ·
  <a href="CONTRIBUTING.md">Contribute</a>
</p>

# Tandem

Tandem tracks the time you spend building software alongside AI agents. A recorder on your computer connects to your editor and coding tools. The dashboard shows when you worked, when agents ran, and where those intervals overlapped.

Say you spend 10 minutes editing while two agents run, then leave them working for 20 minutes. With continuous editing evidence, Tandem counts **10 minutes of your time**. You can still see the agents’ runtime separately.

## Install

[Sign in with Hack Club](https://app.tandem.fazin.surf/login), then run the installer for your computer. It shows the proposed changes and opens your browser to pair the recorder.

**macOS and Linux**

```sh
curl -fsSL https://app.tandem.fazin.surf/install.sh | sh
```

**Windows PowerShell**

```powershell
irm https://app.tandem.fazin.surf/windows.txt | iex
```

Review the [shell installer](apps/dashboard/static/install.sh) or [PowerShell installer](apps/dashboard/static/windows.txt), or download a [release](https://github.com/fazin-ahamed/tandem/releases).

Open your editor, approve any requested hooks and work for a few minutes. Run `tandem doctor` to check which tools reported activity. If the dashboard looks empty, `tandem status` shows pending events and the last upload error. Use `tandem sync` to retry.

## Your dashboard

| Page | What you can do |
| --- | --- |
| [Overview](https://app.tandem.fazin.surf/) | See your week, recent sessions and time by project. |
| [Agents](https://app.tandem.fazin.surf/agents) | Compare runtime, time you worked alongside each agent and reported token usage. Optional plan prices stay in your browser. |
| [Leaderboard](https://app.tandem.fazin.surf/leaderboard) | Join the weekly ranking or leave at any time. |
| [Settings](https://app.tandem.fazin.surf/settings) | Pair computers, connect editors, manage visibility and choose whether to help improve time estimates. |

See the [recorder guide](crates/daemon/README.md) for Claude Code, Codex, Cursor, Gemini CLI, VS Code, WakaTime-compatible editors and other integrations. [Coverage varies by tool](docs/harness-matrix.md).

## How time counts

The default [counting rules](docs/productive-struggle.md) combine overlapping activity into one timeline. A prompt, commit or test result alone earns no time. Unattended agent runs stay out of your total.

In **Settings → Learning**, you can tell Tandem how many minutes you worked in a recent ten-minute window. The server tests corrections against reviews from other members. When a correction passes, **Projects → Measurement → Experimental estimates** shows it alongside the original. These experiments leave counted hours and rankings unchanged. [How the model learns](docs/continual-learning.md#calibrating-the-time-model).

## Privacy

The recorder keeps a local journal and syncs activity metadata, including timestamps, tool names and project names. It excludes prompt text, replies, commands and file contents. A WakaTime plugin connected directly to the server sends a path that the server discards. Shared learning is optional.

[Data collection and deletion](PRIVACY.md) · [Report a security issue](SECURITY.md)

## Repository

| Component | Source |
| --- | --- |
| Recorder and tray | [Rust daemon](crates/daemon/) · [Desktop app](apps/recorder/) · [Installers](packaging/) |
| Integrations | [VS Code](apps/vscode-extension/) · [Browser](apps/browser-extension/) · [Agent adapters](apps/adapters/) |
| Time accounting | [Events](crates/events/) · [Engine](crates/engine/) · [Policies](policies/) · [Models](models/) |
| Service | [Rust API](crates/server/) · [PostgreSQL migrations](migrations/) · [TypeScript SDK](sdk/typescript/) |
| Web | [Dashboard](apps/dashboard/) · [Landing page source](apps/site/) · [Published site](site/) |

[Local development](CONTRIBUTING.md#run-the-checks) · [Self-hosting](deploy/README.md) · [Nest releases](deploy/nest/README.md#releasing) · [Model pipeline](docs/model-pipeline.md)

Built for Hack Club’s AI time tracking bounty. Tandem is independent of Hackatime.

[AGPL-3.0-only](LICENSE) · [Third-party notices](THIRD_PARTY_NOTICES.md)
