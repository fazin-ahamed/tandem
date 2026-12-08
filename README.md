<p align="center">
  <img src="docs/images/banner.webp" alt="Tandem: time tracking for building with AI agents" width="100%">
</p>

<p align="center">
  Tandem tracks the time you spend building with AI agents. It follows your editor and your agent's runs on your own computer.<br>
  The minutes you were there count. A run your agent does alone is recorded, but adds nothing to your time.
</p>

<p align="center">
  <a href="https://github.com/fazin-ahamed/tandem/actions/workflows/build.yml"><img src="https://github.com/fazin-ahamed/tandem/actions/workflows/build.yml/badge.svg?branch=main" alt="Checks"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0-1b46d6" alt="License: AGPL-3.0"></a>
  <img src="https://img.shields.io/badge/status-beta-ffc53d" alt="Status: beta">
</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#what-counts-as-your-time">What counts</a> ·
  <a href="#how-it-works">How it works</a> ·
  <a href="#privacy">Privacy</a> ·
  <a href="#repository">Repository</a> ·
  <a href="#documentation">Docs</a>
</p>

Tandem is built for Hack Club's AI time tracking bounty. It is a separate project and isn't part of Hackatime.

> [!NOTE]
> Tandem is free. The hosted service at [app.tandem.fazin.surf](https://app.tandem.fazin.surf) is in beta: sign in with Hack Club, no invite needed. Expect rough edges.

## Install

Paste one command. It installs the recorder for your user, lists the changes it wants to make and pairs this computer in your browser.

```sh
curl -fsSL https://app.tandem.fazin.surf/install.sh | sh     # Linux and macOS
```

```powershell
irm https://app.tandem.fazin.surf/windows.txt | iex          # Windows
```

Unsigned macOS disk images and checksums are on the [releases page](https://github.com/fazin-ahamed/tandem/releases). Nothing is code-signed yet, so macOS and Windows warn on first run. See [packaging](packaging/README.md) and the [recorder guide](crates/daemon/README.md).

## What counts as your time

Tandem keeps one total per project. The policy decides what goes into it, and the policy is named on every number.

| Policy | What it counts |
| --- | --- |
| `strict-v1` | Time with supported evidence that you were there. This is the canonical default |
| `attended-v1` | Strict, plus the waiting you attend to |
| `delegated-v2` | Attended, plus a capped allowance for a run you reviewed, linked to a task. It is a proposal for Hack Club to approve, so it is not published as an official total |

An agent running with nobody there is always recorded, and never counted under `strict-v1`. A single prompt, test result or commit adds no time by itself. How Tandem defines and detects productive struggle: [docs/productive-struggle.md](docs/productive-struggle.md). The exact rules are the [policy files](policies/) and the [engine](crates/engine).

## How it works

```text
tandem (recorder, your computer) -> tandem-server (Axum, PostgreSQL) -> dashboard, API, SDK, webhooks
```

- The **recorder** (`crates/daemon`) follows Claude Code and other agent hooks, the VS Code extension and a WakaTime-compatible endpoint. It keeps a private local journal and uploads batches to the server you pair with.
- The **engine** (`crates/engine`) turns events into one conserved ledger. The same code runs on your computer and on the server.
- The **server** (`crates/server`) stores observations and the ledger, serves the dashboard and the API, and signs you in with Hack Club.
- The **dashboard** (`apps/dashboard`) shows your week, projects, leaderboard and settings.
- The **SDK** (`sdk/typescript`) reads one total and its policy and revision for a program.

The full build record, with what is tested and what is not, is [docs/v3-build.md](docs/v3-build.md).

## Privacy

Tandem records when and where you worked, never what you typed. No prompt, command, reply, file content or path leaves your computer. The VS Code extension sends file paths only to the recorder on your computer, which uses a path to find the project and then drops it. Read [PRIVACY.md](PRIVACY.md) for the full list, who can see what, how long it is kept and how to delete everything. Security notes are in [SECURITY.md](SECURITY.md).

## Repository

| Path | What it is |
| --- | --- |
| `crates/engine`, `crates/events` | The time engine and the event format |
| `crates/server` | The hosted service |
| `crates/daemon` | The recorder, `tandem` |
| `crates/research`, `crates/research-jobs` | Scenario generation and the research job runner |
| `apps/dashboard` | The web app |
| `apps/vscode-extension`, `apps/browser-extension`, `apps/adapters` | Editor, browser and agent plugin integrations |
| `sdk/typescript` | The TypeScript SDK |
| `migrations`, `policies` | Database schema and the crediting policies |
| `site` | The landing page |
| `deploy` | Docker deployment |
| `crates/loadtest` | The capacity driver, its workload model and the cost model |
| `packaging` | Installers |

## Documentation

- [Build record and status](docs/v3-build.md)
- [Capacity and cost](docs/capacity.md)
- [Training, serving and replaying a model](docs/model-pipeline.md)
- [Development](docs/development.md)
- [Hosting](deploy/README.md)
- [Launch plan](docs/launch-plan.md)
- [Product and technical requirements](Tandem_PRD_TRD.md) and the [integrity addendum](Tandem_Autonomous_Integrity_Addendum.md)
- [Productive struggle](docs/productive-struggle.md)

## Contributing

Read [CONTRIBUTING.md](CONTRIBUTING.md) first. Run the checks in [docs/development.md](docs/development.md) before you open a pull request.

## License

[GNU AGPLv3](LICENSE). Third-party files keep their own licenses: see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
