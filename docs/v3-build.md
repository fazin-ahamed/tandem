# Tandem v3 build record

[Back to the README](../README.md)

This tracks what's built from the [PRD/TRD v3](../Tandem_PRD_TRD.md), the [integrity addendum](../Tandem_Autonomous_Integrity_Addendum.md) and the final technology stack (Rust core, Axum server, SvelteKit dashboard that keeps the current look, PostgreSQL, SQLite). The decisions made on 30 November 2026:

- Remove Tandem's own submissions, reviewers and credit approval. Programs read hours through an API.
- Proposed canonical policy: evaluated delegated execution with diminishing credit (`delegated-v2`, PRD 3.1 section 9.7). It runs in shadow until ZRL approves it, and `strict-v1` is published until then.
- Follow the Rust stack. Use Svelte only because it can reproduce the current interface exactly.
- Bring the team's `@fsquare/ui` library over to Svelte (Bits UI), restyled to Tandem. The owner confirmed on 30 November 2026 that its BoardUI-based parts may be used; BoardUI's MIT notice stays in [THIRD_PARTY_NOTICES](../THIRD_PARTY_NOTICES.md).

The Python recorder and Go service keep running until each replacement passes the same checks. Nothing here is deployed.

## Stages

| Stage | State |
| --- | --- |
| 1. Time engine (`crates/engine`, `crates/events`) | **Built and tested** |
| 2. Server (Axum, SQLx, PostgreSQL job queue, OAuth, SSE, measurements) | **Built and tested.** Gaps below |
| 3. Dashboard (SvelteKit, Bits UI, same look) | **Built and checked in a browser.** Gaps below |
| 4. Recorder daemon and CLI (Rust, `crates/daemon`) | **Built and tested on Linux with simulated input.** Gaps below. The live product still uses the Python recorder |
| 5. TypeScript SDK, research loop (addendum phases A and B), landing copy, removing the Go and Python code | Not started. Docker and Compose deployment files exist |

## Stage 1: what exists

- **Events** (`crates/events`): envelope v1 with one strict payload per event type. Unknown fields and unknown schema versions are rejected. String fields accept only short identifiers and labels with no slash, so paths, commands and prompt text can't be sent. Agent lifecycle events can't claim a human actor.
- **Engine** (`crates/engine`): one pure library, integer milliseconds, no network or database. Deduplicates, rejects conflicting copies, rebuilds bounded human evidence, assigns each moment to at most one project across devices, keeps agent runtime separately, and returns a digest, findings, per-project evidence status and daily totals.
- **Policies** (`policies/`): `strict-v1` is the only one that may be published. `delegated-v2` (the proposal), `attended-v1` and `delegated-v1` are shadow. Each has a digest.
- **`delegated-v2`:** tiers in a rolling window (60 min at 100%, 120 at 50%, 120 at 25%), a 3x per-task human cap, one owner per moment, direction before and evaluation after each run within 24 h, progress required, and repeated operations excluded (tool calls may carry a keyed `signature`). Pending, no-progress and repeat findings.

### Tests

| Check | Result |
| --- | --- |
| PRD reference code, run as written | Its own 22 checks passed |
| The engine's allocator against 200 traces the PRD reference answered, including task and daily limits | All identical |
| The reference's 22 named checks, ported | Pass |
| Four deliberate bugs put into the allocator | Each one made these tests fail |
| Cases A07, A09–A11, A18, A19, A22–A28, A40, A43; addendum I01, I02, I10, I11, I14 | Pass on synthetic events |
| `delegated-v2`: every row of the proposal's table and the developer A/B example, the 3x cap, the rolling window across tasks and midnight, parallel agents, human overlap, direction and evaluation timing, failed experiments, no-progress runs, repeat loops, strict still crediting no agent time (A67–A73) | 13 tests pass |
| Problem loops: the Python recorder's loop cases, plus repeated deliveries | 9 tests pass |
| Four deliberate bugs in the `delegated-v2` allocator | Each one made these tests fail |
| 300 random traces: no moment credited twice, the shadow policy keeps all strict time, allowance at most a quarter of human time, upload order and repeats change nothing (A44, I13) | Pass |

Run them with `cargo test`. The server tests need `DATABASE_URL` set to a PostgreSQL database they may create databases in. `cargo fmt` is applied. Clippy isn't installed on the build machine, so linting is unchecked.

None of this measures accuracy. The synthetic cases prove the rules do what they say, not that the rules match what people actually did.

### Judgment calls to review

The PRD leaves these open or marks them experimental. Each is one line in a policy file or the engine.

1. **WakaTime-only heartbeats count in `strict-v1`** (gaps up to 120 s), labelled `LEGACY_HEARTBEAT`, and a project that is mostly heartbeats shows `limited`. The PRD says a bounty-facing policy must validate whether this tier qualifies.
2. **Reading a reply counts only when** window focus on the project was seen and your next action there falls within `min(120 s, 10 s + words / 230 wpm)`. Without focus support, only the 120 s two-sided gap applies.
3. **A single point of input holds 20 s forward,** cut early by activity on another project, focus leaving, lock, sleep or pause.
4. **Composing a prompt counts only for measured composition time,** at most 10 minutes. A submit with no measurement is a single point.
5. **When projects compete,** direct input beats corroborated evidence, which beats heartbeats. Equal evidence for two projects gives neither the moment.
6. **Idle warnings never cut time on their own.** Lock, sleep and pause do.
7. **For shadow allowances,** a task is closed once all its runs stop within 24 hours. Reading a reply counts as part of evaluating it.
8. **`delegated-v2` conventions** (PRD 9.7): evaluation needs 60 s of your time on the task after the run, execution counts only within 15 minutes of the latest non-repeated operation or agent file change, the window holds only execution that earned, so capped or zero-rate time doesn't use up rates. Partial rates credit the earliest part. When tasks overlap, the moment goes to the run that started first. The evaluation must come within 24 h of the run's end, and a follow-up prompt alone isn't one.
9. **A run with no stop** is believed up to its last sign of life plus 60 s. Runs from adapters that send liveness are split at any silence longer than 60 s.
10. **Recorder:** a run silent for 15 minutes is closed at its last report when your next prompt arrives (Claude Code sends nothing when you interrupt it). From the third identical prompt in a session, none count as typed. An editor interaction counts as 1 s of observed activity, bridged by the normal rules. A file links your activity to the task that changed it for 24 h.
11. **Idle thresholds** are the Python recorder's: 60 s without input means a prompt was sent by software, presence needs input within 30 s, scrolling within 2 s. An unproven reading credits nothing.

## Stage 2: what exists

`crates/server`, with its tables in `migrations/`. It's a new database. It doesn't touch the live Go service's data.

| Area | Built |
| --- | --- |
| Accounts | One-time invite codes, 30-day sessions with `HttpOnly; SameSite=Lax` cookies, origin checks on every cookie change, host check, security headers |
| Devices | 10-minute pairing codes, device keys that can only send events and create or list projects, revocation |
| Intake | Batches of up to 200 envelope v1 events, per-event accepted, duplicate, conflict or rejected. Rejects unknown fields, other devices' IDs, other members' projects, future times and anything older than 30 days |
| Computing | A PostgreSQL queue with a 3 s debounce, `SKIP LOCKED` and a per-member lock. A new revision only when the result changes. Revisions that measurements pin are kept. The database itself rejects overlapping credit |
| Hours | Project and total time, daily totals, evidence with reason codes, and analytics with agent runtime. The `delegated-v2` figure appears only to the signed-in owner, never to apps |
| Measurements | Pinned figures with idempotency keys, revision checks, supersession and 90-day expiry. Evidence comes from the pinned revision |
| Programs | OAuth authorization code with PKCE S256, exact redirects, 30-minute access tokens, rotating refresh tokens, revocation on code or refresh reuse, per-project grants, access log |
| WakaTime | Editors with a WakaTime plugin work by pointing `api_url` at `/api/compat/wakatime/v1` with a UUID key (the shape the plugins require). Paths, branches, lines and cursors are dropped before storing; "AI coding" heartbeats are skipped; resent queues add nothing; the status bar shows Tandem's published figure |
| Limits | In memory, per instance: 1,000 requests a second in all; 20 sign-in or pairing tries per address, then one every 3 s; 20 a second per address and 2 a second per credential, with bursts, and `Retry-After`. Behind a proxy, set `TANDEM_CLIENT_ADDRESS=forwarded` |
| Retention | Raw events live at most 34 days (the 30-day backfill plus the lookback delegation windows need). Their credit is frozen and carried into every later revision unchanged; pinned figures and totals don't move. Expired codes, tokens, measurements and 90-day-old access logs are removed. Hourly, or `tandem-server retention` |
| Webhooks | `project.time.updated` (only projects in the grant), `project.mapping.updated`, `measurement.superseded`, `grant.revoked` and `ping`. HMAC-SHA256 over timestamp and body, retries for about a day, then a dead letter that can be resent. https only, public addresses only, checked again at send time with the connection pinned, no redirects |
| Deletion journal | `TANDEM_DELETION_JOURNAL`: each deletion is written outside the database before it commits and replayed on start, so an older backup can't bring accounts back. A missing, foreign or older database is refused |
| Problem loops | Brought over from the recorder dashboard (`crates/engine/src/loops.rs`). Worked out from raw events when asked, for the signed-in owner only. They add no time and change no stored figure |
| Other | Live `revision.changed` events across processes (PostgreSQL notify), public profile (handle only unless shared), export, account deletion, an owner-only week overview, the built dashboard served beside the API, OpenAPI 3.1 from the route list |

16 tests run against PostgreSQL 17 (A43, A46, A50–A53, A57, A60, A74, cross-account checks, WakaTime, retention, webhooks to a real receiver, problem loops, and static serving), plus unit tests for the limiter, address checks and retention boundary. All pass. In a smoke test with the built server and a separate worker, an uploaded event reached the live stream in 3.5 s.

**Not built yet in stage 2:**
- Auditor evidence requests, the integrations health route and Hack Club sign-in (needs credentials).
- The rest of the Hackatime read API; only today's status bar is served.
- A Scalar docs page (the OpenAPI document itself is served), Cloud Run files for the new server (its deletion journal needs a storage adapter there), load tests.
- Credit is copied into each new revision; store it in per-day chunks (PRD section 15) before long histories make that slow.

## Stage 3: what exists

`apps/dashboard`: SvelteKit 3 (static single-page build), Bits UI, Lucide, TanStack Query and Tailwind utilities, with the stylesheet carried over from the recorder's dashboard so it looks the same. Its API types are generated from the server's OpenAPI document (`pnpm api`). The server serves the build with a strict, hash-based content security policy.

- **My week:** the four figures, the dot chart (your time, with your agent, agent alone), the project grid, what reported, where time went, and setup links.
- **Project:** total, per-day bars, why it counts and what limits it, agent runtime, the owner-only `delegated-v2` figure, saving a fixed figure, rename, repository link, public and archive switches.
- **Settings:** public profile, WakaTime keys with the exact config file, devices, app access, export, account deletion.
- **Problems you worked through:** on My week, with the recorder dashboard's card. Picking a day narrows it.
- **Developers:** OAuth apps and webhooks with delivery history, ping and resend. Plus sign-in, app consent and the public profile.

Checks: `pnpm check` (no errors or warnings), `pnpm test` (dot chart, formatting and week boundaries), and a Chromium run against the real server with seeded activity at 1440 and 390 px: no console errors beyond the expected signed-out 401s, no CSP violations, no horizontal scrolling. It found and led to fixes for a week page that never finished loading, query parameters published as path parameters in the OpenAPI document, and phone reordering rules leaking onto other pages. ECharts, TanStack Table and Superforms from the stack list weren't needed.

Gaps: no screen reader or keyboard-only audit yet and no browser tests in CI. Problem loops disappear when the detailed events do, after about a month. A narrow pass (one test file) on one computer doesn't clear the same failure seen on another, because each computer hashes check targets with its own key. A pass of the whole suite does.

## Stage 4: what exists

`crates/daemon`, one binary called `tandem` (see its [README](../crates/daemon/README.md)).

| Area | Built |
| --- | --- |
| Hooks | Agent hooks write straight to a private SQLite journal, with no network call. They always exit successfully and print nothing a harness doesn't ask for |
| Claude Code | Prompts, runs, tool calls with keyed signatures, files the agent changed, permission waits, API failures, reply length, and test, build and lint results |
| Other sources | The same harnesses, plugins and generic adapter as the Python recorder, for prompts and runs |
| Editors | A loopback server that speaks the existing VS Code extension's protocol, and a WakaTime endpoint that drops paths and branches. Each has its own local key; other Host headers are refused |
| Setup | Connects the tools found, keeps your JSON keys in order, backs files up, leaves unreadable files alone, and `uninstall` removes only its own entries |
| Idle check | One number, time since your last input, from Wayland, GNOME, X11, Windows or macOS. It marks prompts sent while you were away as software, and lets focus and scrolling in VS Code count only when input is proven recent. Held in memory by the daemon; hooks ask it |
| Upload | Pairing (https only, except this computer), batches of 200, retry with backoff and `Retry-After`; a repeated batch adds nothing |
| Other | Pause, ignore, sleep detection, 30-day and 200,000-event limits, local totals from the same engine as the server |

Checks:

- The command classifier gives the same answer as the Python one on 1,974 command lines.
- Replays through the real engine: a run counts under `delegated-v2` after you review a file it changed; reviewing an unrelated file counts nothing; three hours at a permission prompt adds no agent runtime; a prompt sent 60 times adds under two minutes of your time.
- Tests run the real binary in a throwaway home: no prompt, command, reply or path is stored; setup then uninstall leaves a Claude Code settings file byte for byte as it was.
- Against the real server and PostgreSQL: pairing, upload and hours work, a second sync sends nothing, and no path or prompt text reaches the database.
- Idle check: tests cover the rules and, with a stand-in GNOME service, the path from hook to daemon to idle source. On a Hyprland desktop the Wayland version 2 reading connected and counted up; the reset on returning input hasn't been watched there.
- Release build on a desktop i5-12400F: hooks 3.5 ms at the 95th percentile (target under 50 ms), daemon 9.8 MB resident (target under 50 MB), and no measurable idle CPU over 30 s. Old, low-spec hardware is untested.

**Gaps:**

- The idle check's Windows, macOS and X11 readings have never run. A script with changing prompts that runs while you use the computer still counts as you.
- Not yet run against live Claude Code, VS Code or `wakatime-cli`; never run on Windows or macOS. No installers.
- Tool calls come only from Claude Code, so only its runs can qualify under `delegated-v2`, and a review is linked only through VS Code (PRD 8.2 forbids linking by timing alone). Include this when proposing the policy.

## CI

`.github/workflows/build.yml` now runs the Rust tests with PostgreSQL, the dashboard checks and the new Docker build, and builds the recorder on Windows and macOS. These jobs haven't run yet, because the branch isn't pushed.

## Not done, and not something code alone can do

These stay open until someone outside this repository acts or measures:

- Hack Club's approval of the productive-time definition and any allowance, and the weighted-project counting rule.
- Hack Club sign-in credentials.
- Real Windows, macOS and old low-spec hardware tests (A01–A03, A62). Signed and notarized installers.
- Reviewer-labelled accuracy data and paired reviewer studies (A63, A64, I46).
- Load tests and real invoices against the $500 monthly limit (A61, I42).
- 1,000 organizer-confirmed weighted projects (A66).
